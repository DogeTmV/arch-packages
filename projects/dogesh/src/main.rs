mod ast;
mod builtins;
mod config;
mod error;
mod executor;
mod expander;
mod fastfetch;
mod lexer;
mod line_editor;
mod parser;
mod prompt;
mod self_update;
mod shell;
mod sudo_guard;
mod sudo_session;
mod sys_detect;
mod terminals;
mod version;

use crate::executor::eval_statements;
use crate::line_editor::{DogeHelper, SuggestSnapshot};
use crate::parser::parse_complete;
use crate::prompt::{DEFAULT_PROMPT, render_prompt};
use crate::shell::ShellState;
use crate::sudo_session::SudoSession;
use crate::sys_detect::SystemProfile;
use rustyline::config::Configurer;
use rustyline::error::ReadlineError;
use rustyline::{CompletionType, Config, Editor};
use std::env;
use std::fs;
use std::io::{self, IsTerminal};
use std::process::ExitCode;
use std::sync::{Arc, RwLock};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();

    match args.first().map(|s| s.as_str()) {
        Some("--detect") => {
            let profile = SystemProfile::detect();
            if let Some(home) = env::var_os("HOME") {
                let path = std::path::PathBuf::from(home).join(".dogesh_system");
                if let Err(err) = profile.save_to(&path) {
                    eprintln!("dogesh: failed to write {}: {err}", path.display());
                    return ExitCode::from(1);
                }
            }
            println!("{}", profile.summary_banner());
            ExitCode::SUCCESS
        }
        Some("-v") | Some("--version") => {
            println!("{}", crate::version::display_version());
            ExitCode::SUCCESS
        }
        Some("--sudo-guard") => {
            let code = sudo_guard::run_guard();
            ExitCode::from(code as u8)
        }
        Some("-h") | Some("--help") => {
            print_help();
            ExitCode::SUCCESS
        }
        Some("-c") => {
            let Some(cmd) = args.get(1) else {
                eprintln!("dogesh: -c: option requires an argument");
                return ExitCode::from(2);
            };
            let system = load_system_profile_quiet();
            let mut state = ShellState::new(false, system);
            let status = run_script_text(cmd, &mut state, None);
            ExitCode::from(clamp_exit_code(status))
        }
        Some(path) => {
            let Ok(content) = fs::read_to_string(path) else {
                eprintln!("dogesh: {path}: cannot open script file");
                return ExitCode::from(127);
            };
            let system = load_system_profile_quiet();
            let mut state = ShellState::new(false, system);
            let status = run_script_text(&content, &mut state, None);
            ExitCode::from(clamp_exit_code(status))
        }
        None => {
            let interactive = io::stdin().is_terminal();
            if interactive {
                let code = run_interactive();
                ExitCode::from(clamp_exit_code(code))
            } else {
                let mut input = String::new();
                if io::Read::read_to_string(&mut io::stdin(), &mut input).is_err() {
                    return ExitCode::from(1);
                }
                let system = load_system_profile_quiet();
                let mut state = ShellState::new(false, system);
                let status = run_script_text(&input, &mut state, None);
                ExitCode::from(clamp_exit_code(status))
            }
        }
    }
}

fn load_system_profile_quiet() -> SystemProfile {
    if let Some(home) = env::var_os("HOME") {
        let path = std::path::PathBuf::from(home).join(".dogesh_system");
        let (profile, _) = SystemProfile::load_or_detect(&path);
        return profile;
    }
    SystemProfile::detect()
}

fn run_script_text(
    input: &str,
    state: &mut ShellState,
    sudo_session: Option<&mut SudoSession>,
) -> i32 {
    let mut stdout = io::stdout();
    match parse_complete(input) {
        Ok(stmts) => {
            let status = eval_statements(&stmts, state, &mut stdout, sudo_session);
            state.should_exit.unwrap_or(status)
        }
        Err(err) => {
            eprintln!("dogesh: {err}");
            err.exit_status()
        }
    }
}

fn run_interactive() -> i32 {
    let (system, first_run_system) = if let Some(home) = env::var_os("HOME") {
        let path = std::path::PathBuf::from(home).join(".dogesh_system");
        SystemProfile::load_or_detect(&path)
    } else {
        (SystemProfile::detect(), false)
    };

    let mut state = ShellState::new(true, system);
    let mut sudo_session = SudoSession::new();

    if let Some(home) = state.home_dir() {
        let _ = state.config.ensure_file(&config::DogeConfig::path_in(&home));
    }

    // Show the current version and the fastfetch summary first on launch.
    if state.config.show_version_on_start {
        println!(
            "\x1b[1;36m{}\x1b[0m",
            crate::version::display_version()
        );
    }
    if state.config.fastfetch_on_start {
        crate::fastfetch::run_on_start(&state);
    }
    println!();

    let first_run_rc = state
        .dogeshrc_path()
        .map(|p| ShellState::ensure_default_rc(&p))
        .unwrap_or(false);

    if first_run_system || first_run_rc {
        println!("\x1b[1;36m╭─────────────────────────────────────────────╮\x1b[0m");
        println!("\x1b[1;36m│\x1b[0m   \x1b[1;33mWelcome to Doge Shell (dogesh)!\x1b[0m           \x1b[1;36m│\x1b[0m");
        println!("\x1b[1;36m╰─────────────────────────────────────────────╯\x1b[0m");
        println!("{}", state.system.summary_banner());
        println!("\x1b[90mTips: `commands` lists shortcuts • `explain <cmd>` explains • `fix` suggests fixes\x1b[0m");
        println!();
    }

    if let Some(rc) = state.dogeshrc_path() {
        state.load_rc_file(&rc, Some(&mut sudo_session));
    }

    // Authenticate sudo once at interactive launch so later commands that truly
    // need root don't interrupt you; normal commands still run as user.
    if state.get_var("DOGE_SUDO_ON_START") != Some("0") {
        let keepalive = state.get_var("DOGE_SUDO_KEEPALIVE") != Some("0");
        sudo_session.authenticate_on_start(keepalive);
    }

    crate::sudo_guard::ensure_setup();

    // Refresh the repository metadata, then notify if a newer dogesh is available.
    if state.config.check_updates_on_start {
        crate::self_update::notify_if_available(&state);
    }

    let snapshot = Arc::new(RwLock::new(make_snapshot(&state)));
    let helper = DogeHelper::new(Arc::clone(&snapshot));

    let config = Config::builder()
        .completion_type(CompletionType::List)
        .auto_add_history(false)
        .build();
    let mut rl = match Editor::with_config(config) {
        Ok(editor) => editor,
        Err(err) => {
            eprintln!("dogesh: failed to initialize line editor: {err}");
            return 1;
        }
    };
    rl.set_helper(Some(helper));
    rl.set_history_ignore_space(true);

    // Load persistent history into both rustyline and `ShellState::history`.
    let hist_path = state.history_path();
    if let Some(path) = &hist_path {
        let _ = rl.load_history(path);
        for entry in rl.history().iter() {
            state.history.push(entry.to_string());
        }
    }
    sync_snapshot(&snapshot, &state);

    let mut stdout = io::stdout();
    loop {
        if let Some(code) = state.should_exit {
            break_and_save_history(&mut rl, hist_path.as_deref());
            return code;
        }

        let prompt_tpl = state
            .get_var("DOGE_PROMPT")
            .unwrap_or(DEFAULT_PROMPT)
            .to_string();
        let prompt = render_prompt(&prompt_tpl, &state);

        match rl.readline(&prompt) {
            Ok(line) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let _ = rl.add_history_entry(trimmed);
                state.record_history(trimmed);
                sync_snapshot(&snapshot, &state);

                match parse_complete(&line) {
                    Ok(stmts) => {
                        let status =
                            eval_statements(&stmts, &mut state, &mut stdout, Some(&mut sudo_session));
                        state.last_status = status;
                    }
                    Err(err) => {
                        eprintln!("dogesh: {err}");
                        state.last_status = err.exit_status();
                    }
                }
                sync_snapshot(&snapshot, &state);
            }
            Err(ReadlineError::Interrupted) => {
                state.last_status = 130;
                continue;
            }
            Err(ReadlineError::Eof) => {
                break;
            }
            Err(err) => {
                eprintln!("dogesh: readline error: {err}");
                state.last_status = 1;
                break;
            }
        }
    }

    break_and_save_history(&mut rl, hist_path.as_deref());
    state.should_exit.unwrap_or(state.last_status)
}

fn break_and_save_history(
    rl: &mut Editor<DogeHelper, rustyline::history::DefaultHistory>,
    hist_path: Option<&std::path::Path>,
) {
    if let Some(path) = hist_path {
        let _ = rl.save_history(path);
    }
}

fn make_snapshot(state: &ShellState) -> SuggestSnapshot {
    let mut aliases: Vec<String> = state.aliases.keys().cloned().collect();
    aliases.sort();
    SuggestSnapshot {
        aliases,
        friendly_cmds: state.system.friendly_command_names(),
        alt_cmds: state.system.alt_command_names(),
        history: state.history.clone(),
        path_var: state.get_var("PATH").unwrap_or("").to_string(),
        cwd: state.cwd.to_string_lossy().to_string(),
        home: state.get_var("HOME").unwrap_or("").to_string(),
    }
}

fn sync_snapshot(snapshot: &Arc<RwLock<SuggestSnapshot>>, state: &ShellState) {
    if let Ok(mut guard) = snapshot.write() {
        *guard = make_snapshot(state);
    }
}

fn clamp_exit_code(code: i32) -> u8 {
    (code.rem_euclid(256)) as u8
}

fn print_help() {
    println!(
        "\
Doge Shell (dogesh) - simple, friendly Linux shell

USAGE:
    dogesh              Start an interactive shell
    dogesh -c <cmd>     Execute a single command string
    dogesh <file>       Execute a script file
    dogesh --detect     Re-detect your distro and package managers
    dogesh --version    Show the DogeSh version
    dogesh --help       Show this help message

Interactive helpers:
    /config             View or edit Doge Shell settings
    /setshell           Set DogeSh as your default shell and fix fastfetch
    /update             Update Doge Shell itself"
    );
}

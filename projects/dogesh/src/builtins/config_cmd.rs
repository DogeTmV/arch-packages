use crate::config::{DogeConfig, SETTING_KEYS};
use crate::shell::ShellState;
use crate::sys_detect::find_executable_in_path;
use std::io::Write;
use std::process::{Command, Stdio};

pub fn run(args: &[String], state: &mut ShellState, out: &mut dyn Write) -> i32 {
    let Some(path) = state.home_dir().map(|h| DogeConfig::path_in(&h)) else {
        let _ = writeln!(out, "dogesh: /config: HOME is not set");
        return 1;
    };

    match args.first().map(String::as_str) {
        None | Some("list") | Some("show") => {
            print_config(&path, state, out);
            0
        }
        Some("get") => {
            let Some(key) = args.get(1) else {
                let _ = writeln!(out, "Usage: /config get <key>");
                return 2;
            };
            if !SETTING_KEYS.iter().any(|(k, _)| k == key) {
                let _ = writeln!(
                    out,
                    "\x1b[31mUnknown setting `{key}`.\x1b[0m Run `/config` to see available settings."
                );
                return 1;
            }
            let _ = writeln!(out, "{key}={}", state.config.value(key));
            0
        }
        Some("set") => {
            let Some(key) = args.get(1) else {
                let _ = writeln!(out, "Usage: /config set <key> <value>");
                return 2;
            };
            if args.len() < 3 {
                let _ = writeln!(out, "Usage: /config set <key> <value>");
                return 2;
            }
            let value = args[2..].join(" ");
            let mut cfg = state.config.clone();
            if let Err(err) = cfg.apply_str(key, &value) {
                let _ = writeln!(out, "\x1b[31m{err}\x1b[0m");
                return 1;
            }
            persist(cfg, &path, state, out)
        }
        Some("reset") => {
            let mut cfg = state.config.clone();
            if let Some(key) = args.get(1) {
                if let Err(err) = cfg.reset_key(key) {
                    let _ = writeln!(out, "\x1b[31m{err}\x1b[0m");
                    return 1;
                }
            } else {
                cfg = DogeConfig::default();
            }
            persist(cfg, &path, state, out)
        }
        Some("reload") => {
            let cfg = DogeConfig::load(&path);
            let _ = writeln!(out, "Reloaded settings from {}", path.display());
            apply(cfg, &path, state, out)
        }
        Some("edit") => {
            if let Err(err) = state.config.save(&path) {
                let _ = writeln!(out, "dogesh: /config: {}: {err}", path.display());
                return 1;
            }
            edit_config(&path, state, out)
        }
        Some("path") => {
            let _ = writeln!(out, "{}", path.display());
            0
        }
        Some(other) => {
            let _ = writeln!(
                out,
                "Unknown subcommand `{other}`. Usage: /config [list|get|set|reset|reload|edit|path]"
            );
            2
        }
    }
}

fn persist(cfg: DogeConfig, path: &std::path::Path, state: &mut ShellState, out: &mut dyn Write) -> i32 {
    if let Err(err) = cfg.save(path) {
        let _ = writeln!(out, "dogesh: /config: {}: {err}", path.display());
        return 1;
    }
    apply(cfg, path, state, out)
}

fn apply(cfg: DogeConfig, path: &std::path::Path, state: &mut ShellState, out: &mut dyn Write) -> i32 {
    cfg.apply_to_env(state);
    state.config = cfg;
    let _ = writeln!(
        out,
        "\x1b[32mSaved settings to {}\x1b[0m (run `/config` to view them).",
        path.display()
    );
    0
}

fn print_config(path: &std::path::Path, state: &ShellState, out: &mut dyn Write) {
    let _ = writeln!(
        out,
        "\x1b[1;36mDoge Shell settings\x1b[0m \x1b[90m({})\x1b[0m",
        path.display()
    );
    for (key, desc) in SETTING_KEYS {
        let _ = writeln!(
            out,
            "  \x1b[36m{key:<24}\x1b[0m = \x1b[1m{}\x1b[0m  \x1b[90m{desc}\x1b[0m",
            state.config.value(key)
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "Usage:");
    let _ = writeln!(out, "  /config set <key> <value>   change and save a setting");
    let _ = writeln!(out, "  /config get <key>           show one setting");
    let _ = writeln!(out, "  /config reset [key]         restore default(s)");
    let _ = writeln!(out, "  /config reload              re-read the settings file");
    let _ = writeln!(out, "  /config edit                open the settings file in your editor");
}

fn edit_config(path: &std::path::Path, state: &ShellState, out: &mut dyn Write) -> i32 {
    let editor = state
        .get_var("EDITOR")
        .filter(|v| !v.trim().is_empty())
        .or_else(|| state.get_var("VISUAL").filter(|v| !v.trim().is_empty()))
        .unwrap_or("nano");

    let mut tokens = editor.split_whitespace();
    let Some(program) = tokens.next() else {
        let _ = writeln!(out, "dogesh: /config: no editor configured");
        return 1;
    };
    let path_var = state.get_var("PATH").unwrap_or("");
    let Some(exe) = find_executable_in_path(program, path_var) else {
        let _ = writeln!(out, "dogesh: /config: editor `{program}` not found");
        return 127;
    };
    let mut cmd = Command::new(exe);
    cmd.args(tokens).arg(path);
    cmd.current_dir(&state.cwd)
        .env_clear()
        .envs(state.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    match cmd.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(err) => {
            let _ = writeln!(out, "dogesh: /config: {editor}: {err}");
            1
        }
    }
}

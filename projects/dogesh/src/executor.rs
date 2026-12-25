use crate::ast::{SimpleCommand, Statement};
use crate::builtins::run_builtin;
use crate::error::ShellError;
use crate::expander::{expand_word_split, expand_word_to_string};
use crate::lexer::{Token, tokenize};
use crate::parser::parse_complete;
use crate::shell::ShellState;
use crate::sudo_session::{
    SudoSession, is_general_file_tool, looks_like_permission_denied, never_auto_sudo,
};
use crate::sys_detect::find_executable_in_path;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::thread;

const STDERR_TAIL_LIMIT: usize = 4096;

pub fn eval_statements(
    stmts: &[Statement],
    state: &mut ShellState,
    out: &mut dyn Write,
    sudo_session: Option<&mut SudoSession>,
) -> i32 {
    let mut sudo = sudo_session;
    let mut last = state.last_status;
    for stmt in stmts {
        if state.should_exit.is_some() {
            break;
        }
        last = eval_statement(stmt, state, out, sudo.as_deref_mut());
        state.last_status = last;
    }
    last
}

fn eval_statement(
    stmt: &Statement,
    state: &mut ShellState,
    out: &mut dyn Write,
    sudo_session: Option<&mut SudoSession>,
) -> i32 {
    match stmt {
        Statement::Simple(cmd) => eval_simple(cmd, state, out, sudo_session),
        Statement::Pipeline(stages) => eval_pipeline(stages, state, out, sudo_session),
        Statement::If {
            branches,
            else_body,
        } => {
            let mut sudo = sudo_session;
            for branch in branches {
                let cond_status = eval_statements(&branch.cond, state, out, sudo.as_deref_mut());
                state.last_status = cond_status;
                if state.should_exit.is_some() {
                    return cond_status;
                }
                if cond_status == 0 {
                    return eval_statements(&branch.body, state, out, sudo.as_deref_mut());
                }
            }
            if let Some(body) = else_body {
                eval_statements(body, state, out, sudo.as_deref_mut())
            } else {
                0
            }
        }
        Statement::While { cond, body } => {
            let mut sudo = sudo_session;
            let mut last = 0;
            loop {
                let cond_status = eval_statements(cond, state, out, sudo.as_deref_mut());
                state.last_status = cond_status;
                if state.should_exit.is_some() {
                    return cond_status;
                }
                if cond_status != 0 {
                    break;
                }
                last = eval_statements(body, state, out, sudo.as_deref_mut());
                if state.should_exit.is_some() {
                    return last;
                }
            }
            last
        }
        Statement::For { var, items, body } => {
            let mut sudo = sudo_session;
            let expanded_items = match items {
                Some(words) => {
                    let mut all = Vec::new();
                    for w in words {
                        match expand_word_split(w, state) {
                            Ok(parts) => all.extend(parts),
                            Err(err) => {
                                eprintln!("dogesh: {err}");
                                return err.exit_status();
                            }
                        }
                    }
                    all
                }
                None => Vec::new(),
            };
            let mut last = 0;
            for item in expanded_items {
                state.set_var(var, item);
                last = eval_statements(body, state, out, sudo.as_deref_mut());
                if state.should_exit.is_some() {
                    return last;
                }
            }
            last
        }
    }
}

/// Evaluates a pipeline (`cmd1 | cmd2 | ...`).
/// Supports piping built-ins (e.g. `commands | grep alias`) and external commands interchangeably.
fn eval_pipeline(
    stages: &[SimpleCommand],
    state: &mut ShellState,
    out: &mut dyn Write,
    _sudo_session: Option<&mut SudoSession>,
) -> i32 {
    let mut prev_stdout: Vec<u8> = Vec::new();
    let mut last_status = 0;
    let mut failed: Option<(String, String)> = None;

    for (idx, cmd) in stages.iter().enumerate() {
        let is_first = idx == 0;
        let is_last = idx + 1 == stages.len();

        let mut expanded_assigns = Vec::with_capacity(cmd.assignments.len());
        for (name, word) in &cmd.assignments {
            match expand_word_to_string(word, state) {
                Ok(val) => expanded_assigns.push((name.clone(), val)),
                Err(err) => {
                    eprintln!("dogesh: {err}");
                    return err.exit_status();
                }
            }
        }

        let mut args = Vec::new();
        for word in &cmd.args {
            match expand_word_split(word, state) {
                Ok(parts) => args.extend(parts),
                Err(err) => {
                    eprintln!("dogesh: {err}");
                    return err.exit_status();
                }
            }
        }
        if args.is_empty() {
            continue;
        }

        let stage_raw = args.join(" ");
        let resolved = resolve_command_prefix(args, state);
        if resolved.is_empty() {
            continue;
        }
        let name = resolved[0].clone();
        let rest = resolved[1..].to_vec();

        let mut stage_out = Vec::new();
        if let Some(status) = run_builtin(&name, &rest, state, &mut stage_out) {
            last_status = status;
            if status != 0 && name != "fix" {
                failed = Some((stage_raw, String::new()));
            }
            if is_last {
                let _ = out.write_all(&stage_out);
                let _ = out.flush();
            } else {
                prev_stdout = stage_out;
            }
            continue;
        }

        let stdin_data = if is_first {
            None
        } else {
            Some(prev_stdout.as_slice())
        };

        match run_external_piped(&name, &rest, &expanded_assigns, state, stdin_data, !is_last) {
            Ok((status, bytes)) => {
                last_status = status;
                if status != 0 {
                    failed = Some((stage_raw, String::new()));
                }
                if !is_last {
                    prev_stdout = bytes;
                }
            }
            Err((status, msg)) => {
                eprintln!("{msg}");
                last_status = status;
                if name != "fix" {
                    failed = Some((stage_raw, msg));
                }
                prev_stdout.clear();
            }
        }
    }

    if last_status != 0
        && let Some((cmd, err)) = failed
    {
        state.last_cmd = cmd;
        state.last_stderr = err;
    }

    last_status
}

fn eval_simple(
    cmd: &SimpleCommand,
    state: &mut ShellState,
    out: &mut dyn Write,
    sudo_session: Option<&mut SudoSession>,
) -> i32 {
    let mut expanded_assigns = Vec::with_capacity(cmd.assignments.len());
    for (name, word) in &cmd.assignments {
        match expand_word_to_string(word, state) {
            Ok(val) => expanded_assigns.push((name.clone(), val)),
            Err(err) => {
                eprintln!("dogesh: {err}");
                return err.exit_status();
            }
        }
    }

    let mut args = Vec::new();
    for word in &cmd.args {
        match expand_word_split(word, state) {
            Ok(parts) => args.extend(parts),
            Err(err) => {
                eprintln!("dogesh: {err}");
                return err.exit_status();
            }
        }
    }

    if args.is_empty() {
        for (name, val) in expanded_assigns {
            state.set_var(&name, val);
        }
        return state.last_status;
    }

    let raw_cmd_line = args.join(" ");
    let resolved = resolve_command_prefix(args, state);
    if resolved.is_empty() {
        return 0;
    }

    let name = resolved[0].clone();
    let rest = resolved[1..].to_vec();
    let is_fix_cmd = name == "fix";

    if let Some(status) = run_builtin(&name, &rest, state, out) {
        if !is_fix_cmd && status != 0 {
            state.last_cmd = raw_cmd_line;
            state.last_stderr.clear();
        }
        return status;
    }

    let (status, err_tail) =
        spawn_external(&name, &rest, &expanded_assigns, state, sudo_session);
    if !is_fix_cmd {
        if status != 0 {
            state.last_cmd = raw_cmd_line;
            state.last_stderr = err_tail;
        } else {
            state.last_stderr.clear();
        }
    }
    status
}

/// Applies:
/// 1. `el` alternate modifier: ignored (stripped) for commands without an
///    alternate; uses the alternate when one exists.
/// 2. Distro-detected friendly commands (`install`, `remove`, `update`, `upgrade`, `search`, `info`, `cleanup`, `installed`, `restart`, `shutdown`).
/// 3. User/default aliases (`print` -> `cat`, `list` -> `ls`, `go` -> `cd`, `delete` -> `rm -ri`, `forcedelete` -> `rm -rf`, `zip` -> `zip -r`, `grep` -> `grep --color=auto`, etc.) with cycle guard.
pub fn resolve_command_prefix(mut args: Vec<String>, state: &ShellState) -> Vec<String> {
    if args.is_empty() {
        return args;
    }

    // Strip any leading `el` modifiers. They only change behavior when the
    // following command actually has an alternate variation; otherwise the
    // prefix is ignored and the command runs normally.
    let mut use_alt = false;
    while args.len() >= 2 && args[0] == "el" {
        use_alt = true;
        args.remove(0);
    }

    if let Some(prefix) = state.system.resolve(use_alt, &args[0]) {
        let mut out = prefix.to_vec();
        out.extend(args.into_iter().skip(1));
        return out;
    }

    let mut visited = HashSet::new();
    while let Some(first) = args.first() {
        if visited.contains(first) {
            break;
        }
        let Some(alias_val) = state.aliases.get(first).cloned() else {
            break;
        };
        visited.insert(first.clone());
        let Ok(tokens) = tokenize(&alias_val) else {
            break;
        };
        let mut replacement = Vec::new();
        for tok in tokens {
            if let Token::Word(w) = tok
                && let Ok(parts) = expand_word_split(&w, state)
            {
                replacement.extend(parts);
            }
        }
        if replacement.is_empty() {
            break;
        }
        let tail: Vec<String> = args.into_iter().skip(1).collect();
        replacement.extend(tail);
        args = replacement;
    }

    args
}

/// Evaluates `$(...)` in a cloned sub-state with captured stdout.
pub fn eval_command_subst(cmd_str: &str, parent_state: &ShellState) -> Result<String, ShellError> {
    let stmts = parse_complete(cmd_str)?;
    let mut sub_state = parent_state.clone();
    sub_state.interactive = false;
    sub_state.should_exit = None;

    let mut captured = Vec::new();
    for stmt in &stmts {
        if sub_state.should_exit.is_some() {
            break;
        }
        let status = eval_statement_captured(stmt, &mut sub_state, &mut captured);
        sub_state.last_status = status;
    }

    let mut out = String::from_utf8_lossy(&captured).to_string();
    while out.ends_with('\n') {
        out.pop();
    }
    Ok(out)
}

fn eval_statement_captured(stmt: &Statement, state: &mut ShellState, buf: &mut Vec<u8>) -> i32 {
    match stmt {
        Statement::Simple(cmd) => {
            let mut expanded_assigns = Vec::with_capacity(cmd.assignments.len());
            for (name, word) in &cmd.assignments {
                match expand_word_to_string(word, state) {
                    Ok(val) => expanded_assigns.push((name.clone(), val)),
                    Err(err) => {
                        eprintln!("dogesh: {err}");
                        return err.exit_status();
                    }
                }
            }
            let mut args = Vec::new();
            for word in &cmd.args {
                match expand_word_split(word, state) {
                    Ok(parts) => args.extend(parts),
                    Err(err) => {
                        eprintln!("dogesh: {err}");
                        return err.exit_status();
                    }
                }
            }
            if args.is_empty() {
                for (name, val) in expanded_assigns {
                    state.set_var(&name, val);
                }
                return state.last_status;
            }
            let resolved = resolve_command_prefix(args, state);
            if resolved.is_empty() {
                return 0;
            }
            let name = &resolved[0];
            let rest = &resolved[1..];
            if let Some(status) = run_builtin(name, rest, state, buf) {
                return status;
            }
            match run_external_piped(name, rest, &expanded_assigns, state, None, true) {
                Ok((status, bytes)) => {
                    buf.extend_from_slice(&bytes);
                    status
                }
                Err((status, msg)) => {
                    eprintln!("{msg}");
                    status
                }
            }
        }
        other => eval_statement(other, state, buf, None),
    }
}

fn spawn_external(
    name: &str,
    args: &[String],
    temp_assigns: &[(String, String)],
    state: &mut ShellState,
    mut sudo_session: Option<&mut SudoSession>,
) -> (i32, String) {
    let keepalive = state.get_var("DOGE_SUDO_KEEPALIVE") != Some("0");
    let auto_sudo_enabled = state.get_var("DOGE_AUTO_SUDO") != Some("0");

    let base_name = name.rsplit('/').next().unwrap_or(name);
    if !never_auto_sudo(name) && state.sudo_cmds.contains(base_name) {
        if state.interactive
            && let Some(session) = sudo_session.as_deref_mut()
        {
            session.ensure_authenticated(keepalive);
        }
        let mut sudo_args = Vec::with_capacity(args.len() + 1);
        sudo_args.push(name.to_string());
        sudo_args.extend(args.iter().cloned());
        return (
            run_external_direct("sudo", &sudo_args, temp_assigns, state),
            String::new(),
        );
    }

    if name == "sudo"
        && state.interactive
        && let Some(session) = sudo_session.as_deref_mut()
    {
        session.ensure_authenticated(keepalive);
    }

    let can_auto_retry = state.interactive
        && auto_sudo_enabled
        && sudo_session.is_some()
        && !never_auto_sudo(name);

    if !can_auto_retry {
        return run_external_with_stderr_tee(name, args, temp_assigns, state);
    }

    let (status, stderr_tail) = run_external_with_stderr_tee(name, args, temp_assigns, state);
    if looks_like_permission_denied(status, &stderr_tail) {
        eprintln!("\x1b[33mdogesh:\x1b[0m permission denied — retrying `{name}` with sudo...");
        if let Some(session) = sudo_session.as_deref_mut() {
            session.ensure_authenticated(keepalive);
        }
        let mut sudo_args = Vec::with_capacity(args.len() + 1);
        sudo_args.push(name.to_string());
        sudo_args.extend(args.iter().cloned());
        let retry_status = run_external_direct("sudo", &sudo_args, temp_assigns, state);
        if retry_status == 0 && !is_general_file_tool(name) {
            state.remember_sudo_cmd(base_name);
            eprintln!(
                "\x1b[32mdogesh:\x1b[0m remembered `{base_name}` needs sudo (undo anytime with `nosudo {base_name}`)"
            );
        }
        return (retry_status, stderr_tail);
    }

    (status, stderr_tail)
}

fn run_external_direct(
    name: &str,
    args: &[String],
    temp_assigns: &[(String, String)],
    state: &ShellState,
) -> i32 {
    let path_var = state.get_var("PATH").unwrap_or("");
    let Some(exe) = find_executable_in_path(name, path_var) else {
        if name.contains('/') && std::path::Path::new(name).exists() {
            eprintln!("dogesh: {name}: permission denied or is a directory");
            return 126;
        }
        eprintln!(
            "dogesh: {name}: command not found \x1b[90m(try `fix {name}`)\x1b[0m"
        );
        return 127;
    };

    let mut env_map: HashMap<&str, &str> = state
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    for (k, v) in temp_assigns {
        env_map.insert(k.as_str(), v.as_str());
    }

    let mut command = Command::new(&exe);
    command
        .args(args)
        .current_dir(&state.cwd)
        .env_clear()
        .envs(env_map)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    match command.status() {
        Ok(status) => status_to_code(status),
        Err(err) => {
            let code = if err.kind() == std::io::ErrorKind::PermissionDenied {
                126
            } else {
                127
            };
            eprintln!("dogesh: {name}: {err}");
            code
        }
    }
}

fn run_external_with_stderr_tee(
    name: &str,
    args: &[String],
    temp_assigns: &[(String, String)],
    state: &ShellState,
) -> (i32, String) {
    let path_var = state.get_var("PATH").unwrap_or("");
    let Some(exe) = find_executable_in_path(name, path_var) else {
        if name.contains('/') && std::path::Path::new(name).exists() {
            let msg = format!("dogesh: {name}: permission denied or is a directory");
            eprintln!("{msg}");
            return (126, msg);
        }
        let msg = format!("dogesh: {name}: command not found");
        eprintln!("{msg} \x1b[90m(try `fix {name}`)\x1b[0m");
        return (127, msg);
    };

    let mut env_map: HashMap<&str, &str> = state
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    for (k, v) in temp_assigns {
        env_map.insert(k.as_str(), v.as_str());
    }

    let mut child = match Command::new(&exe)
        .args(args)
        .current_dir(&state.cwd)
        .env_clear()
        .envs(env_map)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            let code = if err.kind() == std::io::ErrorKind::PermissionDenied {
                126
            } else {
                127
            };
            let msg = format!("dogesh: {name}: {err}");
            eprintln!("{msg}");
            return (code, msg);
        }
    };

    let stderr_handle = child.stderr.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut buf = [0u8; 1024];
            let mut tail = Vec::new();
            let mut err_out = io::stderr();
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let _ = err_out.write_all(&buf[..n]);
                let _ = err_out.flush();
                if tail.len() < STDERR_TAIL_LIMIT {
                    let take = (STDERR_TAIL_LIMIT - tail.len()).min(n);
                    tail.extend_from_slice(&buf[..take]);
                }
            }
            String::from_utf8_lossy(&tail).to_string()
        })
    });

    let status = child.wait().map(status_to_code).unwrap_or(1);
    let tail = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    (status, tail)
}

fn run_external_piped(
    name: &str,
    args: &[String],
    temp_assigns: &[(String, String)],
    state: &ShellState,
    stdin_data: Option<&[u8]>,
    capture_stdout: bool,
) -> Result<(i32, Vec<u8>), (i32, String)> {
    let path_var = state.get_var("PATH").unwrap_or("");
    let Some(exe) = find_executable_in_path(name, path_var) else {
        if name.contains('/') && std::path::Path::new(name).exists() {
            return Err((
                126,
                format!("dogesh: {name}: permission denied or is a directory"),
            ));
        }
        return Err((127, format!("dogesh: {name}: command not found")));
    };

    let mut env_map: HashMap<&str, &str> = state
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    for (k, v) in temp_assigns {
        env_map.insert(k.as_str(), v.as_str());
    }

    let mut cmd = Command::new(&exe);
    cmd.args(args)
        .current_dir(&state.cwd)
        .env_clear()
        .envs(env_map)
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::inherit()
        })
        .stdout(if capture_stdout {
            Stdio::piped()
        } else {
            Stdio::inherit()
        })
        .stderr(Stdio::inherit());

    let mut child = cmd
        .spawn()
        .map_err(|err| (126, format!("dogesh: {name}: {err}")))?;

    if let Some(data) = stdin_data
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(data);
    }

    let output = child
        .wait_with_output()
        .map_err(|err| (1, format!("dogesh: {name}: {err}")))?;

    Ok((status_to_code(output.status), output.stdout))
}

fn status_to_code(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        code
    } else if let Some(sig) = status.signal() {
        128 + sig
    } else {
        1
    }
}

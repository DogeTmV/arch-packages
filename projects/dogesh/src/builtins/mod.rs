pub mod alias;
pub mod cd;
pub mod commands;
pub mod config_cmd;
pub mod echo;
pub mod exit;
pub mod explain;
pub mod export;
pub mod fix;
pub mod history;
pub mod nosudo;
pub mod pwd;
pub mod setshell;
pub mod source;
pub mod type_cmd;

use crate::shell::ShellState;
use std::io::Write;

pub const BUILTIN_NAMES: &[&str] = &[
    "/config", "/setshell", "/update", "alias", "cd", "commands", "echo", "exit", "explain",
    "export", "fix", "history", "nosudo", "pwd", "source", "type",
];

pub const KEYWORDS: &[&str] = &[
    "if", "then", "elif", "else", "fi", "while", "for", "in", "do", "done", "el",
];

pub fn is_builtin(name: &str) -> bool {
    BUILTIN_NAMES.contains(&name)
}

/// Dispatches a built-in command if `name` matches. Returns `Some(exit_status)`
/// when handled, or `None` if the command is not a built-in.
pub fn run_builtin(
    name: &str,
    args: &[String],
    state: &mut ShellState,
    out: &mut dyn Write,
) -> Option<i32> {
    let status = match name {
        "/config" => config_cmd::run(args, state, out),
        "/setshell" => setshell::run(args, state, out),
        "/update" => crate::self_update::run(state, out),
        "cd" => cd::run(args, state, out),
        "commands" => commands::run(args, state, out),
        "explain" => explain::run(args, state, out),
        "fix" => fix::run(args, state, out),
        "pwd" => pwd::run(args, state, out),
        "exit" => exit::run(args, state),
        "export" => export::run(args, state, out),
        "alias" => alias::run(args, state, out),
        "echo" => echo::run(args, out),
        "nosudo" => nosudo::run(args, state, out),
        "source" | "." => source::run(args, state),
        "type" => type_cmd::run(args, state, out),
        "history" => history::run(args, state, out),
        _ => return None,
    };
    Some(status)
}

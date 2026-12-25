use crate::shell::ShellState;
use std::io::Write;

pub fn run(_args: &[String], state: &ShellState, out: &mut dyn Write) -> i32 {
    if let Err(err) = writeln!(out, "{}", state.cwd.display()) {
        eprintln!("dogesh: pwd: {err}");
        return 1;
    }
    0
}

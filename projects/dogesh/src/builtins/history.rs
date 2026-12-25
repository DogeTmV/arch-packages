use crate::shell::ShellState;
use std::io::Write;

pub fn run(args: &[String], state: &ShellState, out: &mut dyn Write) -> i32 {
    let start = match args.first() {
        None => 0,
        Some(raw) => match raw.parse::<usize>() {
            Ok(n) => state.history.len().saturating_sub(n),
            Err(_) => {
                eprintln!("dogesh: history: {raw}: numeric argument required");
                return 2;
            }
        },
    };
    for (idx, line) in state.history.iter().enumerate().skip(start) {
        let _ = writeln!(out, "{:>5}  {line}", idx + 1);
    }
    0
}

use crate::shell::ShellState;
use std::io::Write;

pub fn run(args: &[String], state: &mut ShellState, out: &mut dyn Write) -> i32 {
    if args.is_empty() {
        if state.sudo_cmds.is_empty() {
            let _ = writeln!(out, "No auto-sudo commands remembered yet.");
        } else {
            for cmd in &state.sudo_cmds {
                let _ = writeln!(out, "{cmd}");
            }
        }
        return 0;
    }

    let mut status = 0;
    for cmd in args {
        if state.forget_sudo_cmd(cmd) {
            let _ = writeln!(out, "Removed `{cmd}` from auto-sudo list.");
        } else {
            eprintln!("dogesh: nosudo: `{cmd}` is not in the auto-sudo list");
            status = 1;
        }
    }
    status
}

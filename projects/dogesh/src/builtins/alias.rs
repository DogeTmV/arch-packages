use crate::shell::ShellState;
use std::io::Write;

pub fn run(args: &[String], state: &mut ShellState, out: &mut dyn Write) -> i32 {
    if args.is_empty() {
        let mut keys: Vec<&String> = state.aliases.keys().collect();
        keys.sort();
        for key in keys {
            let val = &state.aliases[key];
            let _ = writeln!(out, "alias {key}='{val}'");
        }
        return 0;
    }

    let mut status = 0;
    for arg in args {
        if let Some((name, val)) = arg.split_once('=') {
            if name.is_empty() {
                eprintln!("dogesh: alias: invalid name in `{arg}`");
                status = 1;
                continue;
            }
            state.aliases.insert(name.to_string(), val.to_string());
        } else if let Some(val) = state.aliases.get(arg) {
            let _ = writeln!(out, "alias {arg}='{val}'");
        } else {
            eprintln!("dogesh: alias: {arg}: not found");
            status = 1;
        }
    }
    status
}

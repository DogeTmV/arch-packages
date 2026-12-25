use crate::error::is_valid_ident;
use crate::shell::ShellState;
use std::io::Write;

pub fn run(args: &[String], state: &mut ShellState, out: &mut dyn Write) -> i32 {
    if args.is_empty() {
        let mut keys: Vec<&String> = state.env.keys().collect();
        keys.sort();
        for key in keys {
            let val = &state.env[key];
            let _ = writeln!(out, "export {key}=\"{val}\"");
        }
        return 0;
    }

    let mut status = 0;
    for arg in args {
        if let Some((name, val)) = arg.split_once('=') {
            if !is_valid_ident(name) {
                eprintln!("dogesh: export: `{arg}`: not a valid identifier");
                status = 1;
                continue;
            }
            state.set_exported(name, val.to_string());
        } else {
            if !is_valid_ident(arg) {
                eprintln!("dogesh: export: `{arg}`: not a valid identifier");
                status = 1;
                continue;
            }
            let val = state
                .shell_vars
                .remove(arg)
                .or_else(|| state.env.get(arg).cloned())
                .unwrap_or_default();
            state.set_exported(arg, val);
        }
    }
    status
}

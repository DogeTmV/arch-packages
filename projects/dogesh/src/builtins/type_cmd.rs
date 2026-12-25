use crate::builtins::{KEYWORDS, is_builtin};
use crate::shell::ShellState;
use crate::sys_detect::find_executable_in_path;
use std::io::Write;

pub fn run(args: &[String], state: &ShellState, out: &mut dyn Write) -> i32 {
    if args.is_empty() {
        return 0;
    }

    let path_var = state.get_var("PATH").unwrap_or("");
    let mut status = 0;
    for name in args {
        if let Some(val) = state.aliases.get(name) {
            let _ = writeln!(out, "{name} is aliased to `{val}'");
        } else if let Some(cmd) = state.system.resolve(false, name) {
            if let Some(alt) = state.system.alt_commands.get(name) {
                let _ = writeln!(
                    out,
                    "{name} is a friendly command (`{}`, or `{}` with `el`)",
                    cmd.join(" "),
                    alt.join(" ")
                );
            } else {
                let _ = writeln!(out, "{name} is a friendly command (`{}`)", cmd.join(" "));
            }
        } else if KEYWORDS.contains(&name.as_str()) {
            let _ = writeln!(out, "{name} is a shell keyword");
        } else if is_builtin(name) {
            let _ = writeln!(out, "{name} is a shell builtin");
        } else if let Some(path) = find_executable_in_path(name, path_var) {
            let _ = writeln!(out, "{name} is {}", path.display());
        } else {
            eprintln!("dogesh: type: {name}: not found");
            status = 1;
        }
    }
    status
}

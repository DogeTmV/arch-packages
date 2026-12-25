use crate::shell::ShellState;
use std::env;
use std::io::Write;
use std::path::PathBuf;

pub fn run(args: &[String], state: &mut ShellState, out: &mut dyn Write) -> i32 {
    let (target, print_target) = match args.first().map(|s| s.as_str()) {
        None => match state.get_var("HOME") {
            Some(home) => (PathBuf::from(home), false),
            None => {
                eprintln!("dogesh: cd: HOME not set");
                return 1;
            }
        },
        Some("-") => match state.get_var("OLDPWD") {
            Some(old) => (PathBuf::from(old), true),
            None => {
                eprintln!("dogesh: cd: OLDPWD not set");
                return 1;
            }
        },
        Some(dir) => (PathBuf::from(dir), false),
    };

    let prev = state.cwd.to_string_lossy().to_string();
    let dest = if target.is_absolute() {
        target
    } else {
        state.cwd.join(target)
    };

    if let Err(err) = env::set_current_dir(&dest) {
        eprintln!("dogesh: cd: {}: {err}", dest.display());
        return 1;
    }

    let new_cwd = env::current_dir().unwrap_or(dest);
    let new_str = new_cwd.to_string_lossy().to_string();
    state.set_exported("OLDPWD", prev);
    state.set_exported("PWD", new_str.clone());
    state.cwd = new_cwd;

    if print_target {
        let _ = writeln!(out, "{new_str}");
    }
    0
}

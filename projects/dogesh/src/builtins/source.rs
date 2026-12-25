use crate::shell::ShellState;
use std::path::Path;

pub fn run(args: &[String], state: &mut ShellState) -> i32 {
    let Some(path) = args.first() else {
        eprintln!("dogesh: source: filename argument required");
        return 2;
    };
    let p = Path::new(path);
    let target = if p.is_absolute() {
        p.to_path_buf()
    } else {
        state.cwd.join(p)
    };
    if !target.exists() {
        eprintln!("dogesh: source: {}: No such file or directory", target.display());
        return 1;
    }
    state.load_rc_file(&target, None)
}

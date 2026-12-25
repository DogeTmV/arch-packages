use crate::shell::ShellState;

pub fn run(args: &[String], state: &mut ShellState) -> i32 {
    let code = match args.first() {
        None => state.last_status,
        Some(raw) => match raw.parse::<i32>() {
            Ok(n) => n,
            Err(_) => {
                eprintln!("dogesh: exit: {raw}: numeric argument required");
                state.should_exit = Some(2);
                return 2;
            }
        },
    };
    state.should_exit = Some(code);
    code
}

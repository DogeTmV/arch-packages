use std::io::Write;

pub fn run(args: &[String], out: &mut dyn Write) -> i32 {
    let (no_newline, rest) = match args.first().map(|s| s.as_str()) {
        Some("-n") => (true, &args[1..]),
        _ => (false, args),
    };
    let joined = rest.join(" ");
    let res = if no_newline {
        write!(out, "{joined}")
    } else {
        writeln!(out, "{joined}")
    };
    if let Err(err) = res {
        eprintln!("dogesh: echo: {err}");
        return 1;
    }
    0
}

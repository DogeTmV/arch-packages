use crate::shell::ShellState;
use std::io::Write;

pub fn run(_args: &[String], state: &ShellState, out: &mut dyn Write) -> i32 {
    let _ = writeln!(
        out,
        "\x1b[1;36m=== System Commands ({}) ===\x1b[0m",
        state.system.distro_name
    );
    if state.system.commands.is_empty() {
        let _ = writeln!(out, "  (none detected — run `dogesh --detect`)");
    } else {
        for (name, expansion) in &state.system.commands {
            if let Some(alt) = state.system.alt_commands.get(name) {
                let _ = writeln!(
                    out,
                    "  \x1b[1;32m{name:<14}\x1b[0m -> {:<22} \x1b[90m(el {name} -> {})\x1b[0m",
                    expansion.join(" "),
                    alt.join(" ")
                );
            } else {
                let _ = writeln!(
                    out,
                    "  \x1b[1;32m{name:<14}\x1b[0m -> {}",
                    expansion.join(" ")
                );
            }
        }
    }

    let _ = writeln!(out, "\n\x1b[1;36m=== Aliases ===\x1b[0m");
    let mut keys: Vec<&String> = state.aliases.keys().collect();
    keys.sort();
    for key in keys {
        let _ = writeln!(out, "  \x1b[36m{key:<14}\x1b[0m -> {}", state.aliases[key]);
    }

    let _ = writeln!(out, "\n\x1b[1;36m=== Helpers ===\x1b[0m");
    let _ = writeln!(
        out,
        "  \x1b[35m{:<14}\x1b[0m -> Explains what any command does in plain English",
        "explain <cmd>"
    );
    let _ = writeln!(
        out,
        "  \x1b[35m{:<14}\x1b[0m -> Analyzes errors / typos and suggests fixes",
        "fix [cmd]"
    );
    let _ = writeln!(
        out,
        "  \x1b[35m{:<14}\x1b[0m -> Updates Doge Shell itself to the latest version",
        "/update"
    );
    let _ = writeln!(
        out,
        "  \x1b[35m{:<14}\x1b[0m -> Sets DogeSh as the default login shell and configures fastfetch",
        "/setshell"
    );
    let _ = writeln!(
        out,
        "  \x1b[35m{:<14}\x1b[0m -> Views or edits Doge Sh settings (startup, prompt, sudo, ...)",
        "/config"
    );

    if !state.sudo_cmds.is_empty() {
        let _ = writeln!(
            out,
            "\n\x1b[1;33m=== Auto-sudo Commands (undo with `nosudo <cmd>`) ===\x1b[0m"
        );
        for cmd in &state.sudo_cmds {
            let _ = writeln!(out, "  {cmd}");
        }
    }
    0
}

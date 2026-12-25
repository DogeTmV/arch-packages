use crate::shell::ShellState;
use std::io::Write;

pub fn run(_args: &[String], state: &ShellState, out: &mut dyn Write) -> i32 {
    let _ = writeln!(out, "=== System Commands ({}) ===", state.system.distro_name);
    if state.system.commands.is_empty() {
        let _ = writeln!(out, "  (none detected — run `dogesh --detect`)");
    } else {
        for (name, expansion) in &state.system.commands {
            if let Some(alt) = state.system.alt_commands.get(name) {
                let _ = writeln!(
                    out,
                    "  {name:<14} -> {:<22} (el {name} -> {})",
                    expansion.join(" "),
                    alt.join(" ")
                );
            } else {
                let _ = writeln!(out, "  {name:<14} -> {}", expansion.join(" "));
            }
        }
    }

    let _ = writeln!(out, "\n=== Aliases ===");
    let mut keys: Vec<&String> = state.aliases.keys().collect();
    keys.sort();
    for key in keys {
        let _ = writeln!(out, "  {key:<14} -> {}", state.aliases[key]);
    }

    if !state.sudo_cmds.is_empty() {
        let _ = writeln!(out, "\n=== Auto-sudo Commands (undo with `nosudo <cmd>`) ===");
        for cmd in &state.sudo_cmds {
            let _ = writeln!(out, "  {cmd}");
        }
    }
    0
}

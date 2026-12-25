use crate::builtins::{BUILTIN_NAMES, KEYWORDS};
use crate::shell::ShellState;
use crate::sudo_session::looks_like_permission_denied;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::process::Command;

pub fn run(args: &[String], state: &ShellState, out: &mut dyn Write) -> i32 {
    let (cmd_tokens, err_text, exit_code) = if !args.is_empty() {
        let same_as_last = state.last_cmd == args.join(" ");
        let err = if same_as_last {
            state.last_stderr.as_str()
        } else {
            ""
        };
        let code = if same_as_last { state.last_status } else { 1 };
        (args.to_vec(), err, code)
    } else if !state.last_cmd.is_empty() {
        let tokens: Vec<String> = state
            .last_cmd
            .split_whitespace()
            .map(String::from)
            .collect();
        (tokens, state.last_stderr.as_str(), state.last_status)
    } else {
        let _ = writeln!(
            out,
            "\x1b[1;36mfix\x1b[0m — explains why a command failed and suggests a fix."
        );
        let _ = writeln!(out, "Usage: fix                     \x1b[90m(analyzes your last failed command)\x1b[0m");
        let _ = writeln!(out, "       fix install pthon       \x1b[90m(checks package spelling)\x1b[0m");
        let _ = writeln!(out, "       fix delete myfolder     \x1b[90m(suggests forcedelete if blocked)\x1b[0m");
        return 0;
    };

    if cmd_tokens.is_empty() {
        return 0;
    }

    let (is_el, head, rest) = if cmd_tokens[0] == "el" && cmd_tokens.len() >= 2 {
        (true, cmd_tokens[1].as_str(), &cmd_tokens[2..])
    } else {
        (false, cmd_tokens[0].as_str(), &cmd_tokens[1..])
    };

    let mut found_hint = false;

    // 1. Package install/remove typo detection (queries real local package DB!).
    if (head == "install" || head == "remove") && !rest.is_empty() {
        let pkg = &rest[0];
        let prefix = if is_el {
            format!("el {head}")
        } else {
            head.to_string()
        };
        let matches = suggest_packages(state, head, pkg);
        if !matches.is_empty() {
            if matches.iter().any(|m| m == pkg) {
                let _ = writeln!(
                    out,
                    "\x1b[32mGood news:\x1b[0m `{pkg}` exists in your package database."
                );
                if !is_el && state.system.alt_pkg_manager.is_some() {
                    let _ = writeln!(
                        out,
                        "\x1b[1mTip:\x1b[0m If it still fails, try refreshing first: \x1b[1;32mupdate\x1b[0m"
                    );
                }
            } else {
                let _ = writeln!(
                    out,
                    "\x1b[33mProblem:\x1b[0m Package `{pkg}` may be misspelled or wasn't found."
                );
                let _ = writeln!(
                    out,
                    "\x1b[1;32mTry:\x1b[0m     {prefix} {}",
                    matches[0]
                );
                if matches.len() > 1 {
                    let _ = writeln!(
                        out,
                        "\x1b[90mOther close matches: {}\x1b[0m",
                        matches[1..].join(", ")
                    );
                }
            }
            found_hint = true;
        } else if !is_el
            && head == "install"
            && let Some(alt) = &state.system.alt_pkg_manager
        {
            let _ = writeln!(
                out,
                "\x1b[33mProblem:\x1b[0m Package `{pkg}` wasn't found in the main repos."
            );
            let _ = writeln!(
                out,
                "\x1b[1;32mTry:\x1b[0m     el install {pkg} \x1b[90m(searches {alt} / AUR)\x1b[0m"
            );
            found_hint = true;
        }
    }

    // 2. `delete` / `rm` errors -> suggest `forcedelete` (with warning!).
    if !found_hint && (head == "delete" || head == "rm") {
        let lower_err = err_text.to_ascii_lowercase();
        let target = rest.first().map(String::as_str).unwrap_or("<file>");
        let denied = looks_like_permission_denied(exit_code, err_text)
            || lower_err.contains("write-protected")
            || lower_err.contains("is a directory")
            || lower_err.contains("not empty")
            || err_text.is_empty();

        if denied {
            let _ = writeln!(
                out,
                "\x1b[33mProblem:\x1b[0m `delete` is safe mode (`rm -ri`) — it stops on protected files, directories, or permission errors."
            );
            let _ = writeln!(
                out,
                "\x1b[1;32mTry:\x1b[0m     forcedelete {target} \x1b[90m(removes immediately without asking!)\x1b[0m"
            );
            if looks_like_permission_denied(exit_code, err_text) {
                let _ = writeln!(
                    out,
                    "\x1b[90mIf it's owned by root, try: sudo rm -rf {target}\x1b[0m"
                );
            }
            found_hint = true;
        }
    }

    // 3. Permission denied on any other command.
    if !found_hint && looks_like_permission_denied(exit_code, err_text) {
        let full = cmd_tokens.join(" ");
        let _ = writeln!(
            out,
            "\x1b[33mProblem:\x1b[0m `{head}` didn't have permission to run."
        );
        let _ = writeln!(out, "\x1b[1;32mTry:\x1b[0m     sudo {full}");
        let _ = writeln!(
            out,
            "\x1b[90mNote: Doge Shell automatically retries admin commands with sudo when running interactively.\x1b[0m"
        );
        found_hint = true;
    }

    // 4. `yay` / `paru` / `makepkg` run as root warning.
    if !found_hint
        && (head == "yay" || head == "paru" || head == "makepkg")
        && err_text.to_ascii_lowercase().contains("root")
    {
        let _ = writeln!(
            out,
            "\x1b[33mProblem:\x1b[0m `{head}` refuses to run as root (`sudo`)."
        );
        let _ = writeln!(
            out,
            "\x1b[1;32mTry:\x1b[0m     {} \x1b[90m(without sudo)\x1b[0m",
            cmd_tokens.join(" ")
        );
        found_hint = true;
    }

    // 5. Missing file / directory -> check current folder for close matches.
    if !found_hint && err_text.to_ascii_lowercase().contains("no such file or directory") {
        if let Some(arg) = rest.first()
            && let Some(closest) = suggest_local_file(&state.cwd, arg)
        {
            let _ = writeln!(
                out,
                "\x1b[33mProblem:\x1b[0m `{arg}` does not exist here."
            );
            let _ = writeln!(
                out,
                "\x1b[1;32mTry:\x1b[0m     {} {closest}",
                if is_el {
                    format!("el {head}")
                } else {
                    head.to_string()
                }
            );
            found_hint = true;
        }
    }

    // 6. Command typo / not found -> Levenshtein match against built-ins, aliases, friendly commands, and PATH.
    if !found_hint && !is_known_command(head, state) {
        let matches = suggest_commands(head, state);
        if !matches.is_empty() {
            let rest_str = if rest.is_empty() {
                String::new()
            } else {
                format!(" {}", rest.join(" "))
            };
            let prefix = if is_el { "el " } else { "" };
            let _ = writeln!(
                out,
                "\x1b[33mProblem:\x1b[0m `{head}` isn't a recognized command."
            );
            let _ = writeln!(
                out,
                "\x1b[1;32mTry:\x1b[0m     {prefix}{}{rest_str}",
                matches[0]
            );
            if matches.len() > 1 {
                let _ = writeln!(
                    out,
                    "\x1b[90mOther close matches: {}\x1b[0m",
                    matches[1..].join(", ")
                );
            }
            found_hint = true;
        }
    }

    if !found_hint {
        let _ = writeln!(
            out,
            "\x1b[33mCouldn't find an automatic fix for:\x1b[0m {}",
            cmd_tokens.join(" ")
        );
        if !err_text.is_empty() {
            let first_line = err_text.lines().next().unwrap_or(err_text);
            let _ = writeln!(out, "\x1b[90mLast error: {first_line}\x1b[0m");
        }
        let _ = writeln!(
            out,
            "\x1b[90mTry `explain {head}` to see how this command works.\x1b[0m"
        );
        return 1;
    }

    0
}

fn is_known_command(name: &str, state: &ShellState) -> bool {
    BUILTIN_NAMES.contains(&name)
        || KEYWORDS.contains(&name)
        || state.aliases.contains_key(name)
        || state.system.commands.contains_key(name)
        || crate::sys_detect::find_executable_in_path(name, state.get_var("PATH").unwrap_or(""))
            .is_some()
}

fn suggest_commands(target: &str, state: &ShellState) -> Vec<String> {
    // Prefer Doge Shell's own commands and aliases when edit distance ties
    // with an unrelated binary on PATH (e.g. `lits` -> `list`, not `bits`).
    let mut candidates: BTreeMap<String, u8> = BTreeMap::new();
    for &b in BUILTIN_NAMES {
        candidates.insert(b.to_string(), 0);
    }
    for k in state.aliases.keys() {
        candidates.entry(k.clone()).or_insert(0);
    }
    for k in state.system.commands.keys() {
        candidates.entry(k.clone()).or_insert(0);
    }
    for dir in state.get_var("PATH").unwrap_or("").split(':') {
        if dir.is_empty() {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && name.len().abs_diff(target.len()) <= 2
            {
                candidates.entry(name.to_string()).or_insert(1);
            }
        }
    }

    let target_lower = target.to_ascii_lowercase();
    let mut scored: Vec<(usize, u8, String)> = candidates
        .into_iter()
        .filter_map(|(cand, priority)| {
            let d = levenshtein(&target_lower, &cand.to_ascii_lowercase());
            (d <= 2).then_some((d, priority, cand))
        })
        .collect();
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    scored.dedup_by(|a, b| a.2 == b.2);
    scored.into_iter().take(5).map(|(_, _, s)| s).collect()
}

fn suggest_packages(state: &ShellState, action: &str, target: &str) -> Vec<String> {
    let pm = state.system.pkg_manager.as_deref().unwrap_or("");
    let output = match (pm, action) {
        ("pacman", "install") => Command::new("pacman").arg("-Ssq").output().ok(),
        ("pacman", "remove") => Command::new("pacman").arg("-Qq").output().ok(),
        ("apt", "install") => Command::new("apt-cache").arg("pkgnames").output().ok(),
        ("apt", "remove") => Command::new("dpkg-query")
            .args(["-W", "-f=${Package}\n"])
            .output()
            .ok(),
        ("apk", "remove") => Command::new("apk").arg("info").output().ok(),
        _ => None,
    };

    let Some(out) = output else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let max_dist = if target.len() <= 4 { 1 } else { 2 };
    let iter = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.len().abs_diff(target.len()) <= max_dist);
    top_matches(target, iter.map(String::from), max_dist, 5)
}

fn suggest_local_file(cwd: &std::path::Path, target: &str) -> Option<String> {
    let entries = fs::read_dir(cwd).ok()?;
    let names = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(String::from));
    let max_dist = if target.len() <= 4 { 1 } else { 3 };
    top_matches(target, names, max_dist, 1).into_iter().next()
}

fn top_matches<I>(target: &str, candidates: I, max_dist: usize, limit: usize) -> Vec<String>
where
    I: Iterator<Item = String>,
{
    let target_lower = target.to_ascii_lowercase();
    let mut scored: Vec<(usize, String)> = Vec::new();
    for cand in candidates {
        let cand_lower = cand.to_ascii_lowercase();
        let d = levenshtein(&target_lower, &cand_lower);
        if d <= max_dist {
            scored.push((d, cand));
        }
    }
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    scored.dedup_by(|a, b| a.1 == b.1);
    scored.into_iter().take(limit).map(|(_, s)| s).collect()
}

/// Optimal string alignment (Damerau-Levenshtein) distance so adjacent swaps
/// like `lits` -> `list` count as 1 typo instead of 2.
pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let m = a.len();
    let n = b.len();
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for i in 0..=m {
        dp[i][0] = i;
    }
    for j in 0..=n {
        dp[0][j] = j;
    }
    for i in 1..=m {
        for j in 1..=n {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            dp[i][j] = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                dp[i][j] = dp[i][j].min(dp[i - 2][j - 2] + 1);
            }
        }
    }
    dp[m][n]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levenshtein_finds_typos() {
        assert_eq!(levenshtein("pthon", "python"), 1);
        assert_eq!(levenshtein("lits", "list"), 1);
        assert_eq!(levenshtein("instal", "install"), 1);
        assert_eq!(levenshtein("same", "same"), 0);
    }

    #[test]
    fn top_matches_orders_closest_first() {
        let items = vec!["perl", "python", "patch", "pytho"]
            .into_iter()
            .map(String::from);
        let matches = top_matches("pthon", items, 2, 3);
        assert_eq!(matches[0], "python");
    }
}

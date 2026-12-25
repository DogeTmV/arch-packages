use crate::shell::ShellState;
use crate::sys_detect::find_executable_in_path;
use std::cmp::Ordering;
use std::io::Write;
use std::process::{Command, Stdio};

const PACKAGE_NAME: &str = "dogesh";

/// Commands that refresh the package index at startup without prompting
/// (uses `sudo -n`; the interactive sudo session normally authenticates first).
fn startup_refresh_steps(pkg_manager: &str) -> Vec<Vec<&'static str>> {
    match pkg_manager {
        "pacman" => vec![vec!["sudo", "-n", "pacman", "-Sy", "--noconfirm"]],
        "apt" => vec![vec!["sudo", "-n", "apt", "update"]],
        "dnf" => vec![vec!["sudo", "-n", "dnf", "-q", "makecache"]],
        "zypper" => vec![vec!["sudo", "-n", "zypper", "--non-interactive", "refresh"]],
        "apk" => vec![vec!["sudo", "-n", "apk", "update"]],
        _ => Vec::new(),
    }
}

/// Refreshes the package manager's repository databases so the startup update
/// check sees newly published versions. Never prompts for a password or fails
/// loudly; returns whether the refresh succeeded.
pub fn refresh_repo(state: &ShellState) -> bool {
    let Some(manager) = state.system.pkg_manager.as_deref() else {
        return false;
    };
    let steps = startup_refresh_steps(manager);
    if steps.is_empty() {
        return false;
    }
    let path_var = state.get_var("PATH").unwrap_or("");
    let mut ok = true;
    for step in steps {
        let Some(program) = step.first() else {
            continue;
        };
        let Some(exe) = find_executable_in_path(program, path_var) else {
            ok = false;
            break;
        };
        let status = Command::new(exe)
            .args(&step[1..])
            .current_dir(&state.cwd)
            .env_clear()
            .envs(state.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !status.map(|s| s.success()).unwrap_or(false) {
            ok = false;
            break;
        }
    }
    ok
}

/// Package-manager commands used to update Doge Shell itself.
pub fn update_steps(state: &ShellState) -> Vec<Vec<String>> {
    let raw: Vec<&[&str]> = match state.system.pkg_manager.as_deref() {
        Some("pacman") => vec![&["sudo", "pacman", "-Sy", "--needed", PACKAGE_NAME]],
        Some("apt") => vec![
            &["sudo", "apt", "update"],
            &["sudo", "apt", "install", "--only-upgrade", "-y", PACKAGE_NAME],
        ],
        Some("dnf") => vec![&["sudo", "dnf", "upgrade", "--refresh", "-y", PACKAGE_NAME]],
        Some("zypper") => vec![
            &["sudo", "zypper", "--non-interactive", "refresh"],
            &["sudo", "zypper", "--non-interactive", "update", PACKAGE_NAME],
        ],
        Some("apk") => vec![
            &["sudo", "apk", "update"],
            &["sudo", "apk", "upgrade", PACKAGE_NAME],
        ],
        Some("xbps") => vec![&["sudo", "xbps-install", "-S", PACKAGE_NAME]],
        _ => Vec::new(),
    };
    raw.into_iter()
        .map(|parts| parts.iter().map(|s| (*s).to_string()).collect())
        .collect()
}

/// Runs `/update`: refresh the package index and upgrade the `dogesh` package.
pub fn run(state: &ShellState, out: &mut dyn Write) -> i32 {
    let steps = update_steps(state);
    if steps.is_empty() {
        let _ = writeln!(
            out,
            "\x1b[33mDoge Shell:\x1b[0m couldn't detect a package manager to update with. Run `dogesh --detect` and try again."
        );
        return 1;
    }

    let _ = writeln!(out, "\x1b[1;36m/update\x1b[0m — updating Doge Shell...");
    let mut status = 0;
    for step in steps {
        status = run_step(&step, state, out);
        if status != 0 {
            break;
        }
    }

    if status == 0 {
        let _ = writeln!(
            out,
            "\x1b[1;32mDoge Shell is up to date.\x1b[0m Restart dogesh to use the new version."
        );
    } else {
        let _ = writeln!(
            out,
            "\x1b[1;31mDoge Shell update failed\x1b[0m (exit code {status})."
        );
    }
    status
}

fn run_step(step: &[String], state: &ShellState, out: &mut dyn Write) -> i32 {
    let Some(program) = step.first() else {
        return 0;
    };
    let path_var = state.get_var("PATH").unwrap_or("");
    let Some(exe) = find_executable_in_path(program, path_var) else {
        let _ = writeln!(out, "dogesh: /update: `{program}` not found");
        return 127;
    };

    let mut cmd = Command::new(exe);
    cmd.args(&step[1..])
        .current_dir(&state.cwd)
        .env_clear()
        .envs(state.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    match cmd.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(err) => {
            let _ = writeln!(out, "dogesh: /update: {program}: {err}");
            1
        }
    }
}

/// Returns `(installed_version, available_version)` when a newer `dogesh`
/// package is available in the configured repository database.
pub fn check_for_update(state: &ShellState) -> Option<(String, String)> {
    if state.system.pkg_manager.as_deref() != Some("pacman") {
        return None;
    }

    let installed_out = run_capture(state, "pacman", &["-Q", PACKAGE_NAME])?;
    let installed = installed_out
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .to_string();

    let info = run_capture(state, "pacman", &["-Si", PACKAGE_NAME])?;
    let available = info.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "Version").then(|| value.trim().to_string())
    })?;

    if compare_versions(&available, &installed) == Ordering::Greater {
        Some((installed, available))
    } else {
        None
    }
}

/// Builds the user-facing notification shown at interactive startup.
pub fn update_notice(state: &ShellState) -> Option<String> {
    let (installed, available) = check_for_update(state)?;
    let mut msg = String::new();
    msg.push_str("\n\x1b[1;33m╭─ Update available ─────────────────────────────╮\x1b[0m\n");
    msg.push_str(&format!(
        "\x1b[1;33m│\x1b[0m Doge Shell \x1b[1m{available}\x1b[0m is available (installed: {installed}).\n"
    ));
    msg.push_str("\x1b[1;33m│\x1b[0m Run \x1b[1;32m/update\x1b[0m to install it.\n");
    msg.push_str("\x1b[1;33m╰────────────────────────────────────────────────╯\x1b[0m");
    Some(msg)
}

pub fn notify_if_available(state: &ShellState) {
    refresh_repo(state);
    if let Some(msg) = update_notice(state) {
        println!("{msg}");
    }
}

fn run_capture(state: &ShellState, program: &str, args: &[&str]) -> Option<String> {
    let path_var = state.get_var("PATH").unwrap_or("");
    let exe = find_executable_in_path(program, path_var)?;
    let output = Command::new(exe)
        .args(args)
        .current_dir(&state.cwd)
        .env_clear()
        .envs(state.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[derive(Debug, PartialEq, Eq)]
enum VerPart {
    Num(u64),
    Text(String),
}

fn version_parts(version: &str) -> Vec<VerPart> {
    let mut parts = Vec::new();
    let mut chars = version.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_ascii_digit() {
            let mut digits = String::from(ch);
            while let Some(next) = chars.peek()
                && next.is_ascii_digit()
            {
                digits.push(*next);
                chars.next();
            }
            parts.push(VerPart::Num(digits.parse().unwrap_or(u64::MAX)));
        } else {
            parts.push(VerPart::Text(ch.to_string()));
        }
    }
    parts
}

fn compare_versions(a: &str, b: &str) -> Ordering {
    let a = version_parts(a);
    let b = version_parts(b);
    for (x, y) in a.iter().zip(b.iter()) {
        let ord = match (x, y) {
            (VerPart::Num(x), VerPart::Num(y)) => x.cmp(y),
            (VerPart::Text(x), VerPart::Text(y)) => x.cmp(y),
            _ => format!("{x:?}").cmp(&format!("{y:?}")),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use std::sync::{Mutex, MutexGuard};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    // These tests write executable shell scripts and then run them. Without
    // serializing, a forked child from another test can inherit the write fd
    // for a script in this test and make `exec` fail intermittently with
    // ETXTBSY.
    static SPAWN_LOCK: Mutex<()> = Mutex::new(());

    fn serial() -> MutexGuard<'static, ()> {
        SPAWN_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Write scripts via a temporary file and rename them into place. Writing
    /// an executable in place while another test thread forks can make `exec`
    /// fail intermittently with ETXTBSY.
    fn write_exec_atomic(path: &Path, body: &str) {
        let tmp = path.with_file_name(format!(
            ".{}.tmp.{}",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("script"),
            std::process::id()
        ));
        fs::write(&tmp, body).unwrap();
        let mut perms = fs::metadata(&tmp).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&tmp, perms).unwrap();
        fs::rename(&tmp, path).unwrap();
    }

    fn fake_state(script: &str) -> (ShellState, PathBuf) {
        let id = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "dogesh_update_unit_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let pacman = dir.join("pacman");
        write_exec_atomic(&pacman, script);

        let mut state = ShellState::new_bare();
        state.env.insert(
            "PATH".to_string(),
            format!("{}:/usr/bin:/bin", dir.display()),
        );
        state.cwd = dir.clone();
        state.system.pkg_manager = Some("pacman".to_string());
        (state, dir)
    }

    #[test]
    fn detects_newer_package_version() {
        let _guard = serial();
        let (state, dir) = fake_state(
            "#!/bin/sh\n\
             if [ \"$1\" = \"-Q\" ]; then echo 'dogesh 0.1.0-4'; exit 0; fi\n\
             if [ \"$1\" = \"-Si\" ]; then echo 'Name            : dogesh'; echo 'Version         : 0.1.0-5'; exit 0; fi\n\
             exit 1\n",
        );
        let notice = update_notice(&state).expect("expected update notice");
        assert!(notice.contains("0.1.0-5"));
        assert!(notice.contains("/update"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignores_same_or_older_repo_version() {
        let _guard = serial();
        let (state, dir) = fake_state(
            "#!/bin/sh\n\
             if [ \"$1\" = \"-Q\" ]; then echo 'dogesh 0.1.0-5'; exit 0; fi\n\
             if [ \"$1\" = \"-Si\" ]; then echo 'Version         : 0.1.0-5'; exit 0; fi\n\
             exit 1\n",
        );
        assert!(check_for_update(&state).is_none());

        let parsed = version_parts("0.1.0-5");
        assert_eq!(parsed, version_parts("0.1.0-5"));
        assert_eq!(compare_versions("0.1.0-10", "0.1.0-4"), Ordering::Greater);
        assert_eq!(compare_versions("0.1.0-4", "0.1.0-5"), Ordering::Less);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_refreshes_repo_database_before_checking() {
        let _guard = serial();
        let (mut state, dir) = fake_state(
            "#!/bin/sh\necho \"$*\" >> \"$LOG\"\nif [ \"$1\" = \"-Sy\" ]; then exit 0; fi\nif [ \"$1\" = \"-Q\" ]; then echo 'dogesh 0.1.0-6'; exit 0; fi\nif [ \"$1\" = \"-Si\" ]; then echo 'Version         : 0.1.0-7'; exit 0; fi\nexit 1\n",
        );
        let log = dir.join("calls.log");
        let sudo = format!(
            "#!/bin/sh\necho \"sudo $*\" >> \"$LOG\"\nif [ \"$1\" = \"-n\" ]; then shift; fi\nshift\nexec \"{}/pacman\" \"$@\"\n",
            dir.display()
        );
        write_exec_atomic(&dir.join("sudo"), &sudo);
        state
            .env
            .insert("LOG".to_string(), log.display().to_string());

        assert!(refresh_repo(&state));
        let notice = update_notice(&state).expect("expected update notice");
        assert!(notice.contains("0.1.0-7"));
        let calls = fs::read_to_string(&log).unwrap();
        assert!(
            calls.starts_with("sudo -n pacman -Sy --noconfirm"),
            "calls: {calls}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_pacman_update_command() {
        let _guard = serial();
        let (state, dir) = fake_state("#!/bin/sh\nexit 0\n");
        let steps = update_steps(&state);
        assert_eq!(
            steps,
            vec![vec![
                "sudo".to_string(),
                "pacman".to_string(),
                "-Sy".to_string(),
                "--needed".to_string(),
                "dogesh".to_string()
            ]]
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

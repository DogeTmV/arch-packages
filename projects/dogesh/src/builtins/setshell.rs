use crate::fastfetch;
use crate::shell::ShellState;
use crate::terminals;
use crate::version::{SHELL_NAME, display_version};
use std::env;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const SHELLS_FILE: &str = "/etc/shells";

pub fn run(_args: &[String], state: &ShellState, out: &mut dyn Write) -> i32 {
    let exe = match env::current_exe() {
        Ok(path) => path.canonicalize().unwrap_or(path),
        Err(err) => {
            let _ = writeln!(out, "dogesh: /setshell: cannot locate dogesh binary: {err}");
            return 1;
        }
    };
    let exe_str = exe.to_string_lossy().to_string();
    let is_root = unsafe { libc::geteuid() == 0 };

    // 1. Make sure the shell is listed in /etc/shells (chsh requires it).
    let script = format!(
        "grep -qxF \"$1\" {SHELLS_FILE} || printf '%s\\n' \"$1\" >> {SHELLS_FILE}"
    );
    let shells_status = if is_root {
        Command::new("sh")
            .args(["-c", &script, "sh", &exe_str])
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
    } else {
        Command::new("sudo")
            .args(["sh", "-c", &script, "sh", &exe_str])
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
    };
    if !shells_status.map(|s| s.success()).unwrap_or(false) {
        let _ = writeln!(
            out,
            "\x1b[31mdogesh: /setshell: couldn't add {exe_str} to {SHELLS_FILE}.\x1b[0m"
        );
        return 1;
    }

    // 2. Change the user's login shell with chsh.
    let user = state
        .get_var("USER")
        .filter(|u| !u.is_empty())
        .map(String::from)
        .or_else(current_username)
        .unwrap_or_else(|| "root".to_string());
    let status = if is_root {
        Command::new("chsh")
            .args(["-s", &exe_str, &user])
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
    } else {
        Command::new("sudo")
            .args(["chsh", "-s", &exe_str, &user])
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
    };
    if !status.map(|s| s.success()).unwrap_or(false) {
        let _ = writeln!(
            out,
            "\x1b[31mdogesh: /setshell: chsh failed; default shell was not changed.\x1b[0m"
        );
        return 1;
    }

    // 3. Make terminal emulators that hardcode a shell (e.g. Konsole profiles
    //    or kitty's `shell` option) launch DogeSh instead of the old shell.
    if let Some(home) = state.home_dir() {
        let config_home = xdg_dir(state, "XDG_CONFIG_HOME", &home.join(".config"));
        let data_home = xdg_dir(state, "XDG_DATA_HOME", &home.join(".local/share"));
        let mut changed_any = false;
        for result in terminals::configure_all(&home, &config_home, &data_home, &exe_str) {
            match result {
                Ok(update) if update.changed => {
                    changed_any = true;
                    let _ = writeln!(
                        out,
                        "\x1b[90m{} config updated ({})\x1b[0m",
                        update.terminal,
                        update.path.display()
                    );
                }
                Ok(_) => {}
                Err(err) => {
                    let _ = writeln!(
                        out,
                        "\x1b[33mWarning:\x1b[0m couldn't update terminal config: {err}"
                    );
                }
            }
        }
        if !changed_any
            && !config_home.join("kitty").join("kitty.conf").is_file()
        {
            let _ = writeln!(
                out,
                "\x1b[90mNo terminal shell override found (Konsole profiles / kitty config are already set or absent).\x1b[0m"
            );
        }
        // Terminals launched through the desktop session may inherit a stale
        // SHELL variable until the next login. Update the systemd/D-Bus user
        // environments too; only do this for a real installed binary so test
        // runs never point the live session at a temporary build.
        if exe_str.starts_with("/usr/bin/") {
            let _ = Command::new("systemctl")
                .args(["--user", "set-environment", &format!("SHELL={exe_str}")])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = Command::new("dbus-update-activation-environment")
                .args(["--systemd", "SHELL"])
                .env("SHELL", &exe_str)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    // 4. Make fastfetch's Shell line show `DogeSh <version>`.
    match fastfetch::install_persistent_config(state) {
        Ok(path) => {
            let _ = writeln!(
                out,
                "\x1b[90mfastfetch config updated ({})\x1b[0m",
                path.display()
            );
        }
        Err(err) => {
            let _ = writeln!(
                out,
                "\x1b[33mWarning:\x1b[0m couldn't update fastfetch config: {err}"
            );
        }
    }

    let _ = writeln!(
        out,
        "\x1b[1;32mDefault shell set to {SHELL_NAME} ({exe_str}).\x1b[0m"
    );
    let _ = writeln!(
        out,
        "fastfetch will show: \x1b[1m{}\x1b[0m",
        display_version()
    );
    let _ = writeln!(
        out,
        "Log out and sign back in for the new login shell everywhere, or open a new terminal window/tab to test DogeSh now."
    );
    0
}

fn xdg_dir(state: &ShellState, key: &str, fallback: &std::path::Path) -> PathBuf {
    state
        .get_var(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| fallback.to_path_buf())
}

fn current_username() -> Option<String> {
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_name.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr((*pw).pw_name)
            .to_str()
            .ok()
            .map(String::from)
    }
}

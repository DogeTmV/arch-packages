use crate::fastfetch;
use crate::shell::ShellState;
use crate::version::{SHELL_NAME, display_version};
use std::env;
use std::io::Write;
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

    // 3. Make fastfetch's Shell line show `DogeSh <version>`.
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
        "Log out and sign back in for the new default shell to take effect."
    );
    0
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

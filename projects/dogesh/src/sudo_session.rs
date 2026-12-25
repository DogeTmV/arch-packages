use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(240);

/// Commands that must never be auto-retried or auto-wrapped with `sudo`
/// (either they break under root, manage auth themselves, or are interactive TUIs).
pub const NEVER_AUTO_SUDO: &[&str] = &[
    "sudo", "su", "passwd", "yay", "paru", "makepkg", "git", "ssh", "scp", "sftp", "vim", "nvim",
    "nano", "less", "man", "htop", "top", "tmux", "screen", "watch", "ping",
];

/// General file/text utilities that may be retried *once* with `sudo` if a specific
/// file denies access, but should NOT be permanently forced to run as root.
pub const GENERAL_FILE_TOOLS: &[&str] = &[
    "cat", "ls", "rm", "cp", "mv", "touch", "mkdir", "rmdir", "head", "tail", "grep", "find",
    "diff", "wc", "chmod", "tar", "zip", "unzip", "curl", "xdg-open",
];

pub fn never_auto_sudo(cmd: &str) -> bool {
    let base = cmd.rsplit('/').next().unwrap_or(cmd);
    NEVER_AUTO_SUDO.contains(&base)
}

pub fn is_general_file_tool(cmd: &str) -> bool {
    let base = cmd.rsplit('/').next().unwrap_or(cmd);
    GENERAL_FILE_TOOLS.contains(&base)
}

/// Checks whether a failed command likely hit a permission / root-privilege error.
pub fn looks_like_permission_denied(exit_code: i32, stderr_tail: &str) -> bool {
    if exit_code == 0 {
        return false;
    }
    if exit_code == 126 {
        return true;
    }
    let lower = stderr_tail.to_ascii_lowercase();
    lower.contains("permission denied")
        || lower.contains("must be root")
        || lower.contains("are you root")
        || lower.contains("root privileges")
        || lower.contains("you cannot perform this operation unless you are root")
        || lower.contains("operation not permitted")
        || lower.contains("authentication is required")
        || lower.contains("interactive authentication required")
        || lower.contains("access denied")
}

/// Manages safe once-per-terminal `sudo` authentication using `sudo`'s own
/// TTY-scoped credential cache. Passwords are NEVER read, stored, or logged
/// by Doge Shell.
pub struct SudoSession {
    active: bool,
    stop: Arc<(Mutex<bool>, Condvar)>,
    keepalive_thread: Option<JoinHandle<()>>,
}

impl Default for SudoSession {
    fn default() -> Self {
        Self::new()
    }
}

impl SudoSession {
    pub fn new() -> Self {
        Self {
            active: false,
            stop: Arc::new((Mutex::new(false), Condvar::new())),
            keepalive_thread: None,
        }
    }

    /// Prompts for `sudo` once at interactive shell startup so later commands
    /// that truly need root don't interrupt the user. Commands still run as the
    /// normal user unless they require `sudo`.
    pub fn authenticate_on_start(&mut self, keepalive_enabled: bool) {
        if sudo_cache_valid() {
            self.active = true;
            if keepalive_enabled {
                self.start_keepalive();
            }
            return;
        }
        println!("Authenticate sudo once for this session (normal commands still run as user):");
        self.ensure_authenticated(keepalive_enabled);
    }

    /// Ensures `sudo` credentials are cached for this terminal session.
    /// Prompts at most once per session (via standard `sudo -v`), then starts
    /// a lightweight `sudo -n -v` keepalive thread if enabled.
    pub fn ensure_authenticated(&mut self, keepalive_enabled: bool) -> bool {
        if self.active && sudo_cache_valid() {
            crate::sudo_guard::ensure_setup();
            return true;
        }
        if sudo_cache_valid() {
            crate::sudo_guard::ensure_setup();
            self.active = true;
            if keepalive_enabled {
                self.start_keepalive();
            }
            return true;
        }
        let ok = Command::new("sudo")
            .arg("-v")
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            self.active = true;
            if keepalive_enabled {
                self.start_keepalive();
            }
            crate::sudo_guard::ensure_setup();
        }
        ok
    }

    fn start_keepalive(&mut self) {
        if self.keepalive_thread.is_some() {
            return;
        }
        let stop = Arc::clone(&self.stop);
        let handle = thread::spawn(move || {
            let (lock, cvar) = &*stop;
            let mut stopped = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            while !*stopped {
                let (guard, _) = match cvar.wait_timeout(stopped, KEEPALIVE_INTERVAL) {
                    Ok(res) => res,
                    Err(poisoned) => poisoned.into_inner(),
                };
                stopped = guard;
                if *stopped {
                    break;
                }
                let refreshed = Command::new("sudo")
                    .args(["-n", "-v"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if !refreshed {
                    break;
                }
            }
        });
        self.keepalive_thread = Some(handle);
    }
}

impl Drop for SudoSession {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.stop;
        if let Ok(mut stopped) = lock.lock() {
            *stopped = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.keepalive_thread.take() {
            let _ = handle.join();
        }
    }
}

fn sudo_cache_valid() -> bool {
    Command::new("sudo")
        .args(["-n", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_permission_denied_patterns() {
        assert!(!looks_like_permission_denied(0, "permission denied"));
        assert!(looks_like_permission_denied(126, ""));
        assert!(looks_like_permission_denied(1, "cat: /etc/shadow: Permission denied"));
        assert!(looks_like_permission_denied(
            1,
            "error: you cannot perform this operation unless you are root."
        ));
        assert!(!looks_like_permission_denied(1, "No such file or directory"));
    }

    #[test]
    fn guards_no_sudo_and_file_tools() {
        assert!(never_auto_sudo("yay"));
        assert!(never_auto_sudo("/usr/bin/makepkg"));
        assert!(never_auto_sudo("sudo"));
        assert!(!never_auto_sudo("systemctl"));
        assert!(is_general_file_tool("cat"));
        assert!(!is_general_file_tool("systemctl"));
    }
}

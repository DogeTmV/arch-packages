use std::env;
use std::fs::{self, File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

static STOP: AtomicBool = AtomicBool::new(false);

/// Clears the invoking user's cached sudo credentials without prompting.
pub fn clear_cached_sudo() {
    let _ = Command::new("sudo")
        .arg("-K")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Content for the sudoers drop-in that makes sudo credentials persist for the
/// whole login session (never time out) and share them across terminals.
pub fn sudoers_dropin_content() -> String {
    "Defaults timestamp_timeout=-1\nDefaults timestamp_type=global\n".to_string()
}

/// Content for the user systemd unit that runs the sudo guard.
pub fn systemd_unit_content(exec: &str) -> String {
    format!(
        "[Unit]\nDescription=Doge Shell sudo guard\n\n[Service]\nExecStart={exec} --sudo-guard\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n"
    )
}

/// Installs the sudoers drop-in and the user systemd unit, then starts the
/// guard if a sudo credential cache is already available.
pub fn ensure_setup() {
    ensure_systemd_unit();
    if sudo_cache_valid() {
        ensure_sudoers_dropin();
        ensure_running();
    }
}

fn sudoers_dropin_path() -> PathBuf {
    PathBuf::from("/etc/sudoers.d/90_dogesh")
}

fn ensure_sudoers_dropin() {
    let path = sudoers_dropin_path();
    if path.is_file()
        && fs::read_to_string(&path)
            .map(|c| c == sudoers_dropin_content())
            .unwrap_or(false)
    {
        return;
    }
    let tmp = std::env::temp_dir().join("dogesh-sudoers");
    fs::write(&tmp, sudoers_dropin_content()).unwrap();
    let _ = Command::new("sudo")
        .arg("cp")
        .arg(&tmp)
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn systemd_unit_path() -> PathBuf {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".config/systemd/user/dogesh-sudo-guard.service")
}

fn ensure_systemd_unit() {
    let path = systemd_unit_path();
    if path.is_file() {
        return;
    }
    let exe = env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "/usr/bin/dogesh".to_string());
    let content = systemd_unit_content(&exe);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&path, content);
}

/// Starts the background guard after a successful sudo authentication. The
/// guard clears the shared sudo timestamp when the screen is locked, the login
/// session ends, or the computer is shut down. It runs as a transient systemd
/// user service when available, otherwise as a detached helper process.
pub fn ensure_running() {
    if !sudo_cache_valid() {
        return;
    }
    if systemctl_user_available() {
        let started = Command::new("systemctl")
            .args(["--user", "start", "dogesh-sudo-guard.service"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if started {
            return;
        }
    }
    spawn_detached_guard();
}

fn systemctl_user_available() -> bool {
    let has_bus = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .map(|dir| dir.join("bus").exists())
        .unwrap_or(false)
        || env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some();
    if !has_bus {
        return false;
    }
    let path = env::var("PATH").unwrap_or_default();
    crate::sys_detect::find_executable_in_path("systemctl", &path).is_some()
}

fn spawn_detached_guard() {
    let Ok(exe) = env::current_exe() else {
        return;
    };
    let mut cmd = Command::new(exe);
    cmd.arg("--sudo-guard")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let _ = cmd.spawn();
}

extern "C" fn handle_signal(_sig: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    unsafe {
        libc::signal(libc::SIGTERM, handle_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, handle_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGHUP, handle_signal as *const () as libc::sighandler_t);
    }
}

fn runtime_dir() -> PathBuf {
    env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let uid = unsafe { libc::geteuid() };
            env::temp_dir().join(format!("dogesh-{uid}"))
        })
}

fn acquire_lock() -> Option<File> {
    let dir = runtime_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("dogesh-sudo-guard.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(&path)
        .ok()?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 { Some(file) } else { None }
}

/// Background guard loop (`dogesh --sudo-guard`). Exits as soon as sudo's cache
/// is gone, the screen is locked, or the login session disappears.
pub fn run_guard() -> i32 {
    let Some(_lock) = acquire_lock() else {
        return 0;
    };
    install_signal_handlers();
    let user = current_username().unwrap_or_else(|| "root".to_string());
    let mut ticks: u64 = 0;

    loop {
        if STOP.load(Ordering::SeqCst) {
            clear_cached_sudo();
            return 0;
        }
        if ticks % 2 == 0 {
            if !sudo_cache_valid() {
                return 0;
            }
            if session_locked_or_gone(&user) || lockscreen_process_running() {
                clear_cached_sudo();
                return 0;
            }
        }
        if ticks > 0 && ticks % 240 == 0 && !refresh_sudo() {
            return 0;
        }
        for _ in 0..10 {
            if STOP.load(Ordering::SeqCst) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        ticks = ticks.wrapping_add(1);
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

fn refresh_sudo() -> bool {
    Command::new("sudo")
        .args(["-n", "-v"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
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

fn resolve_session_id(user: &str) -> Option<String> {
    if let Some(id) = env::var("XDG_SESSION_ID").ok().filter(|v| !v.trim().is_empty()) {
        if loginctl_show_session(&id).is_some() {
            return Some(id);
        }
    }
    let output = Command::new("loginctl")
        .args(["show-user", user, "-p", "Display", "--value"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if id.is_empty() || id == "0" {
        None
    } else {
        Some(id)
    }
}

fn loginctl_show_session(id: &str) -> Option<String> {
    let output = Command::new("loginctl")
        .args(["show-session", id, "-p", "LockedHint", "--value"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn session_locked_or_gone(user: &str) -> bool {
    let Some(id) = resolve_session_id(user) else {
        return false;
    };
    match loginctl_show_session(&id) {
        Some(value) => value.eq_ignore_ascii_case("yes"),
        // The session existed when we resolved it and now loginctl no longer
        // knows it: the user logged out.
        None => true,
    }
}

fn lockscreen_process_running() -> bool {
    if let Some(home) = env::var_os("HOME") {
        let marker = PathBuf::from(home).join(".cache/rice/lock-active");
        if marker.is_file() {
            return true;
        }
    }
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let base = entry.path();
        let comm = fs::read_to_string(base.join("comm")).unwrap_or_default();
        let comm = comm.trim();
        if is_lock_process_name(comm) {
            return true;
        }
        if (comm == "qs" || comm == "quickshell")
            && let Ok(cmdline) = fs::read(base.join("cmdline"))
            && cmdline.windows(b"rice-lockscreen".len()).any(|w| w == b"rice-lockscreen")
        {
            return true;
        }
    }
    false
}

fn is_lock_process_name(name: &str) -> bool {
    matches!(
        name,
        "hyprlock"
            | "swaylock"
            | "swaylock-effects"
            | "i3lock"
            | "i3lock-color"
            | "xsecurelock"
            | "xscreensaver"
            | "gnome-screensaver"
            | "kscreenlocker_greet"
            | "kscreenlocker"
            | "xfce4-screensaver"
            | "mate-screensaver"
            | "light-locker"
            | "betterlockscreen"
            | "gtklock"
            | "waylock"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_common_lockscreen_processes() {
        assert!(is_lock_process_name("hyprlock"));
        assert!(is_lock_process_name("swaylock"));
        assert!(is_lock_process_name("kscreenlocker_greet"));
        assert!(!is_lock_process_name("dogesh"));
        assert!(!is_lock_process_name("qs"));
    }

    #[test]
    fn sudoers_dropin_content_sets_global_no_timeout() {
        let content = sudoers_dropin_content();
        assert!(content.contains("Defaults timestamp_timeout=-1"), "content: {content}");
        assert!(content.contains("Defaults timestamp_type=global"), "content: {content}");
    }

    #[test]
    fn systemd_unit_content_references_dogesh_guard() {
        let content = systemd_unit_content("/usr/bin/dogesh");
        assert!(content.contains("ExecStart=/usr/bin/dogesh --sudo-guard"), "content: {content}");
        assert!(content.contains("[Install]"), "content: {content}");
    }
}

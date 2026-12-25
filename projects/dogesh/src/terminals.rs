use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// A terminal emulator config that was checked/updated by `/setshell`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalUpdate {
    pub terminal: &'static str,
    pub path: PathBuf,
    pub changed: bool,
}

/// Updates terminal emulator configs that hardcode or inherit an old shell, so
/// they launch DogeSh instead of overriding the login shell changed by `chsh`.
///
/// Only user-level configs are written. If a system-wide Konsole profile is the
/// active default, it is copied to the user's profile directory and patched
/// there, so package updates to the system profile cannot undo it.
pub fn configure_all(
    home: &Path,
    config_home: &Path,
    data_home: &Path,
    dogesh: &str,
) -> Vec<Result<TerminalUpdate, String>> {
    let system_dirs = system_konsole_dirs();
    let kitty_installed = command_in_path("kitty");
    configure_all_with(
        home,
        config_home,
        data_home,
        &system_dirs,
        kitty_installed,
        dogesh,
    )
}

fn configure_all_with(
    home: &Path,
    config_home: &Path,
    data_home: &Path,
    system_konsole_dirs: &[PathBuf],
    kitty_installed: bool,
    dogesh: &str,
) -> Vec<Result<TerminalUpdate, String>> {
    let mut updates = Vec::new();

    // Kitty falls back to $SHELL when no `shell` option is present, so a
    // desktop session started before `chsh` keeps launching the old shell.
    // Create the user config when kitty is installed but has no config yet.
    let kitty = config_home.join("kitty").join("kitty.conf");
    if kitty.is_file() || (kitty_installed && !kitty.exists()) {
        updates.push(update_kitty(&kitty, dogesh));
    }

    let mut konsole_dirs = BTreeSet::new();
    konsole_dirs.insert(data_home.join("konsole"));
    konsole_dirs.insert(config_home.join("konsole"));
    konsole_dirs.insert(home.join(".kde").join("share").join("apps").join("konsole"));
    for dir in &konsole_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut profiles: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("profile"))
            })
            .collect();
        profiles.sort();
        for profile in profiles {
            updates.push(update_konsole_profile(&profile, dogesh));
        }
    }

    // Konsole's built-in fallback profile uses $SHELL too. Make sure the
    // currently selected profile exists in the user's profile directory and
    // explicitly starts DogeSh. If it only exists system-wide (e.g. the distro
    // default profile), shadow it with a patched user copy. When no default
    // is configured, Konsole uses `Shell.profile`, so that is the fallback.
    let active = konsole_default_profile(config_home).unwrap_or_else(|| "Shell.profile".to_string());
    let active_in_user_dir = konsole_dirs.iter().any(|dir| dir.join(&active).is_file());
    if !active_in_user_dir {
        updates.push(ensure_konsole_default(data_home, system_konsole_dirs, &active, dogesh));
    }

    updates
}

fn system_konsole_dirs() -> Vec<PathBuf> {
    let mut dirs = BTreeSet::new();
    if let Some(xdg) = env::var_os("XDG_DATA_DIRS") {
        for base in env::split_paths(&xdg) {
            dirs.insert(base.join("konsole"));
            dirs.insert(base.join("apps").join("konsole"));
        }
    }
    dirs.insert(PathBuf::from("/usr/local/share/konsole"));
    dirs.insert(PathBuf::from("/usr/share/konsole"));
    dirs.insert(PathBuf::from("/usr/share/apps/konsole"));
    dirs.into_iter().collect()
}

fn command_in_path(name: &str) -> bool {
    let path = env::var("PATH").unwrap_or_default();
    crate::sys_detect::find_executable_in_path(name, &path).is_some()
}

fn update_kitty(path: &Path, dogesh: &str) -> Result<TerminalUpdate, String> {
    let existed = path.is_file();
    let content = if existed {
        fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?
    } else {
        String::new()
    };

    // Kitty applies options in file order, including includes. Appending the
    // `shell` line at the very end makes it win over every existing `shell`
    // (kitty.conf often has `shell fish` and an included theme file that also
    // sets it). Treat the config as already configured only when DogeSh is the
    // last shell directive AND no include follows it (an include could set
    // `shell` again).
    let lines: Vec<&str> = content.lines().collect();
    let last_shell_idx = lines.iter().rposition(|line| {
        let trimmed = line.trim();
        !trimmed.starts_with('#') && trimmed.split_whitespace().next() == Some("shell")
    });
    let last_shell = last_shell_idx.and_then(|idx| {
        lines[idx]
            .trim()
            .split_whitespace()
            .nth(1)
            .map(String::from)
    });
    let include_after_last_shell = last_shell_idx.is_some_and(|idx| {
        lines[idx + 1..].iter().any(|line| {
            let trimmed = line.trim();
            !trimmed.starts_with('#')
                && matches!(
                    trimmed.split_whitespace().next(),
                    Some("include") | Some("globinclude")
                )
        })
    });

    if existed
        && last_shell.as_deref() == Some(dogesh)
        && !include_after_last_shell
    {
        return Ok(TerminalUpdate {
            terminal: "kitty",
            path: path.to_path_buf(),
            changed: false,
        });
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut patched = content;
    if !patched.is_empty() && !patched.ends_with('\n') {
        patched.push('\n');
    }
    patched.push_str(&format!(
        "# DogeSh default shell (added by /setshell)\nshell {dogesh}\n"
    ));
    fs::write(path, patched).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(TerminalUpdate {
        terminal: "kitty",
        path: path.to_path_buf(),
        changed: true,
    })
}

fn update_konsole_profile(path: &Path, dogesh: &str) -> Result<TerminalUpdate, String> {
    let content = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (patched, changed) = patch_konsole_content(&content, dogesh);
    if changed {
        fs::write(path, &patched).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(TerminalUpdate {
        terminal: "konsole",
        path: path.to_path_buf(),
        changed,
    })
}

fn ensure_konsole_default(
    data_home: &Path,
    system_dirs: &[PathBuf],
    profile_name: &str,
    dogesh: &str,
) -> Result<TerminalUpdate, String> {
    let user_dir = data_home.join("konsole");
    let target = user_dir.join(profile_name);

    if let Some(system) = system_dirs
        .iter()
        .map(|dir| dir.join(profile_name))
        .find(|path| path.is_file())
    {
        let content = fs::read_to_string(&system)
            .map_err(|e| format!("{}: {e}", system.display()))?;
        let (patched, changed) = patch_konsole_content(&content, dogesh);
        if !changed {
            return Ok(TerminalUpdate {
                terminal: "konsole",
                path: system,
                changed: false,
            });
        }
        fs::create_dir_all(&user_dir).map_err(|e| format!("{}: {e}", user_dir.display()))?;
        fs::write(&target, patched).map_err(|e| format!("{}: {e}", target.display()))?;
        return Ok(TerminalUpdate {
            terminal: "konsole",
            path: target,
            changed: true,
        });
    }

    // No user or system profile exists: create a minimal one. `Parent=FALLBACK/`
    // inherits Konsole's normal defaults while `Command=` pins the shell.
    let label = Path::new(profile_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("Default");
    let content = format!(
        "[General]\nName={label}\nParent=FALLBACK/\nCommand={dogesh}\n"
    );
    fs::create_dir_all(&user_dir).map_err(|e| format!("{}: {e}", user_dir.display()))?;
    fs::write(&target, content).map_err(|e| format!("{}: {e}", target.display()))?;
    Ok(TerminalUpdate {
        terminal: "konsole",
        path: target,
        changed: true,
    })
}

/// Reads `DefaultProfile` from `konsolerc` (e.g. `Shell.profile`). Returns
/// `None` when there is no setting, in which case Konsole's own default is
/// `Shell.profile`.
fn konsole_default_profile(config_home: &Path) -> Option<String> {
    let content = fs::read_to_string(config_home.join("konsolerc")).ok()?;
    let mut section = String::new();
    let mut value = None;
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        if section != "Desktop Entry" && section != "General" {
            continue;
        }
        if let Some((key, raw_value)) = line.split_once('=')
            && key.trim() == "DefaultProfile"
        {
            let raw_value = raw_value.trim().trim_matches('"');
            if !raw_value.is_empty() {
                value = Some(normalize_profile_name(raw_value));
            }
        }
    }
    value
}

fn normalize_profile_name(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Shell.profile");
    if base.to_ascii_lowercase().ends_with(".profile") {
        base.to_string()
    } else {
        format!("{base}.profile")
    }
}

/// Replaces a Konsole profile's `Command=` line when it launches a shell (or
/// has an empty command). Profiles with no `Command=` at all are normal shell
/// profiles and get one added; custom non-shell commands are left alone.
pub fn patch_konsole_content(content: &str, dogesh: &str) -> (String, bool) {
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::with_capacity(content.len() + dogesh.len() + 32);
    let mut in_general = false;
    let mut seen_general = false;
    let mut general_insert_at: Option<usize> = None;
    let mut command_seen = false;
    let mut changed = false;

    for line in content.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_general = trimmed.eq_ignore_ascii_case("[General]");
            if in_general && !seen_general {
                seen_general = true;
                out.push_str(line);
                general_insert_at = Some(out.len());
                continue;
            }
            out.push_str(line);
            continue;
        }
        if in_general {
            if let Some((key, value)) = line.split_once('=') {
                let key_trimmed = key.trim();
                let is_command_key =
                    key_trimmed == "Command" || key_trimmed.starts_with("Command[");
                if is_command_key {
                    command_seen = true;
                    if value.trim() != dogesh && is_shell_or_empty(value) {
                        let line_ending: String = if line.ends_with("\r\n") {
                            "\r\n".to_string()
                        } else if line.ends_with('\n') {
                            "\n".to_string()
                        } else {
                            String::new()
                        };
                        out.push_str(key);
                        out.push('=');
                        out.push_str(dogesh);
                        out.push_str(&line_ending);
                        changed = true;
                        continue;
                    }
                }
            }
        }
        out.push_str(line);
    }

    if !seen_general {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(newline);
        }
        if !out.is_empty() {
            out.push_str(newline);
        }
        out.push_str("[General]");
        out.push_str(newline);
        out.push_str("Command=");
        out.push_str(dogesh);
        out.push_str(newline);
        changed = true;
    } else if !command_seen {
        let insert_at = general_insert_at.unwrap_or(out.len());
        let insertion = format!("Command={dogesh}{newline}");
        out.insert_str(insert_at, &insertion);
        changed = true;
    }

    (out, changed)
}

fn is_shell_or_empty(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return true;
    }
    let first = value
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c| c == '"' || c == '\'');
    // Konsole supports `Command=$SHELL`; that is still a shell follow option
    // and would pick up a stale session SHELL, so replace it as well.
    if first == "$SHELL" || first == "${SHELL}" {
        return true;
    }
    let name = Path::new(first)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(first);
    matches!(
        name,
        "sh" | "bash"
            | "rbash"
            | "fish"
            | "zsh"
            | "dash"
            | "ksh"
            | "mksh"
            | "tcsh"
            | "csh"
            | "nu"
            | "elvish"
            | "xonsh"
            | "dogesh"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "dogesh_terms_{name}_{}_{}",
            std::process::id(),
            nonce
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn kitty_appends_override_after_existing_shell_and_includes() {
        let root = temp_root("kitty");
        let home = root.join("home");
        let cfg = home.join(".config");
        let data = home.join(".local/share");
        let kitty = cfg.join("kitty/kitty.conf");
        fs::create_dir_all(kitty.parent().unwrap()).unwrap();
        fs::write(
            &kitty,
            "shell fish\ninclude theme.conf\nshell /usr/bin/fish\ninclude text.conf\n",
        )
        .unwrap();

        let results = configure_all_with(
            &home,
            &cfg,
            &data,
            &[],
            false,
            "/usr/bin/dogesh",
        );
        let update = results
            .iter()
            .find_map(|r| r.as_ref().ok())
            .filter(|u| u.terminal == "kitty")
            .unwrap();
        assert!(update.changed);
        let patched = fs::read_to_string(&kitty).unwrap();
        assert!(patched.ends_with("shell /usr/bin/dogesh\n"), "patched: {patched}");
        assert!(patched.starts_with("shell fish\ninclude theme.conf\n"));
        let last = patched
            .lines()
            .rev()
            .find(|line| line.trim_start().starts_with("shell "))
            .unwrap();
        assert_eq!(last.trim(), "shell /usr/bin/dogesh");

        let again = configure_all_with(
            &home,
            &cfg,
            &data,
            &[],
            false,
            "/usr/bin/dogesh",
        );
        let kitty_again = again
            .iter()
            .find_map(|r| r.as_ref().ok())
            .filter(|u| u.terminal == "kitty")
            .unwrap();
        assert!(!kitty_again.changed);
        let repatched = fs::read_to_string(&kitty).unwrap();
        assert_eq!(repatched.matches("shell /usr/bin/dogesh").count(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn kitty_config_is_created_when_missing_and_include_after_shell_is_not_treated_as_done() {
        let root = temp_root("kitty_missing");
        let home = root.join("home");
        let cfg = home.join(".config");
        let data = home.join(".local/share");
        let kitty = cfg.join("kitty/kitty.conf");

        let results = configure_all_with(
            &home,
            &cfg,
            &data,
            &[],
            true,
            "/usr/bin/dogesh",
        );
        let update = results
            .iter()
            .find_map(|r| r.as_ref().ok())
            .filter(|u| u.terminal == "kitty")
            .unwrap();
        assert!(update.changed);
        let created = fs::read_to_string(&kitty).unwrap();
        assert!(created.ends_with("shell /usr/bin/dogesh\n"), "created: {created}");

        // A later include can still override `shell`, so append again.
        fs::write(&kitty, "shell /usr/bin/dogesh\ninclude theme.conf\n").unwrap();
        let again = configure_all_with(
            &home,
            &cfg,
            &data,
            &[],
            true,
            "/usr/bin/dogesh",
        );
        let update = again
            .iter()
            .find_map(|r| r.as_ref().ok())
            .filter(|u| u.terminal == "kitty")
            .unwrap();
        assert!(update.changed);
        let patched = fs::read_to_string(&kitty).unwrap();
        assert_eq!(patched.matches("shell /usr/bin/dogesh").count(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn konsole_profile_shell_command_is_replaced_but_custom_commands_are_kept() {
        let root = temp_root("konsole");
        let home = root.join("home");
        let profiles = home.join(".local/share/konsole");
        fs::create_dir_all(&profiles).unwrap();
        let default = profiles.join("Default.profile");
        let custom = profiles.join("Editor.profile");
        let implicit = profiles.join("LoginShell.profile");
        fs::write(
            &default,
            "[General]\nName=Default\nCommand=/usr/bin/fish --login\n[Appearance]\nCommand=/usr/bin/fish\n",
        )
        .unwrap();
        fs::write(&custom, "[General]\nName=Editor\nCommand=/usr/bin/nvim\n").unwrap();
        fs::write(&implicit, "[General]\nName=LoginShell\n").unwrap();

        let results = configure_all_with(
            &home,
            &home.join(".config"),
            &home.join(".local/share"),
            &[],
            false,
            "/usr/bin/dogesh",
        );
        assert!(results.iter().all(|r| r.is_ok()));

        let patched = fs::read_to_string(&default).unwrap();
        assert_eq!(
            patched,
            "[General]\nName=Default\nCommand=/usr/bin/dogesh\n[Appearance]\nCommand=/usr/bin/fish\n"
        );
        assert_eq!(
            fs::read_to_string(&custom).unwrap(),
            "[General]\nName=Editor\nCommand=/usr/bin/nvim\n"
        );
        // Normal profiles without a Command key should explicitly start DogeSh.
        assert_eq!(
            fs::read_to_string(&implicit).unwrap(),
            "[General]\nCommand=/usr/bin/dogesh\nName=LoginShell\n"
        );

        let again = configure_all_with(
            &home,
            &home.join(".config"),
            &home.join(".local/share"),
            &[],
            false,
            "/usr/bin/dogesh",
        );
        assert!(again.iter().all(|r| !r.as_ref().unwrap().changed));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_konsole_command_is_filled_with_dogesh() {
        let (patched, changed) = patch_konsole_content(
            "[General]\nName=Default\nCommand=\n",
            "/usr/bin/dogesh",
        );
        assert!(changed);
        assert!(patched.contains("Command=/usr/bin/dogesh\n"));
    }

    #[test]
    fn konsole_default_profile_is_read_and_system_profile_is_shadowed() {
        let root = temp_root("konsole_system");
        let home = root.join("home");
        let cfg = home.join(".config");
        let data = home.join(".local/share");
        let sys = root.join("usr/share/konsole");
        fs::create_dir_all(&cfg).unwrap();
        fs::create_dir_all(&sys).unwrap();
        fs::write(
            cfg.join("konsolerc"),
            "[Desktop Entry]\nDefaultProfile=CachyOS.profile\n",
        )
        .unwrap();
        fs::write(
            sys.join("CachyOS.profile"),
            "[General]\nName=CachyOS\nParent=FALLBACK/\nCommand=/usr/bin/fish\n",
        )
        .unwrap();

        // Pretend a user profile directory exists without the active profile.
        fs::create_dir_all(data.join("konsole")).unwrap();

        let results = configure_all_with(
            &home,
            &cfg,
            &data,
            &[sys.clone()],
            false,
            "/usr/bin/dogesh",
        );
        let user_profile = data.join("konsole/CachyOS.profile");
        assert!(user_profile.is_file(), "results: {results:?}");
        let patched = fs::read_to_string(&user_profile).unwrap();
        assert!(patched.contains("Command=/usr/bin/dogesh"), "patched: {patched}");
        assert!(!patched.contains("fish"), "patched: {patched}");
        // System file stays untouched.
        assert!(fs::read_to_string(sys.join("CachyOS.profile")).unwrap().contains("fish"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn konsole_default_profile_is_created_when_none_exists() {
        let root = temp_root("konsole_create");
        let home = root.join("home");
        let cfg = home.join(".config");
        let data = home.join(".local/share");
        fs::create_dir_all(&home).unwrap();

        let results = configure_all_with(
            &home,
            &cfg,
            &data,
            &[],
            false,
            "/usr/bin/dogesh",
        );
        let created = data.join("konsole/Shell.profile");
        assert!(results.iter().any(|r| matches!(r, Ok(u) if u.changed && u.path == created)));
        let content = fs::read_to_string(&created).unwrap();
        assert!(content.contains("[General]"), "content: {content}");
        assert!(content.contains("Command=/usr/bin/dogesh"), "content: {content}");

        let _ = fs::remove_dir_all(&root);
    }
}

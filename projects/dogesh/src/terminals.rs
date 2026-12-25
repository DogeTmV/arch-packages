use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// A terminal emulator config that was checked/updated by `/setshell`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalUpdate {
    pub terminal: &'static str,
    pub path: PathBuf,
    pub changed: bool,
}

/// Updates terminal emulator configs that hardcode a shell, so they launch
/// DogeSh instead of overriding the login shell changed by `chsh`.
///
/// Only user-level configs are touched. Terminals that do not explicitly set
/// a shell already follow `/etc/passwd` and need no changes.
pub fn configure_all(
    home: &Path,
    config_home: &Path,
    data_home: &Path,
    dogesh: &str,
) -> Vec<Result<TerminalUpdate, String>> {
    let mut updates = Vec::new();

    let kitty = config_home.join("kitty").join("kitty.conf");
    if kitty.is_file() {
        updates.push(update_kitty(&kitty, dogesh));
    }

    let mut konsole_dirs = BTreeSet::new();
    konsole_dirs.insert(data_home.join("konsole"));
    konsole_dirs.insert(config_home.join("konsole"));
    konsole_dirs.insert(home.join(".kde").join("share").join("apps").join("konsole"));
    for dir in konsole_dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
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

    updates
}

fn update_kitty(path: &Path, dogesh: &str) -> Result<TerminalUpdate, String> {
    let content = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // Kitty applies options in file order, including includes. Appending the
    // `shell` line at the very end makes it win over every existing `shell`
    // (kitty.conf often has `shell fish` and an included theme file that also
    // sets it).
    let last_shell = content.lines().rev().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            return None;
        }
        let mut parts = trimmed.split_whitespace();
        if parts.next() == Some("shell") {
            parts.next().map(String::from)
        } else {
            None
        }
    });
    if last_shell.as_deref() == Some(dogesh) {
        return Ok(TerminalUpdate {
            terminal: "kitty",
            path: path.to_path_buf(),
            changed: false,
        });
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

/// Replaces a Konsole profile's `Command=` line when it launches a shell (or
/// has an empty command). Profiles with no `Command=` already use the login
/// shell from `/etc/passwd`; custom non-shell commands are left alone.
pub fn patch_konsole_content(content: &str, dogesh: &str) -> (String, bool) {
    let mut out = String::with_capacity(content.len() + dogesh.len());
    let mut in_general = false;
    let mut changed = false;
    for line in content.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_general = trimmed.eq_ignore_ascii_case("[General]");
            out.push_str(line);
            continue;
        }
        if in_general {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "Command"
                    && value.trim() != dogesh
                    && is_shell_or_empty(value)
                {
                    let endings: String = line
                        .chars()
                        .rev()
                        .take_while(|c| *c == '\n' || *c == '\r')
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    out.push_str("Command=");
                    out.push_str(dogesh);
                    out.push_str(&endings);
                    changed = true;
                    continue;
                }
            }
        }
        out.push_str(line);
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

        let results = configure_all(&home, &cfg, &data, "/usr/bin/dogesh");
        assert_eq!(results.len(), 1);
        let update = results[0].as_ref().unwrap();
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

        let again = configure_all(&home, &cfg, &data, "/usr/bin/dogesh");
        assert!(!again[0].as_ref().unwrap().changed);
        let repatched = fs::read_to_string(&kitty).unwrap();
        assert_eq!(repatched.matches("shell /usr/bin/dogesh").count(), 1);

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

        let results = configure_all(
            &home,
            &home.join(".config"),
            &home.join(".local/share"),
            "/usr/bin/dogesh",
        );
        assert_eq!(results.len(), 3);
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
        assert_eq!(
            fs::read_to_string(&implicit).unwrap(),
            "[General]\nName=LoginShell\n"
        );

        let again = configure_all(
            &home,
            &home.join(".config"),
            &home.join(".local/share"),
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
}

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct SystemProfile {
    pub distro_name: String,
    pub distro_id: String,
    pub pkg_manager: Option<String>,
    pub alt_pkg_manager: Option<String>,
    pub commands: BTreeMap<String, Vec<String>>,
    pub alt_commands: BTreeMap<String, Vec<String>>,
}

impl SystemProfile {
    /// Detects the host Linux distribution and available package managers.
    pub fn detect() -> Self {
        let os_release = fs::read_to_string("/etc/os-release").unwrap_or_default();
        let (distro_name, distro_id, id_like) = parse_os_release(&os_release);
        let path_var = env::var("PATH").unwrap_or_default();
        Self::from_probe(&distro_name, &distro_id, &id_like, |bin| {
            find_executable_in_path(bin, &path_var).is_some()
        })
    }

    pub fn from_probe<F>(distro_name: &str, distro_id: &str, id_like: &str, has_bin: F) -> Self
    where
        F: Fn(&str) -> bool,
    {
        let mut profile = Self {
            distro_name: if distro_name.is_empty() {
                "Linux".to_string()
            } else {
                distro_name.to_string()
            },
            distro_id: distro_id.to_lowercase(),
            ..Default::default()
        };

        let is_family = |names: &[&str]| {
            names.iter().any(|n| {
                profile.distro_id == *n
                    || id_like
                        .split_whitespace()
                        .any(|like| like.eq_ignore_ascii_case(n))
            })
        };

        // Pick primary package manager based on distro hint + installed binary probe.
        let primary = if is_family(&["arch", "manjaro", "endeavouros", "garuda", "cachyos"])
            && has_bin("pacman")
        {
            Some("pacman")
        } else if is_family(&["debian", "ubuntu", "linuxmint", "pop", "kali", "raspbian"])
            && has_bin("apt")
        {
            Some("apt")
        } else if is_family(&["fedora", "rhel", "centos", "rocky", "almalinux", "nobara"])
            && has_bin("dnf")
        {
            Some("dnf")
        } else if is_family(&["opensuse", "opensuse-tumbleweed", "opensuse-leap", "suse"])
            && has_bin("zypper")
        {
            Some("zypper")
        } else if is_family(&["alpine"]) && has_bin("apk") {
            Some("apk")
        } else if is_family(&["void"]) && has_bin("xbps-install") {
            Some("xbps")
        } else {
            ["apt", "dnf", "pacman", "zypper", "apk", "xbps-install"]
                .into_iter()
                .find(|bin| has_bin(bin))
                .map(|bin| if bin == "xbps-install" { "xbps" } else { bin })
        };

        if let Some(pm) = primary {
            profile.pkg_manager = Some(pm.to_string());
            populate_primary_commands(&mut profile.commands, pm);

            if pm == "pacman" {
                let alt = ["yay", "paru"].into_iter().find(|bin| has_bin(bin));
                if let Some(helper) = alt {
                    profile.alt_pkg_manager = Some(helper.to_string());
                    populate_aur_commands(&mut profile.alt_commands, helper);
                }
            }
        }

        // System power commands when systemd is present.
        if has_bin("systemctl") {
            profile.commands.insert(
                "restart".to_string(),
                vec!["sudo", "systemctl", "reboot"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
            );
            profile.commands.insert(
                "shutdown".to_string(),
                vec!["sudo", "systemctl", "poweroff"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
            );
        }

        profile
    }

    /// Resolves a friendly command, honoring the `el` alternate modifier.
    /// Returns `Some(expanded_prefix_tokens)` when mapped, or `None` when not a friendly command.
    pub fn resolve(&self, use_alt: bool, cmd: &str) -> Option<&[String]> {
        if use_alt
            && let Some(alt) = self.alt_commands.get(cmd)
        {
            return Some(alt.as_slice());
        }
        self.commands.get(cmd).map(|v| v.as_slice())
    }

    pub fn friendly_command_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.commands.keys().cloned().collect();
        names.sort();
        names
    }

    pub fn alt_command_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.alt_commands.keys().cloned().collect();
        names.sort();
        names
    }

    pub fn summary_banner(&self) -> String {
        let mut lines = Vec::new();
        lines.push(format!("Detected system: {}", self.distro_name));
        match (&self.pkg_manager, &self.alt_pkg_manager) {
            (Some(pm), Some(alt)) => {
                lines.push(format!("Package manager: {pm} (alternate via `el`: {alt})"));
                lines.push("Friendly commands:".to_string());
                for (name, expansion) in &self.commands {
                    if let Some(alt_exp) = self.alt_commands.get(name) {
                        lines.push(format!(
                            "  {name:<16} -> {:<22} (el {name} -> {})",
                            expansion.join(" "),
                            alt_exp.join(" ")
                        ));
                    } else {
                        lines.push(format!("  {name:<16} -> {}", expansion.join(" ")));
                    }
                }
            }
            (Some(pm), None) => {
                lines.push(format!("Package manager: {pm}"));
                lines.push("Friendly commands:".to_string());
                for (name, expansion) in &self.commands {
                    lines.push(format!("  {name:<16} -> {}", expansion.join(" ")));
                }
            }
            (None, _) => {
                lines.push(
                    "Package manager: none detected (add mappings in ~/.dogesh_system)".to_string(),
                );
            }
        }
        lines.push("Tip: type `commands` anytime to see all friendly aliases!".to_string());
        lines.join("\n")
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let mut out = String::new();
        out.push_str(
            "# Doge Shell detected system profile (re-run `dogesh --detect` to regenerate)\n",
        );
        out.push_str(&format!("distro_name={}\n", self.distro_name));
        out.push_str(&format!("distro_id={}\n", self.distro_id));
        if let Some(pm) = &self.pkg_manager {
            out.push_str(&format!("pkg_manager={pm}\n"));
        }
        if let Some(alt) = &self.alt_pkg_manager {
            out.push_str(&format!("alt_pkg_manager={alt}\n"));
        }
        out.push('\n');
        out.push_str("# Primary friendly commands\n");
        for (name, tokens) in &self.commands {
            out.push_str(&format!("cmd.{name}={}\n", tokens.join(" ")));
        }
        if !self.alt_commands.is_empty() {
            out.push('\n');
            out.push_str("# Alternate commands used with the `el` prefix\n");
            for (name, tokens) in &self.alt_commands {
                out.push_str(&format!("alt.{name}={}\n", tokens.join(" ")));
            }
        }
        fs::write(path, out)
    }

    pub fn load_from(path: &Path) -> std::io::Result<Self> {
        let content = fs::read_to_string(path)?;
        let mut profile = Self::default();
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, val)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let val = val.trim();
            match key {
                "distro_name" => profile.distro_name = val.to_string(),
                "distro_id" => profile.distro_id = val.to_string(),
                "pkg_manager" if !val.is_empty() => profile.pkg_manager = Some(val.to_string()),
                "alt_pkg_manager" if !val.is_empty() => {
                    profile.alt_pkg_manager = Some(val.to_string())
                }
                _ if key.starts_with("cmd.") => {
                    let name = &key[4..];
                    let tokens: Vec<String> =
                        val.split_whitespace().map(|s| s.to_string()).collect();
                    if !name.is_empty() && !tokens.is_empty() {
                        profile.commands.insert(name.to_string(), tokens);
                    }
                }
                _ if key.starts_with("alt.") => {
                    let name = &key[4..];
                    let tokens: Vec<String> =
                        val.split_whitespace().map(|s| s.to_string()).collect();
                    if !name.is_empty() && !tokens.is_empty() {
                        profile.alt_commands.insert(name.to_string(), tokens);
                    }
                }
                _ => {}
            }
        }
        Ok(profile)
    }

    pub fn load_or_detect(path: &Path) -> (Self, bool) {
        if path.exists()
            && let Ok(profile) = Self::load_from(path)
        {
            return (profile, false);
        }
        let profile = Self::detect();
        let _ = profile.save_to(path);
        (profile, true)
    }
}

fn populate_primary_commands(map: &mut BTreeMap<String, Vec<String>>, pm: &str) {
    let insert = |m: &mut BTreeMap<String, Vec<String>>, k: &str, v: &[&str]| {
        m.insert(k.to_string(), v.iter().map(|s| (*s).to_string()).collect());
    };
    match pm {
        "apt" => {
            insert(map, "install", &["sudo", "apt", "install"]);
            insert(map, "remove", &["sudo", "apt", "remove"]);
            insert(map, "update", &["sudo", "apt", "update"]);
            insert(map, "upgrade", &["sudo", "apt", "upgrade"]);
            insert(map, "search", &["apt", "search"]);
            insert(map, "info", &["apt", "show"]);
            insert(map, "cleanup", &["sudo", "apt", "autoremove"]);
            insert(map, "installed", &["apt", "list", "--installed"]);
        }
        "dnf" => {
            insert(map, "install", &["sudo", "dnf", "install"]);
            insert(map, "remove", &["sudo", "dnf", "remove"]);
            insert(map, "update", &["sudo", "dnf", "check-update"]);
            insert(map, "upgrade", &["sudo", "dnf", "upgrade"]);
            insert(map, "search", &["dnf", "search"]);
            insert(map, "info", &["dnf", "info"]);
            insert(map, "cleanup", &["sudo", "dnf", "autoremove"]);
            insert(map, "installed", &["dnf", "list", "installed"]);
        }
        "pacman" => {
            insert(map, "install", &["sudo", "pacman", "-S"]);
            insert(map, "remove", &["sudo", "pacman", "-R"]);
            insert(map, "update", &["sudo", "pacman", "-Sy"]);
            insert(map, "upgrade", &["sudo", "pacman", "-Syu"]);
            insert(map, "search", &["pacman", "-Ss"]);
            insert(map, "info", &["pacman", "-Si"]);
            insert(map, "cleanup", &["sudo", "pacman", "-Sc"]);
            insert(map, "installed", &["pacman", "-Q"]);
        }
        "zypper" => {
            insert(map, "install", &["sudo", "zypper", "install"]);
            insert(map, "remove", &["sudo", "zypper", "remove"]);
            insert(map, "update", &["sudo", "zypper", "refresh"]);
            insert(map, "upgrade", &["sudo", "zypper", "update"]);
            insert(map, "search", &["zypper", "search"]);
            insert(map, "info", &["zypper", "info"]);
        }
        "apk" => {
            insert(map, "install", &["sudo", "apk", "add"]);
            insert(map, "remove", &["sudo", "apk", "del"]);
            insert(map, "update", &["sudo", "apk", "update"]);
            insert(map, "upgrade", &["sudo", "apk", "upgrade"]);
            insert(map, "search", &["apk", "search"]);
            insert(map, "info", &["apk", "info"]);
            insert(map, "installed", &["apk", "info"]);
        }
        "xbps" => {
            insert(map, "install", &["sudo", "xbps-install", "-S"]);
            insert(map, "remove", &["sudo", "xbps-remove"]);
            insert(map, "update", &["sudo", "xbps-install", "-S"]);
            insert(map, "upgrade", &["sudo", "xbps-install", "-Su"]);
            insert(map, "search", &["xbps-query", "-Rs"]);
            insert(map, "info", &["xbps-query", "-R"]);
        }
        _ => {}
    }
}

fn populate_aur_commands(map: &mut BTreeMap<String, Vec<String>>, helper: &str) {
    let insert = |m: &mut BTreeMap<String, Vec<String>>, k: &str, v: &[&str]| {
        m.insert(k.to_string(), v.iter().map(|s| (*s).to_string()).collect());
    };
    insert(map, "install", &[helper, "-S"]);
    insert(map, "remove", &[helper, "-R"]);
    insert(map, "update", &[helper, "-Sy"]);
    insert(map, "upgrade", &[helper, "-Syu"]);
    insert(map, "search", &[helper, "-Ss"]);
    insert(map, "info", &[helper, "-Si"]);
    insert(map, "cleanup", &[helper, "-Yc"]);
}

pub fn parse_os_release(content: &str) -> (String, String, String) {
    let mut name = String::new();
    let mut id = String::new();
    let mut id_like = String::new();

    for line in content.lines() {
        let line = line.trim();
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim_matches('"').trim_matches('\'');
        match k {
            "PRETTY_NAME" => name = v.to_string(),
            "NAME" if name.is_empty() => name = v.to_string(),
            "ID" => id = v.to_string(),
            "ID_LIKE" => id_like = v.to_string(),
            _ => {}
        }
    }
    (name, id, id_like)
}

pub fn find_executable_in_path(name: &str, path_var: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return if is_executable(&p) { Some(p) } else { None };
    }
    for dir in path_var.split(':') {
        if dir.is_empty() {
            continue;
        }
        let candidate = Path::new(dir).join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_debian_apt_and_ignores_el() {
        let profile = SystemProfile::from_probe("Ubuntu 24.04", "ubuntu", "debian", |b| {
            b == "apt" || b == "systemctl"
        });
        assert_eq!(profile.pkg_manager.as_deref(), Some("apt"));
        assert_eq!(profile.alt_pkg_manager, None);
        assert_eq!(
            profile.resolve(false, "install").unwrap(),
            &["sudo", "apt", "install"]
        );
        // `el` falls back to primary command when no alternate exists
        assert_eq!(
            profile.resolve(true, "install").unwrap(),
            &["sudo", "apt", "install"]
        );
        assert_eq!(
            profile.resolve(false, "remove").unwrap(),
            &["sudo", "apt", "remove"]
        );
        // `delete` is reserved for files, not package removal
        assert!(profile.resolve(false, "delete").is_none());
        assert_eq!(
            profile.resolve(false, "restart").unwrap(),
            &["sudo", "systemctl", "reboot"]
        );
        assert_eq!(
            profile.resolve(false, "shutdown").unwrap(),
            &["sudo", "systemctl", "poweroff"]
        );
    }

    #[test]
    fn detects_arch_pacman_with_yay_alternate() {
        let profile = SystemProfile::from_probe("Arch Linux", "arch", "", |b| {
            b == "pacman" || b == "yay" || b == "systemctl"
        });
        assert_eq!(profile.pkg_manager.as_deref(), Some("pacman"));
        assert_eq!(profile.alt_pkg_manager.as_deref(), Some("yay"));
        assert_eq!(
            profile.resolve(false, "install").unwrap(),
            &["sudo", "pacman", "-S"]
        );
        assert_eq!(profile.resolve(true, "install").unwrap(), &["yay", "-S"]);
        assert_eq!(
            profile.resolve(false, "remove").unwrap(),
            &["sudo", "pacman", "-R"]
        );
        assert_eq!(profile.resolve(true, "remove").unwrap(), &["yay", "-R"]);
        assert!(profile.resolve(false, "delete").is_none());
    }

    #[test]
    fn round_trips_profile_file() {
        let profile = SystemProfile::from_probe("Arch Linux", "arch", "", |b| {
            b == "pacman" || b == "yay"
        });
        let tmp = std::env::temp_dir().join(format!("dogesh_sys_test_{}", std::process::id()));
        profile.save_to(&tmp).unwrap();
        let loaded = SystemProfile::load_from(&tmp).unwrap();
        let _ = fs::remove_file(&tmp);

        assert_eq!(loaded.distro_name, "Arch Linux");
        assert_eq!(loaded.pkg_manager.as_deref(), Some("pacman"));
        assert_eq!(loaded.alt_pkg_manager.as_deref(), Some("yay"));
        assert_eq!(loaded.resolve(true, "remove").unwrap(), &["yay", "-R"]);
    }
}

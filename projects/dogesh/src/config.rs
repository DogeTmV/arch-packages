use crate::prompt::{DEFAULT_PROMPT, DEFAULT_PS2};
use crate::shell::ShellState;
use std::fs;
use std::path::{Path, PathBuf};

pub const CONFIG_FILENAME: &str = ".dogesh_config";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DogeConfig {
    pub fastfetch_on_start: bool,
    pub show_version_on_start: bool,
    pub check_updates_on_start: bool,
    pub sudo_on_start: bool,
    pub sudo_keepalive: bool,
    pub auto_sudo: bool,
    pub prompt: String,
    pub ps2: String,
}

impl Default for DogeConfig {
    fn default() -> Self {
        Self {
            fastfetch_on_start: true,
            show_version_on_start: true,
            check_updates_on_start: true,
            sudo_on_start: true,
            sudo_keepalive: true,
            auto_sudo: true,
            prompt: DEFAULT_PROMPT.to_string(),
            ps2: DEFAULT_PS2.to_string(),
        }
    }
}

pub const SETTING_KEYS: &[(&str, &str)] = &[
    ("fastfetch_on_start", "run fastfetch when Doge Shell starts"),
    ("show_version_on_start", "print the DogeSh version on launch"),
    ("check_updates_on_start", "refresh repos and check for updates on launch"),
    ("sudo_on_start", "ask for sudo once when the shell starts"),
    ("sudo_keepalive", "keep the sudo session alive in the background"),
    ("auto_sudo", "automatically retry permission-denied commands with sudo"),
    ("prompt", "prompt template (\\u, \\h, \\w, \\W, \\s, \\?, \\e, \\n)"),
    ("ps2", "continuation prompt for multi-line input"),
];

impl DogeConfig {
    pub fn path_in(home: &Path) -> PathBuf {
        home.join(CONFIG_FILENAME)
    }

    pub fn load(path: &Path) -> Self {
        let mut cfg = Self::default();
        let Ok(content) = fs::read_to_string(path) else {
            return cfg;
        };
        for raw in content.lines() {
            let line = raw.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let _ = cfg.apply_str(key, value);
        }
        cfg
    }

    pub fn ensure_file(&self, path: &Path) -> std::io::Result<()> {
        if path.exists() {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        self.save(path)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = String::new();
        out.push_str("# Doge Shell settings (~/.dogesh_config)\n");
        out.push_str("# Edit this file or use `/config set <key> <value>`.\n");
        out.push_str("# Run `/config` to see all settings and their current values.\n\n");
        for (key, desc) in SETTING_KEYS {
            out.push_str(&format!("# {desc}\n"));
            out.push_str(&format!("{key}={}\n\n", self.value(key)));
        }
        fs::write(path, out)
    }

    pub fn value(&self, key: &str) -> String {
        match key {
            "fastfetch_on_start" => self.fastfetch_on_start.to_string(),
            "show_version_on_start" => self.show_version_on_start.to_string(),
            "check_updates_on_start" => self.check_updates_on_start.to_string(),
            "sudo_on_start" => self.sudo_on_start.to_string(),
            "sudo_keepalive" => self.sudo_keepalive.to_string(),
            "auto_sudo" => self.auto_sudo.to_string(),
            "prompt" => self.prompt.clone(),
            "ps2" => self.ps2.clone(),
            _ => String::new(),
        }
    }

    /// Applies a raw string value. Returns `Err` for unknown keys or bad booleans.
    pub fn apply_str(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "fastfetch_on_start" => self.fastfetch_on_start = parse_bool(value, key)?,
            "show_version_on_start" => self.show_version_on_start = parse_bool(value, key)?,
            "check_updates_on_start" => self.check_updates_on_start = parse_bool(value, key)?,
            "sudo_on_start" => self.sudo_on_start = parse_bool(value, key)?,
            "sudo_keepalive" => self.sudo_keepalive = parse_bool(value, key)?,
            "auto_sudo" => self.auto_sudo = parse_bool(value, key)?,
            "prompt" => self.prompt = value.to_string(),
            "ps2" => self.ps2 = value.to_string(),
            _ => return Err(format!("unknown setting `{key}` (try `/config` to list settings)")),
        }
        Ok(())
    }

    pub fn reset_key(&mut self, key: &str) -> Result<(), String> {
        let defaults = Self::default();
        if !SETTING_KEYS.iter().any(|(k, _)| *k == key) {
            return Err(format!("unknown setting `{key}` (try `/config` to list settings)"));
        }
        self.apply_str(key, &defaults.value(key))
    }

    pub fn apply_to_env(&self, state: &mut ShellState) {
        state
            .env
            .insert("DOGE_PROMPT".to_string(), self.prompt.clone());
        state.env.insert("DOGE_PS2".to_string(), self.ps2.clone());
        state.env.insert(
            "DOGE_SUDO_ON_START".to_string(),
            bool_flag(self.sudo_on_start),
        );
        state.env.insert(
            "DOGE_SUDO_KEEPALIVE".to_string(),
            bool_flag(self.sudo_keepalive),
        );
        state
            .env
            .insert("DOGE_AUTO_SUDO".to_string(), bool_flag(self.auto_sudo));
    }
}

fn bool_flag(value: bool) -> String {
    if value { "1" } else { "0" }.to_string()
}

fn parse_bool(value: &str, key: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(format!(
            "`{key}` expects true/false (or 1/0), got `{value}`"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_defaults_and_round_trips_settings() {
        let mut cfg = DogeConfig::default();
        assert!(cfg.fastfetch_on_start);
        assert!(cfg.show_version_on_start);

        cfg.apply_str("fastfetch_on_start", "false").unwrap();
        cfg.apply_str("prompt", r"\u@\h \w \s ").unwrap();

        let tmp = std::env::temp_dir().join(format!(
            "dogesh_cfg_test_{}",
            std::process::id()
        ));
        cfg.save(&tmp).unwrap();
        let loaded = DogeConfig::load(&tmp);
        let _ = fs::remove_file(&tmp);

        assert_eq!(loaded.fastfetch_on_start, false);
        assert_eq!(loaded.prompt, r"\u@\h \w \s ");
        assert_eq!(loaded.show_version_on_start, true);
    }

    #[test]
    fn rejects_unknown_keys_and_bad_booleans() {
        let mut cfg = DogeConfig::default();
        assert!(cfg.apply_str("nope", "true").is_err());
        assert!(cfg.apply_str("fastfetch_on_start", "maybe").is_err());
        assert!(cfg.reset_key("prompt").is_ok());
    }
}

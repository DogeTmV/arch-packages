use crate::shell::ShellState;
use crate::sys_detect::find_executable_in_path;
use crate::version::display_version;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const DEFAULT_FASTFETCH_TEMPLATE: &str = r#"{
  "$schema": "https://github.com/fastfetch-cli/fastfetch/raw/master/doc/json_schema.json",
  "logo": {
    "padding": {
      "top": 1,
      "right": 3,
      "left": 1
    }
  },
  "display": {
    "separator": ": "
  },
  "modules": [
    "title",
    "separator",
    "os",
    "host",
    "kernel",
    "uptime",
    "packages",
    "shell",
    "display",
    "de",
    "wm",
    "terminal",
    "cpu",
    "gpu",
    "memory",
    "disk",
    "locale",
    "break",
    "colors"
  ]
}
"#;

/// Runs fastfetch (if installed) for the interactive startup screen. The
/// user's existing fastfetch config is used as a base, with only the Shell
/// module patched to show `DogeSh <version>`.
pub fn run_on_start(state: &ShellState) {
    let path_var = state.get_var("PATH").unwrap_or("");
    let Some(exe) = find_executable_in_path("fastfetch", path_var) else {
        return;
    };
    let version = display_version();
    let base = read_base_config(state).unwrap_or_else(|| DEFAULT_FASTFETCH_TEMPLATE.to_string());
    let patched = patch_fastfetch_config(&base, &version)
        .or_else(|| patch_fastfetch_config(DEFAULT_FASTFETCH_TEMPLATE, &version));

    let config_path = patched.and_then(|content| write_cache_config(state, &content));

    let mut cmd = Command::new(exe);
    if let Some(path) = &config_path {
        cmd.arg("--config").arg(path);
    }
    cmd.current_dir(&state.cwd)
        .env_clear()
        .envs(state.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let _ = cmd.status();
}

/// Patches (or creates) the user's fastfetch config so the Shell line displays
/// `DogeSh <version>` even when fastfetch is run directly. Used by `/setshell`.
pub fn install_persistent_config(state: &ShellState) -> Result<PathBuf, String> {
    let version = display_version();
    let user_path = user_config_path(state);
    let base = fs::read_to_string(&user_path)
        .ok()
        .or_else(|| system_config_path().and_then(|p| fs::read_to_string(p).ok()))
        .unwrap_or_else(|| DEFAULT_FASTFETCH_TEMPLATE.to_string());
    let patched = patch_fastfetch_config(&base, &version).ok_or_else(|| {
        "couldn't find a `modules` array to update in the fastfetch config".to_string()
    })?;
    if let Some(parent) = user_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(&user_path, patched).map_err(|e| format!("{}: {e}", user_path.display()))?;
    Ok(user_path)
}

fn read_base_config(state: &ShellState) -> Option<String> {
    let user_path = user_config_path(state);
    if let Ok(content) = fs::read_to_string(user_path) {
        return Some(content);
    }
    system_config_path().and_then(|p| fs::read_to_string(p).ok())
}

fn user_config_path(state: &ShellState) -> PathBuf {
    let base = state
        .get_var("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| state.get_var("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("fastfetch").join("config.jsonc")
}

fn system_config_path() -> Option<PathBuf> {
    [
        "/etc/xdg/fastfetch/config.jsonc",
        "/etc/xdg/fastfetch/config.json5",
        "/etc/fastfetch/config.jsonc",
        "/etc/fastfetch/config.json5",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.exists())
}

fn cache_config_path(state: &ShellState) -> Option<PathBuf> {
    let base = state
        .get_var("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| state.get_var("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("dogesh").join("fastfetch.jsonc"))
}

fn write_cache_config(state: &ShellState, content: &str) -> Option<PathBuf> {
    let path = cache_config_path(state)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok()?;
    }
    fs::write(&path, content).ok()?;
    Some(path)
}

/// Returns `content` with the `Shell` test module replaced by a module that
/// prints the supplied DogeSh label+version. Comments and every other module
/// option are preserved.
pub fn patch_fastfetch_config(content: &str, display: &str) -> Option<String> {
    let open = find_modules_array(content)?;
    let close = find_matching(content, open, b'[', b']')?;
    let region = &content[open + 1..close];
    let replacement = format!(
        "{{\"type\": \"shell\", \"format\": \"{}\"}}",
        escape_json(display)
    );

    if let Some((start, end)) = find_shell_element(region) {
        let abs_start = open + 1 + start;
        let abs_end = open + 1 + end;
        let mut out = String::with_capacity(content.len() + replacement.len());
        out.push_str(&content[..abs_start]);
        out.push_str(&replacement);
        out.push_str(&content[abs_end..]);
        return Some(out);
    }

    // No Shell module present: add one to the modules array.
    let mut prefix_end = close;
    while prefix_end > open + 1 && content.as_bytes()[prefix_end - 1].is_ascii_whitespace() {
        prefix_end -= 1;
    }
    let before = &content[..prefix_end];
    let after = &content[prefix_end..];
    let has_items = !region.trim().is_empty();
    let needs_comma = has_items && !before.ends_with(',');
    let insertion = if needs_comma {
        format!(",\n        {replacement}\n    ")
    } else if has_items {
        format!("\n        {replacement}\n    ")
    } else {
        format!("\n        {replacement}\n    ")
    };
    Some(format!("{before}{insertion}{after}"))
}

fn escape_json(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn find_modules_array(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        i = skip_ws_comments(s, i);
        if i >= len {
            break;
        }
        if bytes[i] == b'"' {
            let (end, value) = parse_string(s, i)?;
            if value == "modules" {
                let mut j = skip_ws_comments(s, end);
                if bytes.get(j) == Some(&b':') {
                    j = skip_ws_comments(s, j + 1);
                    if bytes.get(j) == Some(&b'[') {
                        return Some(j);
                    }
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    None
}

fn find_shell_element(region: &str) -> Option<(usize, usize)> {
    let bytes = region.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        i = skip_ws_comments(region, i);
        if i >= len {
            break;
        }
        let start = i;
        let end;
        if bytes[i] == b'{' {
            let close = find_matching(region, i, b'{', b'}')?;
            end = close + 1;
            if is_shell_object(&region[start..end]) {
                return Some((start, end));
            }
        } else if bytes[i] == b'"' {
            let (str_end, value) = parse_string(region, i)?;
            end = str_end;
            if value == "shell" {
                return Some((start, end));
            }
        } else if bytes[i] == b'[' {
            let close = find_matching(region, i, b'[', b']')?;
            end = close + 1;
        } else {
            i += 1;
            continue;
        }
        i = skip_ws_comments(region, end);
        if bytes.get(i) == Some(&b',') {
            i += 1;
        }
    }
    None
}

fn is_shell_object(obj: &str) -> bool {
    let bytes = obj.as_bytes();
    let len = bytes.len();
    let mut i = 1;
    while i < len {
        i = skip_ws_comments(obj, i);
        if i >= len {
            break;
        }
        if bytes[i] == b'"' {
            let Some((end, value)) = parse_string(obj, i) else {
                break;
            };
            if value == "type" {
                let mut j = skip_ws_comments(obj, end);
                if bytes.get(j) == Some(&b':') {
                    j = skip_ws_comments(obj, j + 1);
                    if let Some((_, v)) = parse_string(obj, j)
                        && v == "shell"
                    {
                        return true;
                    }
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    false
}

fn parse_string(s: &str, start: usize) -> Option<(usize, String)> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    let mut value = String::new();
    let mut segment_start = i;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                value.push_str(&s[segment_start..i]);
                if let Some(next) = s[i + 1..].chars().next() {
                    value.push(next);
                    i += 1 + next.len_utf8();
                } else {
                    return None;
                }
                segment_start = i;
            }
            b'"' => {
                value.push_str(&s[segment_start..i]);
                return Some((i + 1, value));
            }
            _ => i += 1,
        }
    }
    None
}

fn skip_ws_comments(s: &str, mut i: usize) -> usize {
    let bytes = s.as_bytes();
    let len = bytes.len();
    loop {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        break;
    }
    i
}

fn find_matching(s: &str, open_idx: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < bytes.len() {
        i = skip_ws_comments(s, i);
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'"' {
            let (end, _) = parse_string(s, i)?;
            i = end;
            continue;
        }
        if bytes[i] == open {
            depth += 1;
        } else if bytes[i] == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_plain_shell_module_and_preserves_comments() {
        let input = r#"{
  // "shell" in a comment must stay untouched
  "modules": [
    "os",
    "shell", // the shell entry
    "memory"
  ]
}"#;
        let out = patch_fastfetch_config(input, "DogeSh 0.1.0-8").unwrap();
        assert!(out.contains(r#"// "shell" in a comment must stay untouched"#));
        assert!(out.contains(r#"// the shell entry"#));
        assert!(out.contains(r#"{"type": "shell", "format": "DogeSh 0.1.0-8"}"#));
        assert!(!out.contains("\n    \"shell\""));
    }

    #[test]
    fn updates_an_existing_dogesh_shell_object() {
        let input = r#"{
  "modules": [
    {"type": "shell", "format": "DogeSh 0.1.0-7"},
    "memory"
  ]
}"#;
        let out = patch_fastfetch_config(input, "DogeSh 0.1.0-8").unwrap();
        assert!(out.contains("DogeSh 0.1.0-8"));
        assert!(!out.contains("DogeSh 0.1.0-7"));
        assert!(out.contains("\"memory\""));
    }

    #[test]
    fn inserts_shell_module_when_missing() {
        let input = r#"{
  "modules": [
    "os",
    "memory"
  ]
}"#;
        let out = patch_fastfetch_config(input, "DogeSh 0.1.0-8").unwrap();
        assert!(out.contains(r#""memory","#));
        assert!(out.contains(r#"{"type": "shell", "format": "DogeSh 0.1.0-8"}"#));
    }

    #[test]
    fn works_with_default_template() {
        let out = patch_fastfetch_config(DEFAULT_FASTFETCH_TEMPLATE, "DogeSh 0.1.0-8").unwrap();
        assert!(out.contains("DogeSh 0.1.0-8"));
    }
}

use crate::shell::ShellState;
use std::ffi::CStr;

pub const DEFAULT_PROMPT: &str = r"\e[1;36m\u@\h\e[0m \e[1;34m\w\e[0m \s ";
pub const DEFAULT_PS2: &str = "\x1b[90m…\x1b[0m ";

pub fn render_prompt(template: &str, state: &ShellState) -> String {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('u') => out.push_str(&current_username(state)),
            Some('h') => out.push_str(&short_hostname()),
            Some('w') => out.push_str(&display_cwd(state, false)),
            Some('W') => out.push_str(&display_cwd(state, true)),
            Some('$') => out.push(if is_root() { '#' } else { '$' }),
            Some('s') => {
                // Status-aware prompt arrow: green on success, red on error.
                let sym = if is_root() { '#' } else { '❯' };
                if state.last_status == 0 {
                    out.push_str(&format!("\x1b[1;32m{sym}\x1b[0m"));
                } else {
                    out.push_str(&format!("\x1b[1;31m{sym}\x1b[0m"));
                }
            }
            Some('?') => out.push_str(&state.last_status.to_string()),
            Some('\\') => out.push('\\'),
            Some('[') | Some(']') => {
                // Non-printing delimiter markers from bash-style prompts;
                // rustyline calculates ANSI widths directly.
            }
            Some('e') => out.push('\x1b'),
            Some('n') => out.push('\n'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn current_username(state: &ShellState) -> String {
    state
        .get_var("USER")
        .or_else(|| state.get_var("LOGNAME"))
        .map(|s| s.to_string())
        .unwrap_or_else(|| "user".to_string())
}

fn short_hostname() -> String {
    let mut buf = [0u8; 256];
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc == 0
        && let Ok(cstr) = CStr::from_bytes_until_nul(&buf)
        && let Ok(host) = cstr.to_str()
    {
        return host.split('.').next().unwrap_or(host).to_string();
    }
    "localhost".to_string()
}

fn display_cwd(state: &ShellState, base_only: bool) -> String {
    let cwd = state.cwd.to_string_lossy();
    let home = state.get_var("HOME");
    let collapsed = if let Some(h) = home
        && !h.is_empty()
    {
        if cwd == h {
            "~".to_string()
        } else if let Some(rest) = cwd.strip_prefix(h)
            && rest.starts_with('/')
        {
            format!("~{rest}")
        } else {
            cwd.to_string()
        }
    } else {
        cwd.to_string()
    };

    if !base_only || collapsed == "~" || collapsed == "/" {
        collapsed
    } else {
        collapsed
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&collapsed)
            .to_string()
    }
}

fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn renders_prompt_escapes() {
        let mut state = ShellState::new_bare();
        state.env.insert("USER".into(), "doge".into());
        state.env.insert("HOME".into(), "/home/doge".into());
        state.cwd = PathBuf::from("/home/doge/projects");
        state.last_status = 42;

        let rendered = render_prompt(r"\u:\w (\W) [\?] \$ ", &state);
        assert_eq!(rendered, "doge:~/projects (projects) [42] $ ");
    }

    #[test]
    fn renders_status_arrow_color() {
        let mut state = ShellState::new_bare();
        state.last_status = 0;
        assert!(render_prompt(r"\s", &state).contains("\x1b[1;32m"));
        state.last_status = 1;
        assert!(render_prompt(r"\s", &state).contains("\x1b[1;31m"));
    }
}

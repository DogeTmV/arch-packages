use crate::builtins::{BUILTIN_NAMES, KEYWORDS, is_builtin};
use crate::error::ShellError;
use crate::parser::parse;
use crate::sys_detect::find_executable_in_path;
use rustyline::completion::{Completer, Pair};
use rustyline::highlight::{CmdKind, Highlighter};
use rustyline::hint::{Hint, Hinter};
use rustyline::validate::{ValidationContext, ValidationResult, Validator};
use rustyline::{Context, Helper};
use std::borrow::Cow::{self, Borrowed, Owned};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Default)]
pub struct SuggestSnapshot {
    pub aliases: Vec<String>,
    pub friendly_cmds: Vec<String>,
    pub alt_cmds: Vec<String>,
    pub history: Vec<String>,
    pub path_var: String,
    pub cwd: String,
    pub home: String,
}

#[derive(Debug, Clone)]
pub struct InlineHint {
    text: String,
}

impl Hint for InlineHint {
    fn display(&self) -> &str {
        &self.text
    }

    fn completion(&self) -> Option<&str> {
        Some(&self.text)
    }
}

pub struct DogeHelper {
    pub snapshot: Arc<RwLock<SuggestSnapshot>>,
}

impl DogeHelper {
    pub fn new(snapshot: Arc<RwLock<SuggestSnapshot>>) -> Self {
        Self { snapshot }
    }

    fn collect_commands(&self, snap: &SuggestSnapshot) -> Vec<String> {
        let mut set = BTreeSet::new();
        for &b in BUILTIN_NAMES {
            set.insert(b.to_string());
        }
        for &k in KEYWORDS {
            set.insert(k.to_string());
        }
        for a in &snap.aliases {
            set.insert(a.clone());
        }
        for f in &snap.friendly_cmds {
            set.insert(f.clone());
        }
        for dir in snap.path_var.split(':') {
            if dir.is_empty() {
                continue;
            }
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if meta.is_file()
                    && (meta.permissions().mode() & 0o111 != 0)
                    && let Some(name) = entry.file_name().to_str()
                {
                    set.insert(name.to_string());
                }
            }
        }
        set.into_iter().collect()
    }

    fn is_known_command(word: &str, snap: &SuggestSnapshot) -> bool {
        is_builtin(word)
            || KEYWORDS.contains(&word)
            || snap.aliases.iter().any(|a| a == word)
            || snap.friendly_cmds.iter().any(|f| f == word)
            || find_executable_in_path(word, &snap.path_var).is_some()
    }
}

impl Helper for DogeHelper {}

impl Hinter for DogeHelper {
    type Hint = InlineHint;

    fn hint(&self, line: &str, pos: usize, _ctx: &Context<'_>) -> Option<Self::Hint> {
        if line.is_empty() || pos < line.len() {
            return None;
        }
        let snap = self.snapshot.read().ok()?;

        // 1. Most recent history entry starting with what the user typed (fish-style).
        for entry in snap.history.iter().rev() {
            if entry.starts_with(line) && entry.len() > line.len() {
                return Some(InlineHint {
                    text: entry[line.len()..].to_string(),
                });
            }
        }

        // 2. If typing a command word (start of line, after `| `, or after `el `).
        let segment = line.rsplit('|').next().unwrap_or(line).trim_start();
        let is_first_word = !segment.contains(' ')
            || (segment.starts_with("el ") && !segment[3..].contains(' '));
        if is_first_word {
            let prefix = segment.strip_prefix("el ").unwrap_or(segment);
            if !prefix.is_empty() {
                let mut candidates = Vec::new();
                if segment.starts_with("el ") {
                    candidates.extend(snap.alt_cmds.iter().cloned());
                } else {
                    candidates.extend(snap.friendly_cmds.iter().cloned());
                    candidates.extend(snap.aliases.iter().cloned());
                    candidates.extend(BUILTIN_NAMES.iter().map(|s| (*s).to_string()));
                }
                candidates.sort();
                candidates.dedup();
                for cand in candidates {
                    if cand.starts_with(prefix) && cand.len() > prefix.len() {
                        return Some(InlineHint {
                            text: cand[prefix.len()..].to_string(),
                        });
                    }
                }
            }
        }

        None
    }
}

impl Highlighter for DogeHelper {
    fn highlight_hint<'h>(&self, hint: &'h str) -> Cow<'h, str> {
        Owned(format!("\x1b[90m{hint}\x1b[0m"))
    }

    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        if line.is_empty() {
            return Borrowed(line);
        }
        let Ok(snap) = self.snapshot.read() else {
            return Borrowed(line);
        };

        let mut out = String::with_capacity(line.len() + 32);
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        let mut expect_cmd = true;

        while i < chars.len() {
            let ch = chars[i];
            if ch.is_whitespace() {
                out.push(ch);
                i += 1;
                continue;
            }
            if ch == '|' || ch == ';' {
                out.push_str("\x1b[1;35m");
                out.push(ch);
                out.push_str("\x1b[0m");
                expect_cmd = true;
                i += 1;
                continue;
            }
            if ch == '#' && (i == 0 || chars[i - 1].is_whitespace()) {
                out.push_str("\x1b[90m");
                while i < chars.len() {
                    out.push(chars[i]);
                    i += 1;
                }
                out.push_str("\x1b[0m");
                break;
            }
            if ch == '\'' || ch == '"' {
                let quote = ch;
                out.push_str("\x1b[33m");
                out.push(quote);
                i += 1;
                while i < chars.len() {
                    let c = chars[i];
                    out.push(c);
                    i += 1;
                    if c == '\\' && quote == '"' && i < chars.len() {
                        out.push(chars[i]);
                        i += 1;
                    } else if c == quote {
                        break;
                    }
                }
                out.push_str("\x1b[0m");
                expect_cmd = false;
                continue;
            }

            let start = i;
            while i < chars.len()
                && !chars[i].is_whitespace()
                && chars[i] != '|'
                && chars[i] != ';'
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();

            if expect_cmd {
                if Self::is_known_command(&word, &snap) {
                    if word == "el" {
                        out.push_str("\x1b[1;35mel\x1b[0m");
                        // Next word is still a command position after `el`
                        expect_cmd = true;
                        continue;
                    }
                    out.push_str("\x1b[36m");
                    out.push_str(&word);
                    out.push_str("\x1b[0m");
                } else {
                    out.push_str("\x1b[31m");
                    out.push_str(&word);
                    out.push_str("\x1b[0m");
                }
                expect_cmd = false;
            } else if word.starts_with('-') {
                out.push_str("\x1b[94m");
                out.push_str(&word);
                out.push_str("\x1b[0m");
            } else {
                out.push_str(&word);
            }
        }

        Owned(out)
    }

    fn highlight_char(&self, _line: &str, _pos: usize, _kind: CmdKind) -> bool {
        true
    }
}

impl Completer for DogeHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        let before = &line[..pos];
        let start = before
            .rfind(|c: char| c.is_whitespace() || c == ';' || c == '|')
            .map(|i| i + 1)
            .unwrap_or(0);
        let word = &before[start..];

        let snap = self
            .snapshot
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();

        let prefix_trim = before[..start].trim_end();
        let is_cmd_pos = prefix_trim.is_empty()
            || prefix_trim.ends_with(';')
            || prefix_trim.ends_with('|')
            || prefix_trim == "el"
            || prefix_trim.ends_with(" then")
            || prefix_trim.ends_with(" do")
            || prefix_trim.ends_with(" else");

        if is_cmd_pos && !word.contains('/') {
            let cmds = self.collect_commands(&snap);
            let pairs = cmds
                .into_iter()
                .filter(|c| c.starts_with(word))
                .map(|c| Pair {
                    display: c.clone(),
                    replacement: c,
                })
                .collect();
            return Ok((start, pairs));
        }

        let pairs = complete_paths(word, &snap.cwd, &snap.home);
        Ok((start, pairs))
    }
}

impl Validator for DogeHelper {
    fn validate(&self, ctx: &mut ValidationContext<'_>) -> rustyline::Result<ValidationResult> {
        let input = ctx.input();
        if input.trim().is_empty() {
            return Ok(ValidationResult::Valid(None));
        }
        match parse(input) {
            Err(ShellError::Incomplete(_)) => Ok(ValidationResult::Incomplete),
            _ => Ok(ValidationResult::Valid(None)),
        }
    }
}

fn complete_paths(word: &str, cwd: &str, home: &str) -> Vec<Pair> {
    let (expanded_prefix, display_prefix) = if let Some(rest) = word.strip_prefix("~/") {
        (format!("{home}/{rest}"), "~/".to_string())
    } else if word == "~" && !home.is_empty() {
        (format!("{home}/"), "~/".to_string())
    } else {
        (word.to_string(), String::new())
    };

    let (dir_to_read, name_prefix, raw_dir_prefix) = match expanded_prefix.rfind('/') {
        Some(idx) => {
            let dir_part = &expanded_prefix[..=idx];
            let file_part = &expanded_prefix[idx + 1..];
            let display_dir = if !display_prefix.is_empty() {
                if let Some(rest) = word.rfind('/') {
                    word[..=rest].to_string()
                } else {
                    display_prefix.clone()
                }
            } else {
                dir_part.to_string()
            };
            (dir_part.to_string(), file_part.to_string(), display_dir)
        }
        None => (cwd.to_string(), expanded_prefix, String::new()),
    };

    let Ok(entries) = fs::read_dir(Path::new(&dir_to_read)) else {
        return Vec::new();
    };

    let show_hidden = name_prefix.starts_with('.');
    let mut results = Vec::new();
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(name) = fname.to_str() else {
            continue;
        };
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if !name.starts_with(&name_prefix) {
            continue;
        }
        let is_dir = entry.metadata().map(|m| m.is_dir()).unwrap_or(false);
        let suffix = if is_dir { "/" } else { "" };
        let replacement = format!("{raw_dir_prefix}{name}{suffix}");
        let display = format!("{name}{suffix}");
        results.push(Pair {
            display,
            replacement,
        });
    }
    results.sort_by(|a, b| a.display.cmp(&b.display));
    results
}

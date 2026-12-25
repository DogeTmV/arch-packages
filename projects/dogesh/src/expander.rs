use crate::ast::{Word, WordPart};
use crate::error::ShellError;
use crate::executor::eval_command_subst;
use crate::shell::ShellState;

/// Expands a single `Word` into a string (used for assignments, single-value contexts).
pub fn expand_word_to_string(word: &Word, state: &ShellState) -> Result<String, ShellError> {
    let mut out = String::new();
    for (idx, part) in word.parts.iter().enumerate() {
        match part {
            WordPart::Literal(s) => {
                if idx == 0 {
                    out.push_str(&expand_tilde(s, state));
                } else {
                    out.push_str(s);
                }
            }
            WordPart::SingleQuoted(s) => out.push_str(s),
            WordPart::DoubleQuoted(inner) => {
                for sub in inner {
                    out.push_str(&expand_part(sub, state)?);
                }
            }
            other => out.push_str(&expand_part(other, state)?),
        }
    }
    Ok(out)
}

/// Expands a `Word` into zero or more argument strings, performing word splitting
/// on unquoted variable / command-substitution expansions.
pub fn expand_word_split(word: &Word, state: &ShellState) -> Result<Vec<String>, ShellError> {
    let mut fields: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut has_content = false;

    for (idx, part) in word.parts.iter().enumerate() {
        match part {
            WordPart::Literal(s) => {
                let text = if idx == 0 {
                    expand_tilde(s, state)
                } else {
                    s.clone()
                };
                current.push_str(&text);
                has_content = true;
            }
            WordPart::SingleQuoted(s) => {
                current.push_str(s);
                has_content = true;
            }
            WordPart::DoubleQuoted(inner) => {
                has_content = true;
                for sub in inner {
                    current.push_str(&expand_part(sub, state)?);
                }
            }
            other => {
                let expanded = expand_part(other, state)?;
                let mut iter = expanded.split_whitespace().peekable();
                if expanded.starts_with(char::is_whitespace) && has_content && !current.is_empty() {
                    fields.push(std::mem::take(&mut current));
                    has_content = false;
                }
                while let Some(piece) = iter.next() {
                    current.push_str(piece);
                    has_content = true;
                    if iter.peek().is_some() {
                        fields.push(std::mem::take(&mut current));
                        has_content = false;
                    }
                }
                if expanded.ends_with(char::is_whitespace) && has_content && !current.is_empty() {
                    fields.push(std::mem::take(&mut current));
                    has_content = false;
                }
            }
        }
    }

    if has_content {
        fields.push(current);
    }
    Ok(fields)
}

fn expand_part(part: &WordPart, state: &ShellState) -> Result<String, ShellError> {
    match part {
        WordPart::Literal(s) | WordPart::SingleQuoted(s) => Ok(s.clone()),
        WordPart::DoubleQuoted(inner) => {
            let mut out = String::new();
            for sub in inner {
                out.push_str(&expand_part(sub, state)?);
            }
            Ok(out)
        }
        WordPart::Var(name) | WordPart::VarBraced(name) => {
            Ok(state.get_var(name).unwrap_or("").to_string())
        }
        WordPart::LastStatus => Ok(state.last_status.to_string()),
        WordPart::CommandSubst(cmd) => eval_command_subst(cmd, state),
    }
}

fn expand_tilde(s: &str, state: &ShellState) -> String {
    if s == "~" {
        return state.get_var("HOME").unwrap_or("~").to_string();
    }
    if let Some(rest) = s.strip_prefix("~/")
        && let Some(home) = state.get_var("HOME")
    {
        return format!("{home}/{rest}");
    }
    s.to_string()
}

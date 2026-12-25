use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellError {
    /// Unfinished quote, escape, command substitution, or control block.
    Incomplete(String),
    /// Invalid syntax or tokenization error.
    Syntax(String),
    /// I/O error wrapper.
    Io(String),
}

impl ShellError {
    pub fn syntax(msg: impl Into<String>) -> Self {
        Self::Syntax(msg.into())
    }

    pub fn incomplete(msg: impl Into<String>) -> Self {
        Self::Incomplete(msg.into())
    }

    pub fn exit_status(&self) -> i32 {
        match self {
            Self::Incomplete(_) | Self::Syntax(_) => 2,
            Self::Io(_) => 1,
        }
    }
}

impl fmt::Display for ShellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Incomplete(msg) => write!(f, "unexpected end of input: {msg}"),
            Self::Syntax(msg) => write!(f, "syntax error: {msg}"),
            Self::Io(msg) => write!(f, "{msg}"),
        }
    }
}

impl From<std::io::Error> for ShellError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

pub fn is_valid_ident(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

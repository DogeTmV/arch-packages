use crate::error::is_valid_ident;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WordPart {
    Literal(String),
    SingleQuoted(String),
    DoubleQuoted(Vec<WordPart>),
    Var(String),
    VarBraced(String),
    LastStatus,
    CommandSubst(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub parts: Vec<WordPart>,
}

impl Word {
    pub fn new(parts: Vec<WordPart>) -> Self {
        Self { parts }
    }

    /// Returns the text if this word consists solely of a single unquoted literal.
    /// Used for keyword recognition (`if`, `then`, `fi`, etc.).
    pub fn as_plain_literal(&self) -> Option<&str> {
        if self.parts.len() == 1
            && let WordPart::Literal(s) = &self.parts[0]
        {
            return Some(s.as_str());
        }
        None
    }

    /// Splits a leading `NAME=VALUE` assignment if the word begins with a valid
    /// unquoted identifier immediately followed by `=`.
    pub fn split_assignment(&self) -> Option<(String, Word)> {
        let first = self.parts.first()?;
        let WordPart::Literal(lit) = first else {
            return None;
        };
        let eq_idx = lit.find('=')?;
        let name = &lit[..eq_idx];
        if !is_valid_ident(name) {
            return None;
        }
        let mut value_parts = Vec::with_capacity(self.parts.len());
        let rest = &lit[eq_idx + 1..];
        if !rest.is_empty() {
            value_parts.push(WordPart::Literal(rest.to_string()));
        }
        value_parts.extend(self.parts[1..].iter().cloned());
        Some((name.to_string(), Word::new(value_parts)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleCommand {
    pub assignments: Vec<(String, Word)>,
    pub args: Vec<Word>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfBranch {
    pub cond: Vec<Statement>,
    pub body: Vec<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    Simple(SimpleCommand),
    Pipeline(Vec<SimpleCommand>),
    If {
        branches: Vec<IfBranch>,
        else_body: Option<Vec<Statement>>,
    },
    While {
        cond: Vec<Statement>,
        body: Vec<Statement>,
    },
    For {
        var: String,
        items: Option<Vec<Word>>,
        body: Vec<Statement>,
    },
}

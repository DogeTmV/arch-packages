use crate::ast::{Word, WordPart};
use crate::error::ShellError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Word(Word),
    Pipe,
    Newline,
    Semicolon,
}

pub fn tokenize(input: &str) -> Result<Vec<Token>, ShellError> {
    let mut lexer = Lexer::new(input);
    let mut tokens = Vec::new();
    while let Some(tok) = lexer.next_token()? {
        tokens.push(tok);
    }
    Ok(tokens)
}

struct Lexer<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.input[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn starts_with(&self, s: &str) -> bool {
        self.input[self.pos..].starts_with(s)
    }

    fn skip_horizontal_ws(&mut self) {
        while let Some(ch) = self.peek() {
            if ch == ' ' || ch == '\t' || ch == '\r' {
                self.bump();
            } else {
                break;
            }
        }
    }

    fn next_token(&mut self) -> Result<Option<Token>, ShellError> {
        loop {
            self.skip_horizontal_ws();
            match self.peek() {
                None => return Ok(None),
                Some('#') => {
                    while let Some(ch) = self.bump() {
                        if ch == '\n' {
                            return Ok(Some(Token::Newline));
                        }
                    }
                    return Ok(None);
                }
                Some('\n') => {
                    self.bump();
                    return Ok(Some(Token::Newline));
                }
                Some(';') => {
                    self.bump();
                    return Ok(Some(Token::Semicolon));
                }
                Some('|') => {
                    self.bump();
                    return Ok(Some(Token::Pipe));
                }
                Some(_) => {
                    let word = self.read_word()?;
                    // Line continuation `\<newline>` outside quotes yields empty word parts.
                    if word.parts.is_empty() {
                        continue;
                    }
                    return Ok(Some(Token::Word(word)));
                }
            }
        }
    }

    fn read_word(&mut self) -> Result<Word, ShellError> {
        let mut parts = Vec::new();
        let mut literal = String::new();

        let flush_lit = |lit: &mut String, parts: &mut Vec<WordPart>| {
            if !lit.is_empty() {
                parts.push(WordPart::Literal(std::mem::take(lit)));
            }
        };

        while let Some(ch) = self.peek() {
            match ch {
                ' ' | '\t' | '\r' | '\n' | ';' | '|' => break,
                '\\' => {
                    self.bump();
                    match self.bump() {
                        Some('\n') => {
                            // Line continuation: skip both backslash and newline.
                        }
                        Some(escaped) => literal.push(escaped),
                        None => return Err(ShellError::incomplete("trailing backslash")),
                    }
                }
                '\'' => {
                    flush_lit(&mut literal, &mut parts);
                    let quoted = self.read_single_quoted()?;
                    parts.push(WordPart::SingleQuoted(quoted));
                }
                '"' => {
                    flush_lit(&mut literal, &mut parts);
                    let quoted = self.read_double_quoted()?;
                    parts.push(WordPart::DoubleQuoted(quoted));
                }
                '$' => {
                    flush_lit(&mut literal, &mut parts);
                    parts.push(self.read_dollar()?);
                }
                _ => {
                    literal.push(ch);
                    self.bump();
                }
            }
        }

        flush_lit(&mut literal, &mut parts);
        Ok(Word::new(parts))
    }

    fn read_single_quoted(&mut self) -> Result<String, ShellError> {
        // Consume opening '\''
        self.bump();
        let mut out = String::new();
        while let Some(ch) = self.bump() {
            if ch == '\'' {
                return Ok(out);
            }
            out.push(ch);
        }
        Err(ShellError::incomplete("unclosed single quote"))
    }

    fn read_double_quoted(&mut self) -> Result<Vec<WordPart>, ShellError> {
        // Consume opening '"'
        self.bump();
        let mut parts = Vec::new();
        let mut literal = String::new();

        let flush_lit = |lit: &mut String, parts: &mut Vec<WordPart>| {
            if !lit.is_empty() {
                parts.push(WordPart::Literal(std::mem::take(lit)));
            }
        };

        while let Some(ch) = self.peek() {
            match ch {
                '"' => {
                    self.bump();
                    flush_lit(&mut literal, &mut parts);
                    return Ok(parts);
                }
                '\\' => {
                    self.bump();
                    match self.bump() {
                        Some('\n') => {
                            // Line continuation inside double quotes.
                        }
                        Some(next @ ('"' | '\\' | '$' | '`')) => literal.push(next),
                        Some(other) => {
                            literal.push('\\');
                            literal.push(other);
                        }
                        None => return Err(ShellError::incomplete("unclosed double quote")),
                    }
                }
                '$' => {
                    flush_lit(&mut literal, &mut parts);
                    parts.push(self.read_dollar()?);
                }
                _ => {
                    literal.push(ch);
                    self.bump();
                }
            }
        }
        Err(ShellError::incomplete("unclosed double quote"))
    }

    fn read_dollar(&mut self) -> Result<WordPart, ShellError> {
        // Consume '$'
        self.bump();
        match self.peek() {
            Some('?') => {
                self.bump();
                Ok(WordPart::LastStatus)
            }
            Some('{') => {
                self.bump();
                let mut name = String::new();
                while let Some(ch) = self.bump() {
                    if ch == '}' {
                        if name.is_empty() {
                            return Err(ShellError::syntax("bad substitution: ${}"));
                        }
                        if name == "?" {
                            return Ok(WordPart::LastStatus);
                        }
                        return Ok(WordPart::VarBraced(name));
                    }
                    name.push(ch);
                }
                Err(ShellError::incomplete("unclosed ${...}"))
            }
            Some('(') => {
                let inner = self.read_command_subst()?;
                Ok(WordPart::CommandSubst(inner))
            }
            Some(ch) if ch.is_ascii_alphabetic() || ch == '_' => {
                let mut name = String::new();
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        name.push(c);
                        self.bump();
                    } else {
                        break;
                    }
                }
                Ok(WordPart::Var(name))
            }
            _ => Ok(WordPart::Literal("$".to_string())),
        }
    }

    fn read_command_subst(&mut self) -> Result<String, ShellError> {
        // Consume opening '('
        self.bump();
        let start = self.pos;
        let mut depth = 1usize;
        let mut in_single = false;
        let mut in_double = false;

        while let Some(ch) = self.peek() {
            if in_single {
                self.bump();
                if ch == '\'' {
                    in_single = false;
                }
                continue;
            }
            if in_double {
                if ch == '\\' {
                    self.bump();
                    self.bump();
                    continue;
                }
                if ch == '"' {
                    self.bump();
                    in_double = false;
                    continue;
                }
                if self.starts_with("$(") {
                    self.bump();
                    self.bump();
                    depth += 1;
                    continue;
                }
                self.bump();
                continue;
            }
            match ch {
                '\\' => {
                    self.bump();
                    self.bump();
                }
                '\'' => {
                    self.bump();
                    in_single = true;
                }
                '"' => {
                    self.bump();
                    in_double = true;
                }
                '(' => {
                    self.bump();
                    depth += 1;
                }
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let inner = self.input[start..self.pos].to_string();
                        self.bump();
                        return Ok(inner);
                    }
                    self.bump();
                }
                _ => {
                    self.bump();
                }
            }
        }

        Err(ShellError::incomplete("unclosed $(...)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_basic_words_and_separators() {
        let toks = tokenize("echo hi; list -la\n").unwrap();
        assert_eq!(toks.len(), 6);
        assert!(matches!(toks[2], Token::Semicolon));
        assert!(matches!(toks[5], Token::Newline));
    }

    #[test]
    fn handles_quotes_and_vars() {
        let toks = tokenize("echo 'a $b' \"hi $USER $(pwd)\"").unwrap();
        assert_eq!(toks.len(), 3);
        let Token::Word(w1) = &toks[1] else { panic!() };
        assert_eq!(w1.parts, vec![WordPart::SingleQuoted("a $b".into())]);
        let Token::Word(w2) = &toks[2] else { panic!() };
        let WordPart::DoubleQuoted(inner) = &w2.parts[0] else {
            panic!()
        };
        assert_eq!(
            inner,
            &vec![
                WordPart::Literal("hi ".into()),
                WordPart::Var("USER".into()),
                WordPart::Literal(" ".into()),
                WordPart::CommandSubst("pwd".into()),
            ]
        );
    }

    #[test]
    fn handles_nested_command_subst() {
        let toks = tokenize("echo $(echo $(pwd))").unwrap();
        let Token::Word(w) = &toks[1] else { panic!() };
        assert_eq!(w.parts, vec![WordPart::CommandSubst("echo $(pwd)".into())]);
    }

    #[test]
    fn detects_incomplete_quotes_and_subst() {
        assert!(matches!(tokenize("echo 'unclosed"), Err(ShellError::Incomplete(_))));
        assert!(matches!(tokenize("echo \"unclosed"), Err(ShellError::Incomplete(_))));
        assert!(matches!(tokenize("echo $(pwd"), Err(ShellError::Incomplete(_))));
        assert!(matches!(tokenize("echo ${HOME"), Err(ShellError::Incomplete(_))));
    }

    #[test]
    fn ignores_comments() {
        let toks = tokenize("echo hi # this is a comment\npwd").unwrap();
        assert_eq!(toks.len(), 4);
    }
}

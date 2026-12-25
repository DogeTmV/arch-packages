use crate::ast::{IfBranch, SimpleCommand, Statement, Word};
use crate::error::{ShellError, is_valid_ident};
use crate::lexer::{Token, tokenize};

const BLOCK_TERMINATORS: &[&str] = &["then", "elif", "else", "fi", "do", "done"];

pub fn parse(input: &str) -> Result<Vec<Statement>, ShellError> {
    let tokens = tokenize(input)?;
    let mut parser = Parser::new(tokens);
    let stmts = parser.parse_list(&[])?;
    if let Some(tok) = parser.peek() {
        return Err(ShellError::syntax(format!("unexpected token {tok:?}")));
    }
    Ok(stmts)
}

/// Parses input for non-interactive evaluation (`-c` / script files), turning
/// `Incomplete` into a hard syntax error.
pub fn parse_complete(input: &str) -> Result<Vec<Statement>, ShellError> {
    match parse(input) {
        Err(ShellError::Incomplete(msg)) => Err(ShellError::syntax(format!(
            "unexpected end of input: {msg}"
        ))),
        other => other,
    }
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn bump(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let tok = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(tok)
        } else {
            None
        }
    }

    fn peek_keyword(&self) -> Option<&str> {
        match self.peek() {
            Some(Token::Word(w)) => w.as_plain_literal(),
            _ => None,
        }
    }

    fn skip_separators(&mut self) {
        while matches!(self.peek(), Some(Token::Newline | Token::Semicolon)) {
            self.bump();
        }
    }

    fn parse_list(&mut self, stop_keywords: &[&str]) -> Result<Vec<Statement>, ShellError> {
        let mut stmts = Vec::new();
        loop {
            self.skip_separators();
            let Some(kw) = self.peek_keyword() else {
                if self.peek().is_none() {
                    break;
                }
                stmts.push(self.parse_statement()?);
                self.consume_stmt_terminator(stop_keywords)?;
                continue;
            };
            if stop_keywords.contains(&kw) {
                break;
            }
            if BLOCK_TERMINATORS.contains(&kw) && !stop_keywords.contains(&kw) {
                return Err(ShellError::syntax(format!("unexpected keyword `{kw}`")));
            }
            stmts.push(self.parse_statement()?);
            self.consume_stmt_terminator(stop_keywords)?;
        }
        Ok(stmts)
    }

    fn consume_stmt_terminator(&mut self, stop_keywords: &[&str]) -> Result<(), ShellError> {
        match self.peek() {
            None => Ok(()),
            Some(Token::Newline | Token::Semicolon) => {
                self.skip_separators();
                Ok(())
            }
            Some(_) => {
                if let Some(kw) = self.peek_keyword()
                    && stop_keywords.contains(&kw)
                {
                    return Ok(());
                }
                Err(ShellError::syntax("expected ';' or newline between statements"))
            }
        }
    }

    fn expect_keyword(&mut self, expected: &str, context: &str) -> Result<(), ShellError> {
        match self.peek_keyword() {
            Some(kw) if kw == expected => {
                self.bump();
                Ok(())
            }
            None => Err(ShellError::incomplete(format!("expected `{expected}` {context}"))),
            Some(other) => Err(ShellError::syntax(format!(
                "expected `{expected}` {context}, found `{other}`"
            ))),
        }
    }

    fn parse_statement(&mut self) -> Result<Statement, ShellError> {
        match self.peek_keyword() {
            Some("if") => self.parse_if(),
            Some("while") => self.parse_while(),
            Some("for") => self.parse_for(),
            _ => self.parse_pipeline(),
        }
    }

    fn parse_pipeline(&mut self) -> Result<Statement, ShellError> {
        let first = self.parse_simple()?;
        if !matches!(self.peek(), Some(Token::Pipe)) {
            return Ok(Statement::Simple(first));
        }
        let mut stages = vec![first];
        while matches!(self.peek(), Some(Token::Pipe)) {
            self.bump(); // '|'
            while matches!(self.peek(), Some(Token::Newline)) {
                self.bump();
            }
            if self.peek().is_none() {
                return Err(ShellError::incomplete("expected command after `|`"));
            }
            let next = self.parse_simple()?;
            if next.assignments.is_empty() && next.args.is_empty() {
                return Err(ShellError::syntax("expected command after `|`"));
            }
            stages.push(next);
        }
        Ok(Statement::Pipeline(stages))
    }

    fn parse_if(&mut self) -> Result<Statement, ShellError> {
        self.bump(); // 'if'
        let mut branches = Vec::new();

        let cond = self.parse_list(&["then"])?;
        if cond.is_empty() {
            return Err(ShellError::syntax("missing condition after `if`"));
        }
        self.expect_keyword("then", "after `if` condition")?;
        let body = self.parse_list(&["elif", "else", "fi"])?;
        branches.push(IfBranch { cond, body });

        while self.peek_keyword() == Some("elif") {
            self.bump(); // 'elif'
            let cond = self.parse_list(&["then"])?;
            if cond.is_empty() {
                return Err(ShellError::syntax("missing condition after `elif`"));
            }
            self.expect_keyword("then", "after `elif` condition")?;
            let body = self.parse_list(&["elif", "else", "fi"])?;
            branches.push(IfBranch { cond, body });
        }

        let else_body = if self.peek_keyword() == Some("else") {
            self.bump(); // 'else'
            Some(self.parse_list(&["fi"])?)
        } else {
            None
        };

        self.expect_keyword("fi", "to close `if` block")?;
        Ok(Statement::If {
            branches,
            else_body,
        })
    }

    fn parse_while(&mut self) -> Result<Statement, ShellError> {
        self.bump(); // 'while'
        let cond = self.parse_list(&["do"])?;
        if cond.is_empty() {
            return Err(ShellError::syntax("missing condition after `while`"));
        }
        self.expect_keyword("do", "after `while` condition")?;
        let body = self.parse_list(&["done"])?;
        self.expect_keyword("done", "to close `while` loop")?;
        Ok(Statement::While { cond, body })
    }

    fn parse_for(&mut self) -> Result<Statement, ShellError> {
        self.bump(); // 'for'
        let var = match self.bump() {
            Some(Token::Word(w)) => match w.as_plain_literal() {
                Some(name) if is_valid_ident(name) => name.to_string(),
                _ => {
                    return Err(ShellError::syntax(
                        "invalid variable name in `for` loop",
                    ));
                }
            },
            None => return Err(ShellError::incomplete("expected variable name after `for`")),
            Some(_) => {
                return Err(ShellError::syntax("expected variable name after `for`"));
            }
        };

        let items = if self.peek_keyword() == Some("in") {
            self.bump(); // 'in'
            let mut list: Vec<Word> = Vec::new();
            while let Some(Token::Word(w)) = self.peek() {
                list.push(w.clone());
                self.bump();
            }
            Some(list)
        } else {
            None
        };

        // Optional separator before `do`
        match self.peek() {
            Some(Token::Semicolon | Token::Newline) => self.skip_separators(),
            None => return Err(ShellError::incomplete("expected `do` in `for` loop")),
            Some(_) => {}
        }

        self.expect_keyword("do", "in `for` loop")?;
        let body = self.parse_list(&["done"])?;
        self.expect_keyword("done", "to close `for` loop")?;
        Ok(Statement::For { var, items, body })
    }

    fn parse_simple(&mut self) -> Result<SimpleCommand, ShellError> {
        let mut assignments = Vec::new();
        let mut args = Vec::new();
        let mut saw_command = false;

        while let Some(Token::Word(w)) = self.peek() {
            if !saw_command
                && let Some((name, val)) = w.split_assignment()
            {
                assignments.push((name, val));
                self.bump();
                continue;
            }
            saw_command = true;
            args.push(w.clone());
            self.bump();
        }

        Ok(SimpleCommand { assignments, args })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_if_elif_else_fi() {
        let stmts = parse("if true; then echo a; elif false; then echo b; else echo c; fi").unwrap();
        assert_eq!(stmts.len(), 1);
        match &stmts[0] {
            Statement::If {
                branches,
                else_body,
            } => {
                assert_eq!(branches.len(), 2);
                assert!(else_body.is_some());
            }
            _ => panic!("expected If"),
        }
    }

    #[test]
    fn parses_for_and_while() {
        let stmts = parse("for x in 1 2 3; do echo $x; done\nwhile false; do echo no; done").unwrap();
        assert_eq!(stmts.len(), 2);
        assert!(matches!(stmts[0], Statement::For { .. }));
        assert!(matches!(stmts[1], Statement::While { .. }));
    }

    #[test]
    fn detects_incomplete_blocks() {
        assert!(matches!(parse("if true; then echo hi"), Err(ShellError::Incomplete(_))));
        assert!(matches!(parse("for i in a b; do echo $i"), Err(ShellError::Incomplete(_))));
        assert!(matches!(parse("while true; do echo x"), Err(ShellError::Incomplete(_))));
    }

    #[test]
    fn parses_assignments_before_command() {
        let stmts = parse("FOO=bar BAZ=\"hi\" echo $FOO").unwrap();
        let Statement::Simple(cmd) = &stmts[0] else {
            panic!()
        };
        assert_eq!(cmd.assignments.len(), 2);
        assert_eq!(cmd.args.len(), 2);
    }

    #[test]
    fn rejects_stray_fi() {
        assert!(matches!(parse("fi"), Err(ShellError::Syntax(_))));
    }
}

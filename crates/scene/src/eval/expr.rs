//! A parser for the small JavaScript subset that QML bindings usually use: literals,
//! names, member access, calls, unary and binary operators and the ternary.

#[derive(Clone, Debug, PartialEq)]
pub enum Ast {
    Number(f64),
    String(String),
    Bool(bool),
    Null,
    Undefined,
    Ident(String),
    Member(Box<Ast>, String),
    Index(Box<Ast>, Box<Ast>),
    Call(Box<Ast>, Vec<Ast>),
    Array(Vec<Ast>),
    Unary(&'static str, Box<Ast>),
    Binary(&'static str, Box<Ast>, Box<Ast>),
    Cond(Box<Ast>, Box<Ast>, Box<Ast>),
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    String(String),
    Ident(String),
    Punct(&'static str),
}

/// Longest first, so `===` wins over `==`.
const PUNCTUATION: &[&str] = &[
    "===", "!==", "==", "!=", "<=", ">=", "&&", "||", "??", "(", ")", "[", "]", ",", ".", "?", ":",
    "+", "-", "*", "/", "%", "!", "<", ">", "|", "&", ";",
];

fn tokenize(src: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = src;
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("//") {
            rest = after.find('\n').map_or("", |end| &after[end..]);
            continue;
        }
        if let Some(after) = rest.strip_prefix("/*") {
            rest = &after[after.find("*/")? + 2..];
            continue;
        }
        let Some(c) = rest.chars().next() else { break };
        if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())) {
            let mut end = 0;
            let bytes = rest.as_bytes();
            if rest.starts_with("0x") || rest.starts_with("0X") {
                end = 2;
                while end < bytes.len() && bytes[end].is_ascii_hexdigit() {
                    end += 1;
                }
                tokens.push(Token::Number(
                    i64::from_str_radix(&rest[2..end], 16).ok()? as f64
                ));
            } else {
                while end < bytes.len() {
                    let b = bytes[end];
                    let exponent_sign = (b == b'+' || b == b'-')
                        && end > 0
                        && (bytes[end - 1] == b'e' || bytes[end - 1] == b'E');
                    if b.is_ascii_digit() || b == b'.' || b == b'e' || b == b'E' || exponent_sign {
                        end += 1;
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Number(rest[..end].parse().ok()?));
            }
            rest = &rest[end..];
        } else if c == '"' || c == '\'' {
            let mut end = 1;
            let bytes = rest.as_bytes();
            while end < bytes.len() && bytes[end] != c as u8 {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            if end >= bytes.len() {
                return None;
            }
            tokens.push(Token::String(crate::qml::unquote(&rest[..=end])?));
            rest = &rest[end + 1..];
        } else if c.is_alphabetic() || c == '_' || c == '$' {
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                .unwrap_or(rest.len());
            tokens.push(Token::Ident(rest[..end].to_string()));
            rest = &rest[end..];
        } else {
            let punct = PUNCTUATION.iter().find(|p| rest.starts_with(**p))?;
            tokens.push(Token::Punct(punct));
            rest = &rest[punct.len()..];
        }
    }
    Some(tokens)
}

/// Parses one expression. `None` for anything outside the subset, such as statements,
/// functions or object literals.
pub fn parse(src: &str) -> Option<Ast> {
    let mut tokens = tokenize(src)?;
    // A single trailing `;` is common in hand-written files.
    if tokens.last() == Some(&Token::Punct(";")) {
        tokens.pop();
    }
    let mut parser = Parser { tokens, pos: 0 };
    let ast = parser.expression()?;
    (parser.pos == parser.tokens.len()).then_some(ast)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

/// Binary operators by precedence, loosest first.
const LEVELS: &[&[&str]] = &[
    &["??"],
    &["||"],
    &["&&"],
    &["|"],
    &["&"],
    &["==", "!=", "===", "!=="],
    &["<", ">", "<=", ">="],
    &["+", "-"],
    &["*", "/", "%"],
];

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn eat(&mut self, punct: &str) -> bool {
        if matches!(self.peek(), Some(Token::Punct(p)) if *p == punct) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expression(&mut self) -> Option<Ast> {
        let condition = self.binary(0)?;
        if self.eat("?") {
            let then = self.expression()?;
            if !self.eat(":") {
                return None;
            }
            let otherwise = self.expression()?;
            return Some(Ast::Cond(
                Box::new(condition),
                Box::new(then),
                Box::new(otherwise),
            ));
        }
        Some(condition)
    }

    fn binary(&mut self, level: usize) -> Option<Ast> {
        let Some(ops) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        loop {
            let op = match self.peek() {
                Some(Token::Punct(p)) => ops.iter().find(|op| **op == *p).copied(),
                _ => None,
            };
            let Some(op) = op else { return Some(left) };
            self.pos += 1;
            let right = self.binary(level + 1)?;
            left = Ast::Binary(op, Box::new(left), Box::new(right));
        }
    }

    fn unary(&mut self) -> Option<Ast> {
        for op in ["!", "-", "+"] {
            if self.eat(op) {
                return Some(Ast::Unary(op, Box::new(self.unary()?)));
            }
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Option<Ast> {
        let mut ast = self.primary()?;
        loop {
            if self.eat(".") {
                match self.tokens.get(self.pos)? {
                    Token::Ident(name) => {
                        ast = Ast::Member(Box::new(ast), name.clone());
                        self.pos += 1;
                    }
                    _ => return None,
                }
            } else if self.eat("(") {
                let args = self.list(")")?;
                ast = Ast::Call(Box::new(ast), args);
            } else if self.eat("[") {
                let index = self.expression()?;
                if !self.eat("]") {
                    return None;
                }
                ast = Ast::Index(Box::new(ast), Box::new(index));
            } else {
                return Some(ast);
            }
        }
    }

    /// Comma-separated expressions up to `close`, which is consumed.
    fn list(&mut self, close: &str) -> Option<Vec<Ast>> {
        let mut items = Vec::new();
        if self.eat(close) {
            return Some(items);
        }
        loop {
            items.push(self.expression()?);
            if self.eat(close) {
                return Some(items);
            }
            if !self.eat(",") {
                return None;
            }
        }
    }

    fn primary(&mut self) -> Option<Ast> {
        let token = self.tokens.get(self.pos)?.clone();
        self.pos += 1;
        Some(match token {
            Token::Number(n) => Ast::Number(n),
            Token::String(s) => Ast::String(s),
            Token::Ident(name) => match name.as_str() {
                "true" => Ast::Bool(true),
                "false" => Ast::Bool(false),
                "null" => Ast::Null,
                "undefined" => Ast::Undefined,
                // Statements and function literals are outside the subset.
                "function" | "return" | "var" | "let" | "const" | "if" | "new" => return None,
                _ => Ast::Ident(name),
            },
            Token::Punct("(") => {
                let inner = self.expression()?;
                if !self.eat(")") {
                    return None;
                }
                inner
            }
            Token::Punct("[") => Ast::Array(self.list("]")?),
            Token::Punct(_) => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident(name: &str) -> Box<Ast> {
        Box::new(Ast::Ident(name.into()))
    }

    #[test]
    fn parses_common_bindings() {
        assert_eq!(
            parse("qsTr(\"Welcome\")"),
            Some(Ast::Call(
                ident("qsTr"),
                vec![Ast::String("Welcome".into())]
            ))
        );
        assert_eq!(
            parse("parent.width / 2 - 10"),
            Some(Ast::Binary(
                "-",
                Box::new(Ast::Binary(
                    "/",
                    Box::new(Ast::Member(ident("parent"), "width".into())),
                    Box::new(Ast::Number(2.))
                )),
                Box::new(Ast::Number(10.))
            ))
        );
        assert!(matches!(
            parse("root.busy ? \"#808080\" : 'red'"),
            Some(Ast::Cond(..))
        ));
        assert!(matches!(
            parse("Qt.AlignLeft | Qt.AlignTop"),
            Some(Ast::Binary("|", ..))
        ));
        assert_eq!(parse("1e3 // note"), Some(Ast::Number(1000.)));
        assert_eq!(parse("0x10"), Some(Ast::Number(16.)));
    }

    #[test]
    fn rejects_statements() {
        assert_eq!(parse("{ return 1 }"), None);
        assert_eq!(parse("function() { }"), None);
        assert_eq!(parse("a b"), None);
        assert_eq!(parse("(1"), None);
    }
}

//! A small QML tokenizer for colouring the code view and for renaming outside strings
//! and comments. It works on any text, valid or not, and never fails.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keyword,
    /// A name starting with a capital: a type or an enum (`Rectangle`, `Easing`).
    Type,
    /// A name followed by `:`, a property being set.
    Property,
    Identifier,
    String,
    Number,
    Comment,
    Punctuation,
}

impl Kind {
    /// Code, rather than text inside a string or a comment.
    pub fn is_code(self) -> bool {
        !matches!(self, Kind::String | Kind::Comment)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub range: Range<usize>,
    pub kind: Kind,
}

pub const KEYWORDS: &[&str] = &[
    "import",
    "property",
    "readonly",
    "required",
    "default",
    "signal",
    "function",
    "alias",
    "component",
    "pragma",
    "as",
    "on",
    "if",
    "else",
    "for",
    "while",
    "do",
    "return",
    "var",
    "let",
    "const",
    "new",
    "true",
    "false",
    "null",
    "undefined",
    "this",
    "parent",
    "switch",
    "case",
    "break",
    "continue",
    "typeof",
    "instanceof",
    "in",
    "of",
    "try",
    "catch",
    "finally",
    "throw",
    "int",
    "real",
    "bool",
    "string",
    "color",
    "url",
    "double",
    "list",
    "date",
    "point",
    "size",
    "rect",
    "font",
    "enumeration",
];

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Every token of `text`, in order. Whitespace is left out.
pub fn tokens(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let c = text[i..].chars().next().unwrap();
        let start = i;
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let kind = if text[i..].starts_with("//") {
            i = text[i..].find('\n').map_or(text.len(), |n| i + n);
            Kind::Comment
        } else if text[i..].starts_with("/*") {
            i = text[i + 2..]
                .find("*/")
                .map_or(text.len(), |n| i + 2 + n + 2);
            Kind::Comment
        } else if c == '"' || c == '\'' || c == '`' {
            i += 1;
            while i < text.len() {
                let b = bytes[i];
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == c as u8 {
                    i += 1;
                    break;
                }
                // A plain string ends at the line's end if it was never closed.
                if b == b'\n' && c != '`' {
                    break;
                }
                i += 1;
            }
            i = i.min(text.len());
            while !text.is_char_boundary(i) {
                i += 1;
            }
            Kind::String
        } else if c.is_ascii_digit()
            || (c == '.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            i += 1;
            while i < text.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.') {
                i += 1;
            }
            Kind::Number
        } else if is_ident_start(c) {
            i += text[i..]
                .char_indices()
                .find(|(_, c)| !is_ident(*c))
                .map_or(text.len() - i, |(n, _)| n);
            let word = &text[start..i];
            let next = text[i..].trim_start_matches([' ', '\t']);
            let prev = text[..start].trim_end_matches([' ', '\t']);
            if KEYWORDS.contains(&word) && !prev.ends_with('.') {
                Kind::Keyword
            } else if next.starts_with(':') && !next.starts_with("::") && !prev.ends_with('?') {
                Kind::Property
            } else if word.starts_with(|c: char| c.is_uppercase()) {
                Kind::Type
            } else {
                Kind::Identifier
            }
        } else {
            i += c.len_utf8();
            Kind::Punctuation
        };
        out.push(Token {
            range: start..i,
            kind,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(&str, Kind)> {
        tokens(text)
            .into_iter()
            .map(|t| (&text[t.range], t.kind))
            .collect()
    }

    #[test]
    fn tokenizes_qml() {
        let text = "import QtQuick\nRectangle { // box\n    width: 10.5; color: \"red\"\n}";
        let k = kinds(text);
        assert!(k.contains(&("import", Kind::Keyword)));
        assert!(k.contains(&("QtQuick", Kind::Type)));
        assert!(k.contains(&("Rectangle", Kind::Type)));
        assert!(k.contains(&("// box", Kind::Comment)));
        assert!(k.contains(&("width", Kind::Property)));
        assert!(k.contains(&("10.5", Kind::Number)));
        assert!(k.contains(&("\"red\"", Kind::String)));
        assert!(k.contains(&("}", Kind::Punctuation)));
    }

    #[test]
    fn unterminated_text_does_not_panic() {
        for text in [
            "\"abc",
            "/* open",
            "'x\\",
            "a.b ? c : d",
            "é \"ü\"",
            "'\\é'",
        ] {
            let _ = tokens(text);
        }
        assert_eq!(kinds("a ? b : c")[2], ("b", Kind::Identifier));
    }
}

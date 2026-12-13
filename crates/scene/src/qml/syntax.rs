//! A structural QML parser.
//!
//! It reads what the editor needs to see, the header (imports, pragmas, leading comments),
//! objects, their members and where comments and blank lines sit, and keeps every
//! JavaScript expression as source text. Nothing is interpreted, so any expression,
//! function or handler survives a round trip as long as its brackets, strings and comments
//! are balanced.

/// Where parsing failed, 1-based.
#[derive(Clone, Debug, PartialEq)]
pub struct SyntaxError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

#[derive(Debug)]
pub struct File<'a> {
    /// Everything before the root object: imports, pragmas and comments, verbatim.
    pub header: &'a str,
    pub root: Object<'a>,
    /// Everything after the root object's closing brace, verbatim.
    pub footer: &'a str,
}

#[derive(Debug)]
pub struct Object<'a> {
    /// Possibly qualified, such as `QtQuick.Rectangle`.
    pub type_name: &'a str,
    pub nodes: Vec<Node<'a>>,
}

/// One entry in an object body or array, in source order.
#[derive(Debug)]
pub enum Node<'a> {
    /// One empty line.
    Blank,
    /// A comment on its own line.
    Comment {
        text: &'a str,
        column: usize,
    },
    Member(Member<'a>),
}

#[derive(Debug)]
pub struct Member<'a> {
    pub kind: MemberKind<'a>,
    /// The whole member, verbatim, without a trailing comment or separator.
    pub text: &'a str,
    /// 0-based column the member starts at, so multi-line text can be re-indented.
    pub column: usize,
    /// A `// comment` later on the member's last line, with the text before it, such as
    /// ` // left edge` or `; // left edge`. Empty if there is none.
    pub trailing: &'a str,
}

#[derive(Debug)]
pub enum MemberKind<'a> {
    /// `Type { ... }`.
    Object(Object<'a>),
    /// `name: value`, where `name` may be dotted.
    Property { name: &'a str, value: Value<'a> },
    /// `font { pixelSize: 12 }`.
    Group { name: &'a str, nodes: Vec<Node<'a>> },
    /// Declarations and anything else the editor only preserves: `property int x: 1`,
    /// `signal clicked()`, `function f() {}`, `Behavior on x {}`, `enum`, `component`.
    Other,
}

#[derive(Debug)]
pub enum Value<'a> {
    /// A JavaScript expression or block, verbatim.
    Expr(&'a str),
    Object(Object<'a>),
    /// `[ A {}, B {} ]`: an array of objects.
    Array(Vec<Node<'a>>),
}

const DECLARATION_KEYWORDS: &[&str] = &[
    "property",
    "readonly",
    "default",
    "required",
    "signal",
    "function",
    "enum",
    "component",
    "inline",
];

pub fn parse(src: &str) -> Result<File<'_>, SyntaxError> {
    let mut p = Parser { src, pos: 0 };
    p.parse_file()
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
}

type PResult<T> = Result<T, SyntaxError>;

impl<'a> Parser<'a> {
    fn bytes(&self) -> &'a [u8] {
        self.src.as_bytes()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes().get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes().get(self.pos + offset).copied()
    }

    fn error_at(&self, pos: usize, message: impl Into<String>) -> SyntaxError {
        let before = &self.src[..pos.min(self.src.len())];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        SyntaxError {
            line,
            column,
            message: message.into(),
        }
    }

    fn error(&self, message: impl Into<String>) -> SyntaxError {
        self.error_at(self.pos, message)
    }

    fn column_of(&self, pos: usize) -> usize {
        let line_start = self.src[..pos].rfind('\n').map_or(0, |i| i + 1);
        pos - line_start
    }

    /// Skips spaces and tabs, not newlines.
    fn skip_inline_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r')) {
            self.pos += 1;
        }
    }

    /// Skips all whitespace and comments.
    fn skip_space_and_comments(&mut self) -> PResult<()> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | b'\n') => self.pos += 1,
                Some(b'/') if matches!(self.peek_at(1), Some(b'/' | b'*')) => {
                    self.skip_comment()?;
                }
                _ => return Ok(()),
            }
        }
    }

    /// Skips a `//` or `/* */` comment starting at the cursor. A line comment stops before
    /// its newline.
    fn skip_comment(&mut self) -> PResult<()> {
        let start = self.pos;
        if self.peek_at(1) == Some(b'/') {
            while !matches!(self.peek(), None | Some(b'\n')) {
                self.pos += 1;
            }
        } else {
            match self.src[self.pos + 2..].find("*/") {
                Some(end) => self.pos += 2 + end + 2,
                None => return Err(self.error_at(start, "unclosed comment")),
            }
        }
        Ok(())
    }

    fn is_ident_start(c: u8) -> bool {
        c.is_ascii_alphabetic() || c == b'_' || c == b'$' || c >= 0x80
    }

    fn is_ident_char(c: u8) -> bool {
        Self::is_ident_start(c) || c.is_ascii_digit()
    }

    /// Reads an identifier at the cursor, or returns `None` without moving.
    fn ident(&mut self) -> Option<&'a str> {
        let start = self.pos;
        if !self.peek().is_some_and(Self::is_ident_start) {
            return None;
        }
        while self.peek().is_some_and(Self::is_ident_char) {
            self.pos += 1;
        }
        Some(&self.src[start..self.pos])
    }

    /// Reads `a.b.c` at the cursor, or returns `None` without moving.
    fn dotted_ident(&mut self) -> Option<&'a str> {
        let start = self.pos;
        self.ident()?;
        while self.peek() == Some(b'.') && self.peek_at(1).is_some_and(Self::is_ident_start) {
            self.pos += 1;
            self.ident();
        }
        Some(&self.src[start..self.pos])
    }

    /// Whether an object starts at the cursor: a dotted name whose last part starts with
    /// an uppercase letter, followed by `{`.
    fn at_object_start(&mut self) -> bool {
        let start = self.pos;
        let result = (|| {
            let name = self.dotted_ident()?;
            let last = name.rsplit('.').next()?;
            if !last.starts_with(|c: char| c.is_ascii_uppercase()) {
                return None;
            }
            self.skip_space_and_comments().ok()?;
            (self.peek() == Some(b'{')).then_some(())
        })()
        .is_some();
        self.pos = start;
        result
    }

    fn parse_file(&mut self) -> PResult<File<'a>> {
        // Header: whitespace, comments, imports and pragmas, up to the root object.
        loop {
            self.skip_space_and_comments()?;
            let start = self.pos;
            match self.ident() {
                Some("import" | "pragma") => {
                    while !matches!(self.peek(), None | Some(b'\n')) {
                        self.pos += 1;
                    }
                }
                Some(_) => {
                    self.pos = start;
                    break;
                }
                None if self.peek().is_none() => {
                    return Err(self.error("the file has no root object"));
                }
                None => return Err(self.error("expected an import or the root object")),
            }
        }
        let root_start = self.pos;
        if !self.at_object_start() {
            return Err(self.error("expected the root object, such as `Rectangle {`"));
        }
        let root = self.parse_object()?;
        let footer_start = self.pos;
        self.skip_space_and_comments()?;
        if self.peek().is_some() {
            return Err(self.error("unexpected text after the root object"));
        }
        Ok(File {
            header: &self.src[..root_start],
            root,
            footer: &self.src[footer_start..],
        })
    }

    /// Parses `Type { ... }` at the cursor.
    fn parse_object(&mut self) -> PResult<Object<'a>> {
        let type_name = self.dotted_ident().expect("checked by at_object_start");
        self.skip_space_and_comments()?;
        debug_assert_eq!(self.peek(), Some(b'{'));
        let open = self.pos;
        self.pos += 1;
        let nodes = self.parse_nodes(b'}', open)?;
        Ok(Object { type_name, nodes })
    }

    /// Parses members, comments and blank lines up to and including `close`.
    fn parse_nodes(&mut self, close: u8, open: usize) -> PResult<Vec<Node<'a>>> {
        let mut nodes = Vec::new();
        loop {
            // Whitespace and separators, counting newlines for blank lines.
            let mut newlines = 0;
            loop {
                match self.peek() {
                    Some(b'\n') => {
                        newlines += 1;
                        self.pos += 1;
                    }
                    Some(b' ' | b'\t' | b'\r') => self.pos += 1,
                    Some(b';' | b',') => {
                        newlines = 0;
                        self.pos += 1;
                    }
                    _ => break,
                }
            }
            for _ in 1..newlines {
                nodes.push(Node::Blank);
            }
            match self.peek() {
                None => {
                    let what = if close == b'}' { "`}`" } else { "`]`" };
                    return Err(self.error_at(open, format!("this is never closed by {what}")));
                }
                Some(c) if c == close => {
                    self.pos += 1;
                    return Ok(nodes);
                }
                Some(b'/') if matches!(self.peek_at(1), Some(b'/' | b'*')) => {
                    let start = self.pos;
                    self.skip_comment()?;
                    nodes.push(Node::Comment {
                        text: &self.src[start..self.pos],
                        column: self.column_of(start),
                    });
                }
                Some(_) => nodes.push(Node::Member(self.parse_member()?)),
            }
        }
    }

    fn parse_member(&mut self) -> PResult<Member<'a>> {
        let start = self.pos;
        let column = self.column_of(start);
        let kind = match self.dotted_ident() {
            None => return Err(self.error("expected a property, object or declaration")),
            // `property int x: 1` is a declaration, but `property: "x"` (as in
            // `PropertyAnimation`) is a property named `property`.
            Some(word) if DECLARATION_KEYWORDS.contains(&word) && !self.at_colon() => {
                self.pos = start;
                self.scan_expression()?;
                MemberKind::Other
            }
            Some(name) => {
                self.skip_inline_space();
                match self.peek() {
                    Some(b'{') => {
                        let last = name.rsplit('.').next().unwrap_or(name);
                        if last.starts_with(|c: char| c.is_ascii_uppercase()) {
                            self.pos = start;
                            MemberKind::Object(self.parse_object()?)
                        } else {
                            let open = self.pos;
                            self.pos += 1;
                            let nodes = self.parse_nodes(b'}', open)?;
                            MemberKind::Group { name, nodes }
                        }
                    }
                    Some(b':') => {
                        self.pos += 1;
                        self.skip_space_and_comments()?;
                        let value = self.parse_value()?;
                        MemberKind::Property { name, value }
                    }
                    // `MouseArea` with its `{` on the next line.
                    _ if {
                        self.pos = start;
                        self.at_object_start()
                    } =>
                    {
                        MemberKind::Object(self.parse_object()?)
                    }
                    _ => {
                        // `Behavior on x { }` and other forms the editor only keeps.
                        self.pos = start;
                        self.scan_expression()?;
                        MemberKind::Other
                    }
                }
            }
        };
        let end = self.pos;
        let text = &self.src[start..end];
        if text.is_empty() {
            return Err(self.error("expected a property, object or declaration"));
        }

        // A comment later on the same line belongs to this member, unless another member
        // follows first.
        let mut probe = self.pos;
        let bytes = self.bytes();
        while matches!(bytes.get(probe), Some(b' ' | b'\t' | b'\r' | b';' | b',')) {
            probe += 1;
        }
        let trailing = if bytes.get(probe) == Some(&b'/') && bytes.get(probe + 1) == Some(&b'/') {
            while !matches!(bytes.get(probe), None | Some(b'\n')) {
                probe += 1;
            }
            self.pos = probe;
            self.src[end..probe].trim_end()
        } else {
            ""
        };
        Ok(Member {
            kind,
            text,
            column,
            trailing,
        })
    }

    /// Whether a `:` follows, after spaces on this line. Does not move the cursor.
    fn at_colon(&self) -> bool {
        self.src[self.pos..]
            .trim_start_matches([' ', '\t'])
            .starts_with(':')
    }

    fn parse_value(&mut self) -> PResult<Value<'a>> {
        if self.at_object_start() {
            return Ok(Value::Object(self.parse_object()?));
        }
        if self.peek() == Some(b'[') {
            let start = self.pos;
            self.pos += 1;
            self.skip_space_and_comments()?;
            if self.at_object_start() {
                self.pos = start + 1;
                if let Ok(nodes) = self.parse_nodes(b']', start) {
                    let all_objects = nodes.iter().all(|node| match node {
                        Node::Member(member) => matches!(member.kind, MemberKind::Object(_)),
                        _ => true,
                    });
                    if all_objects {
                        return Ok(Value::Array(nodes));
                    }
                }
            }
            self.pos = start;
        }
        let start = self.pos;
        self.scan_expression()?;
        if self.pos == start {
            return Err(self.error("expected a value"));
        }
        Ok(Value::Expr(&self.src[start..self.pos]))
    }

    /// Moves the cursor past a JavaScript expression, statement block or declaration,
    /// stopping at the end of its last token. It ends at `;`, at an unmatched closing
    /// bracket, or at a newline when the expression cannot continue onto the next line.
    fn scan_expression(&mut self) -> PResult<()> {
        let mut stack: Vec<(u8, usize)> = Vec::new();
        // The last character that was not whitespace or a comment, and where it ended.
        let mut last: Option<u8> = None;
        let mut end = self.pos;
        loop {
            let Some(c) = self.peek() else {
                if let Some(&(_, open)) = stack.last() {
                    return Err(self.error_at(open, "this bracket is never closed"));
                }
                break;
            };
            match c {
                b'\n' if stack.is_empty() => {
                    if last.is_some_and(continues_after) || self.next_line_continues() {
                        self.pos += 1;
                        continue;
                    }
                    break;
                }
                b';' | b',' if stack.is_empty() => break,
                b'}' | b']' | b')' => {
                    let Some((open_char, _)) = stack.pop() else {
                        break;
                    };
                    let expected = match open_char {
                        b'{' => b'}',
                        b'[' => b']',
                        _ => b')',
                    };
                    if c != expected {
                        return Err(self.error(format!(
                            "expected `{}` but found `{}`",
                            expected as char, c as char
                        )));
                    }
                    self.pos += 1;
                    last = Some(c);
                    end = self.pos;
                }
                b'{' | b'[' | b'(' => {
                    stack.push((c, self.pos));
                    self.pos += 1;
                    last = Some(c);
                    end = self.pos;
                }
                b'"' | b'\'' => {
                    self.skip_string(c)?;
                    last = Some(b'"');
                    end = self.pos;
                }
                b'`' => {
                    self.skip_template()?;
                    last = Some(b'"');
                    end = self.pos;
                }
                b'/' if matches!(self.peek_at(1), Some(b'/' | b'*')) => self.skip_comment()?,
                b'/' if last.is_none_or(regex_may_follow) => {
                    self.skip_regex()?;
                    last = Some(b'"');
                    end = self.pos;
                }
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                _ => {
                    // `count++` and `count--` end a statement; a lone `+` or `-` does not.
                    let postfix = matches!(c, b'+' | b'-') && end == self.pos && last == Some(c);
                    self.pos += 1;
                    last = Some(if postfix { b'"' } else { c });
                    end = self.pos;
                }
            }
        }
        self.pos = end;
        Ok(())
    }

    /// Whether the next non-blank line starts with something that continues an
    /// expression, such as `? a`, `: b`, `.method()` or `+ c`.
    fn next_line_continues(&self) -> bool {
        let rest = &self.src[self.pos..];
        let next = rest.trim_start();
        if next.starts_with("//") || next.starts_with("/*") {
            return false;
        }
        next.starts_with(|c: char| "?:.+-*%&|=<>^{".contains(c))
    }

    fn skip_string(&mut self, quote: u8) -> PResult<()> {
        let start = self.pos;
        self.pos += 1;
        loop {
            match self.peek() {
                // QML's strings may run over several lines.
                None => return Err(self.error_at(start, "unclosed string")),
                Some(b'\\') => self.pos += 2,
                Some(c) if c == quote => {
                    self.pos += 1;
                    return Ok(());
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    fn skip_template(&mut self) -> PResult<()> {
        let start = self.pos;
        self.pos += 1;
        loop {
            match self.peek() {
                None => return Err(self.error_at(start, "unclosed template string")),
                Some(b'\\') => self.pos += 2,
                Some(b'`') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some(b'$') if self.peek_at(1) == Some(b'{') => {
                    self.pos += 2;
                    self.scan_expression()?;
                    self.skip_space_and_comments()?;
                    if self.peek() != Some(b'}') {
                        return Err(self.error_at(start, "unclosed template string"));
                    }
                    self.pos += 1;
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    fn skip_regex(&mut self) -> PResult<()> {
        let start = self.pos;
        self.pos += 1;
        let mut in_class = false;
        loop {
            match self.peek() {
                None | Some(b'\n') => {
                    return Err(self.error_at(start, "unclosed regular expression"))
                }
                Some(b'\\') => self.pos += 2,
                Some(b'[') => {
                    in_class = true;
                    self.pos += 1;
                }
                Some(b']') => {
                    in_class = false;
                    self.pos += 1;
                }
                Some(b'/') if !in_class => {
                    self.pos += 1;
                    while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                        self.pos += 1;
                    }
                    return Ok(());
                }
                Some(_) => self.pos += 1,
            }
        }
    }
}

/// Whether an expression whose last character is `c` must continue on the next line.
fn continues_after(c: u8) -> bool {
    b"([{,.?:+-*/%=<>!&|^~".contains(&c)
}

/// Whether a `/` after `c` starts a regular expression rather than a division.
fn regex_may_follow(c: u8) -> bool {
    b"([{,;:?=!&|+-*%<>~^}".contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members<'a>(object: &'a Object<'a>) -> Vec<&'a Member<'a>> {
        object
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Member(member) => Some(member),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reads_structure() {
        let src = "import QtQuick\n\n// Login\nRectangle {\n    id: root\n    width: 100; height: parent.height / 2 // half\n\n    font { bold: true }\n    onClicked: {\n        console.log(\"}\")\n    }\n    Text { text: 'a' }\n    states: [\n        State { name: \"a\" },\n        State { name: \"b\" }\n    ]\n}\n";
        let file = parse(src).unwrap();
        assert_eq!(file.header, "import QtQuick\n\n// Login\n");
        assert_eq!(file.footer, "\n");
        assert_eq!(file.root.type_name, "Rectangle");
        let members = members(&file.root);
        let texts: Vec<_> = members.iter().map(|m| m.text).collect();
        assert_eq!(
            texts,
            [
                "id: root",
                "width: 100",
                "height: parent.height / 2",
                "font { bold: true }",
                "onClicked: {\n        console.log(\"}\")\n    }",
                "Text { text: 'a' }",
                "states: [\n        State { name: \"a\" },\n        State { name: \"b\" }\n    ]",
            ]
        );
        assert_eq!(members[2].trailing, " // half");
        assert!(matches!(
            &members[6].kind,
            MemberKind::Property { value: Value::Array(nodes), .. } if nodes.len() == 2
        ));
        assert!(matches!(file.root.nodes[3], Node::Blank));
    }

    #[test]
    fn postfix_increments_end_a_line() {
        let file =
            parse("QtObject {\n    onA: count++\n    onB: count--\n    x: 1 +\n        2\n}\n")
                .unwrap();
        let names: Vec<&str> = members(&file.root)
            .iter()
            .map(|m| match &m.kind {
                MemberKind::Property { name, .. } => *name,
                _ => "",
            })
            .collect();
        assert_eq!(names, ["onA", "onB", "x"]);
    }

    #[test]
    fn multi_line_expressions_continue() {
        let src = "Item {\n    x: cond\n        ? 1\n        : 2\n    y: a +\n        b\n    z: /}/.test(s) ? `${ {a: 1}.a }` : 0\n}";
        let file = parse(src).unwrap();
        let texts: Vec<_> = members(&file.root).iter().map(|m| m.text).collect();
        assert_eq!(
            texts,
            [
                "x: cond\n        ? 1\n        : 2",
                "y: a +\n        b",
                "z: /}/.test(s) ? `${ {a: 1}.a }` : 0",
            ]
        );
    }

    #[test]
    fn declarations_are_kept_whole() {
        let src = "Item {\n    property int count: 3\n    signal done(int code)\n    function f(a) {\n        return a\n    }\n    Behavior on x { NumberAnimation {} }\n}";
        let file = parse(src).unwrap();
        let members = members(&file.root);
        assert_eq!(members.len(), 4);
        assert!(members.iter().all(|m| matches!(m.kind, MemberKind::Other)));
        assert_eq!(members[2].text, "function f(a) {\n        return a\n    }");
        assert_eq!(members[3].text, "Behavior on x { NumberAnimation {} }");
    }

    #[test]
    fn reports_positions() {
        let err = parse("import QtQuick\nRectangle {\n    width: (1\n}").unwrap_err();
        assert_eq!((err.line, err.column), (4, 1));
        let err = parse("Rectangle {\n    width: 1\n").unwrap_err();
        assert_eq!((err.line, err.column), (1, 11));
        assert!(parse("Rectangle {}\nText {}").is_err());
        assert!(parse("import QtQuick\n").is_err());
    }
}

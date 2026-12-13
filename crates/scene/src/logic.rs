//! What the Connections view edits: custom properties declared on items, signal
//! connections (`Connections` objects) and the actions their handlers run.
//!
//! Handlers stay JavaScript text. [`Statement::parse`] reads the shapes the visual editor
//! writes (one action, optionally under one `if`/`else`) so they can be edited as fields;
//! anything else is edited as code.

use crate::{ConnectionId, Expr, ItemId};

/// `property real speed: 1.5` on an item.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomProperty {
    pub name: String,
    /// The QML type: `real`, `string`, `color`, `alias`, `list<Item>` and so on.
    pub type_name: String,
    /// The initial value or binding, if the declaration has one.
    pub value: Option<Expr>,
    /// `readonly`, `required` or `default`, as written before `property`, with a trailing
    /// space each.
    pub modifiers: String,
}

impl CustomProperty {
    pub fn new(name: impl Into<String>, type_name: impl Into<String>, value: Option<&str>) -> Self {
        Self {
            name: name.into(),
            type_name: type_name.into(),
            value: value.map(|v| Expr::new(v.to_string())),
            modifiers: String::new(),
        }
    }

    /// The declaration as QML, without indentation.
    pub fn to_qml(&self) -> String {
        let mut text = format!(
            "{}property {} {}",
            self.modifiers, self.type_name, self.name
        );
        if let Some(value) = &self.value {
            text.push_str(": ");
            text.push_str(&value.source);
        }
        text
    }

    /// Reads `readonly property int count: 3` and the like. The value may span lines.
    pub fn parse(text: &str) -> Option<Self> {
        let mut rest = text.trim_start();
        let mut modifiers = String::new();
        loop {
            let end = rest.find(|c: char| c.is_whitespace())?;
            let word = &rest[..end];
            rest = rest[end..].trim_start();
            match word {
                "readonly" | "required" | "default" => {
                    modifiers.push_str(word);
                    modifiers.push(' ');
                }
                "property" => break,
                _ => return None,
            }
        }
        // The type, which may be generic such as `list<Item>`, then the name.
        let type_end = rest.find(|c: char| c.is_whitespace())?;
        let type_name = rest[..type_end].to_string();
        rest = rest[type_end..].trim_start();
        let name_end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let name = rest[..name_end].to_string();
        if name.is_empty() {
            return None;
        }
        let after = rest[name_end..].trim();
        let value = if after.is_empty() {
            None
        } else {
            Some(Expr::new(after.strip_prefix(':')?.trim().to_string()))
        };
        Some(Self {
            name,
            type_name,
            value,
            modifiers,
        })
    }
}

/// The types the Properties tab offers for new custom properties.
pub const CUSTOM_PROPERTY_TYPES: &[&str] = &[
    "alias",
    "bool",
    "color",
    "int",
    "real",
    "string",
    "url",
    "variant",
    "var",
    "vector2d",
    "vector3d",
    "vector4d",
    "TextureInput",
];

/// A sensible starting value for a new property of `type_name`.
pub fn default_value(type_name: &str) -> Option<&'static str> {
    Some(match type_name {
        "bool" => "false",
        "color" => "\"#ffffff\"",
        "int" | "real" => "0",
        "string" | "url" => "\"\"",
        "vector2d" => "Qt.vector2d(0, 0)",
        "vector3d" => "Qt.vector3d(0, 0, 0)",
        "vector4d" => "Qt.vector4d(0, 0, 0, 0)",
        _ => return None,
    })
}

/// What a `Connections` object listens to.
#[derive(Clone, Debug, PartialEq)]
pub enum ConnectionTarget {
    Item(ItemId),
    /// Anything else, such as `parent` or `root.model`, as written.
    Expr(String),
}

/// A `Connections` object, owned by the item it sits in.
#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub id: ConnectionId,
    /// Its QML `id`, if it has one.
    pub name: Option<String>,
    pub target: ConnectionTarget,
    pub handlers: Vec<Handler>,
}

/// `function onClicked() { ... }` or `onClicked: ...` in a `Connections` object.
#[derive(Clone, Debug, PartialEq)]
pub struct Handler {
    /// The signal without the `on` prefix, such as `clicked`.
    pub signal: String,
    /// The handler's parameters as written, such as `mouse`, for the function form.
    pub params: String,
    /// The statements, without the surrounding braces, dedented.
    pub body: String,
}

impl Handler {
    pub fn new(signal: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            signal: signal.into(),
            params: String::new(),
            body: body.into(),
        }
    }

    /// `onClicked` for `clicked`.
    pub fn handler_name(&self) -> String {
        handler_name(&self.signal)
    }
}

pub fn handler_name(signal: &str) -> String {
    let mut chars = signal.chars();
    match chars.next() {
        Some(first) => format!("on{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => "on".into(),
    }
}

/// `clicked` for `onClicked`, if `name` is a handler name.
pub fn signal_of(name: &str) -> Option<String> {
    let rest = name.strip_prefix("on")?;
    let mut chars = rest.chars();
    let first = chars.next()?;
    first
        .is_ascii_uppercase()
        .then(|| format!("{}{}", first.to_ascii_lowercase(), chars.as_str()))
}

/// The signals an item of `type_name` offers: its own, then a change signal for each
/// property.
pub fn signals(type_name: &str, props: impl IntoIterator<Item = String>) -> Vec<String> {
    let own: &[&str] = match type_name {
        "MouseArea" => &[
            "clicked",
            "doubleClicked",
            "pressed",
            "released",
            "pressAndHold",
            "entered",
            "exited",
            "positionChanged",
            "wheel",
        ],
        "Button" | "RoundButton" | "ToolButton" | "DelayButton" => &[
            "clicked",
            "pressed",
            "released",
            "toggled",
            "pressAndHold",
            "doubleClicked",
        ],
        "CheckBox" | "Switch" | "RadioButton" => &["clicked", "toggled", "pressed", "released"],
        "TextField" | "TextInput" | "TextArea" | "TextEdit" => {
            &["accepted", "editingFinished", "textEdited"]
        }
        "Slider" | "Dial" | "RangeSlider" => &["moved"],
        "SpinBox" | "ComboBox" => &["activated", "valueModified", "accepted"],
        "Timer" => &["triggered"],
        "Flickable" | "ListView" | "GridView" => &[
            "flickStarted",
            "flickEnded",
            "movementStarted",
            "movementEnded",
        ],
        name if crate::animation::is_animation(name) => crate::animation::SIGNALS,
        _ => &[],
    };
    let mut out: Vec<String> = own.iter().map(|s| s.to_string()).collect();
    for prop in props {
        // `font.pixelSize` has no change signal of its own; `font` does.
        let prop = prop.split('.').next().unwrap_or_default().to_string();
        let signal = format!("{prop}Changed");
        if !out.contains(&signal) {
            out.push(signal);
        }
    }
    out
}

/// One action a handler runs, as the visual editor offers them.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// `target.function()`.
    CallFunction { target: String, function: String },
    /// `target.property = source.sourceProperty`.
    Assign {
        target: String,
        property: String,
        source: String,
        source_property: String,
    },
    /// `target.state = "name"`.
    ChangeState { target: String, state: String },
    /// `target.property = value`, with the value as written.
    SetProperty {
        target: String,
        property: String,
        value: String,
    },
    /// `console.log("message")`.
    PrintMessage { message: String },
}

impl Action {
    pub const KINDS: [&'static str; 5] = [
        "Call Function",
        "Assign",
        "Change State",
        "Set Property",
        "Print Message",
    ];

    pub fn kind(&self) -> usize {
        match self {
            Action::CallFunction { .. } => 0,
            Action::Assign { .. } => 1,
            Action::ChangeState { .. } => 2,
            Action::SetProperty { .. } => 3,
            Action::PrintMessage { .. } => 4,
        }
    }

    /// An action of kind `kind` (an index into [`Action::KINDS`]) aimed at `target`.
    pub fn of_kind(kind: usize, target: &str) -> Self {
        let target = target.to_string();
        match kind {
            0 => Action::CallFunction {
                target,
                function: String::new(),
            },
            1 => Action::Assign {
                target,
                property: String::new(),
                source: String::new(),
                source_property: String::new(),
            },
            2 => Action::ChangeState {
                target,
                state: String::new(),
            },
            3 => Action::SetProperty {
                target,
                property: String::new(),
                value: String::new(),
            },
            _ => Action::PrintMessage {
                message: String::new(),
            },
        }
    }

    pub fn to_js(&self) -> String {
        match self {
            Action::CallFunction { target, function } => format!("{target}.{function}()"),
            Action::Assign {
                target,
                property,
                source,
                source_property,
            } => format!("{target}.{property} = {source}.{source_property}"),
            Action::ChangeState { target, state } => {
                format!("{target}.state = {}", js_string(state))
            }
            Action::SetProperty {
                target,
                property,
                value,
            } => format!("{target}.{property} = {value}"),
            Action::PrintMessage { message } => format!("console.log({})", js_string(message)),
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_end_matches(';').trim();
        if let Some(inner) = text
            .strip_prefix("console.log(")
            .and_then(|r| r.strip_suffix(')'))
        {
            return Some(Action::PrintMessage {
                message: parse_js_string(inner)?,
            });
        }
        if let Some((left, right)) = split_assignment(text) {
            let (target, property) = member(left)?;
            let right = right.trim();
            if property == "state" {
                if let Some(state) = parse_js_string(right) {
                    return Some(Action::ChangeState { target, state });
                }
            }
            if let Some((source, source_property)) = member(right) {
                if !is_literal(right) {
                    return Some(Action::Assign {
                        target,
                        property,
                        source,
                        source_property,
                    });
                }
            }
            return Some(Action::SetProperty {
                target,
                property,
                value: right.to_string(),
            });
        }
        let call = text.strip_suffix("()")?;
        let (target, function) = member(call)?;
        Some(Action::CallFunction { target, function })
    }
}

/// A comparison in a condition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compare {
    Equal,
    NotEqual,
    Greater,
    Less,
}

impl Compare {
    pub const ALL: [Compare; 4] = [
        Compare::Equal,
        Compare::NotEqual,
        Compare::Greater,
        Compare::Less,
    ];

    pub fn js(self) -> &'static str {
        match self {
            Compare::Equal => "===",
            Compare::NotEqual => "!==",
            Compare::Greater => ">",
            Compare::Less => "<",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Compare::Equal => "EQUAL",
            Compare::NotEqual => "NOT EQUAL",
            Compare::Greater => "GREATER",
            Compare::Less => "LESS",
        }
    }
}

/// `a.b === 3`, joined to the previous comparison with AND (`true`) or OR.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub and: bool,
    pub left: String,
    pub compare: Compare,
    pub right: String,
}

/// A handler the visual editor can show: one action, or one `if` with an optional `else`.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    /// Empty for no condition.
    pub condition: Vec<Comparison>,
    pub action: Action,
    pub otherwise: Option<Action>,
}

impl Statement {
    pub fn new(action: Action) -> Self {
        Self {
            condition: Vec::new(),
            action,
            otherwise: None,
        }
    }

    pub fn to_js(&self) -> String {
        if self.condition.is_empty() {
            return self.action.to_js();
        }
        let mut condition = String::new();
        for (index, c) in self.condition.iter().enumerate() {
            if index > 0 {
                condition.push_str(if c.and { " && " } else { " || " });
            }
            condition.push_str(&format!("{} {} {}", c.left, c.compare.js(), c.right));
        }
        let mut text = format!("if ({condition}) {{\n    {}\n}}", self.action.to_js());
        if let Some(otherwise) = &self.otherwise {
            text.push_str(&format!(" else {{\n    {}\n}}", otherwise.to_js()));
        }
        text
    }

    /// Reads a handler body written by [`Statement::to_js`] or by hand in the same shapes.
    pub fn parse(body: &str) -> Option<Self> {
        let body = body.trim();
        let Some(rest) = body.strip_prefix("if") else {
            if body.contains('\n') || body.trim_end_matches(';').contains(';') {
                return None;
            }
            return Action::parse(body).map(Self::new);
        };
        let rest = rest.trim_start().strip_prefix('(')?;
        let close = matching(rest, '(', ')')?;
        let condition = parse_condition(&rest[..close])?;
        let rest = rest[close + 1..].trim_start();
        let (action, rest) = block(rest)?;
        let rest = rest.trim();
        let otherwise = if rest.is_empty() {
            None
        } else {
            let rest = rest.strip_prefix("else")?.trim_start();
            let (otherwise, after) = block(rest)?;
            if !after.trim().is_empty() {
                return None;
            }
            Some(otherwise)
        };
        Some(Self {
            condition,
            action,
            otherwise,
        })
    }
}

/// `{ action }` or a bare action up to a newline, and what follows.
fn block(text: &str) -> Option<(Action, &str)> {
    if let Some(inner) = text.strip_prefix('{') {
        let close = matching(inner, '{', '}')?;
        let action = Action::parse(&inner[..close])?;
        Some((action, &inner[close + 1..]))
    } else {
        let end = text.find('\n').unwrap_or(text.len());
        let action = Action::parse(&text[..end])?;
        Some((action, &text[end..]))
    }
}

fn parse_condition(text: &str) -> Option<Vec<Comparison>> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    let mut and = true;
    loop {
        let (part, next) = match (rest.find("&&"), rest.find("||")) {
            (Some(a), Some(o)) if a < o => (&rest[..a], Some((true, &rest[a + 2..]))),
            (_, Some(o)) => (&rest[..o], Some((false, &rest[o + 2..]))),
            (Some(a), None) => (&rest[..a], Some((true, &rest[a + 2..]))),
            (None, None) => (rest, None),
        };
        let compare = [
            ("===", Compare::Equal),
            ("!==", Compare::NotEqual),
            ("==", Compare::Equal),
            ("!=", Compare::NotEqual),
            (">", Compare::Greater),
            ("<", Compare::Less),
        ]
        .into_iter()
        .find_map(|(op, compare)| part.find(op).map(|at| (at, op.len(), compare)))?;
        let (at, len, compare) = compare;
        let left = part[..at].trim();
        let right = part[at + len..].trim();
        if left.is_empty() || right.is_empty() || part.contains('(') {
            return None;
        }
        out.push(Comparison {
            and,
            left: left.to_string(),
            compare,
            right: right.to_string(),
        });
        match next {
            Some((next_and, next_rest)) => {
                and = next_and;
                rest = next_rest.trim();
            }
            None => return Some(out),
        }
    }
}

/// The index of the bracket closing the one just before `text`.
fn matching(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' | '`' => quote = Some(c),
            c if c == open => depth += 1,
            c if c == close => {
                if depth == 0 {
                    return Some(index);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// `a.b.c` as (`a.b`, `c`), when every part is an identifier.
fn member(text: &str) -> Option<(String, String)> {
    let text = text.trim();
    let (target, property) = text.rsplit_once('.')?;
    let ident = |s: &str| {
        !s.is_empty()
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !s.starts_with(|c: char| c.is_ascii_digit())
    };
    (target.split('.').all(ident) && ident(property))
        .then(|| (target.to_string(), property.to_string()))
}

/// Splits `a.b = c` at its single `=`, not `==`, `<=` and the like.
fn split_assignment(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    let at = text.find('=')?;
    let before = at.checked_sub(1).map(|i| bytes[i]);
    let after = bytes.get(at + 1).copied();
    if matches!(before, Some(b'=' | b'!' | b'<' | b'>')) || after == Some(b'=') {
        return None;
    }
    Some((&text[..at], &text[at + 1..]))
}

fn is_literal(text: &str) -> bool {
    text.parse::<f64>().is_ok()
        || matches!(text, "true" | "false" | "null" | "undefined")
        || text.starts_with(['"', '\''])
}

/// A JavaScript string literal for `text`.
pub fn js_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text of a single- or double-quoted string literal.
pub fn parse_js_string(text: &str) -> Option<String> {
    let text = text.trim();
    let quote = text.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c if c == quote => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_properties_parse_and_print() {
        let p = CustomProperty::parse("readonly property list<Item> things: [a, b]").unwrap();
        assert_eq!(p.name, "things");
        assert_eq!(p.type_name, "list<Item>");
        assert_eq!(p.modifiers, "readonly ");
        assert_eq!(p.value.as_ref().unwrap().source, "[a, b]");
        assert_eq!(p.to_qml(), "readonly property list<Item> things: [a, b]");
        let bare = CustomProperty::parse("property int count").unwrap();
        assert_eq!((bare.name.as_str(), bare.value), ("count", None));
        assert!(CustomProperty::parse("signal clicked()").is_none());
    }

    #[test]
    fn actions_round_trip() {
        let cases = [
            "root.reset()",
            "label.text = input.text",
            "root.state = \"pressed\"",
            "box.opacity = 0.5",
            "box.color = \"red\"",
            "console.log(\"hi \\\"there\\\"\")",
        ];
        let kinds = [0, 1, 2, 3, 3, 4];
        for (text, kind) in cases.iter().zip(kinds) {
            let action = Action::parse(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(action.kind(), kind, "{text}");
            assert_eq!(action.to_js(), *text);
        }
        assert_eq!(Action::parse("x == 3"), None);
        assert_eq!(Action::parse("doSomething(1, 2)"), None);
    }

    #[test]
    fn conditions_round_trip() {
        let statement = Statement {
            condition: vec![
                Comparison {
                    and: true,
                    left: "slider.value".into(),
                    compare: Compare::Greater,
                    right: "50".into(),
                },
                Comparison {
                    and: false,
                    left: "root.state".into(),
                    compare: Compare::Equal,
                    right: "\"big\"".into(),
                },
            ],
            action: Action::ChangeState {
                target: "root".into(),
                state: "big".into(),
            },
            otherwise: Some(Action::PrintMessage {
                message: "small".into(),
            }),
        };
        let js = statement.to_js();
        assert_eq!(
            js,
            "if (slider.value > 50 || root.state === \"big\") {\n    root.state = \"big\"\n} else {\n    console.log(\"small\")\n}"
        );
        assert_eq!(Statement::parse(&js), Some(statement));
        assert_eq!(
            Statement::parse("box.visible = true"),
            Some(Statement::new(Action::SetProperty {
                target: "box".into(),
                property: "visible".into(),
                value: "true".into()
            }))
        );
        // Two statements: code only.
        assert_eq!(Statement::parse("a.x = 1\nb.y = 2"), None);
    }

    #[test]
    fn signal_names() {
        assert_eq!(handler_name("clicked"), "onClicked");
        assert_eq!(signal_of("onWidthChanged").as_deref(), Some("widthChanged"));
        assert_eq!(signal_of("online"), None);
        let s = signals("Button", ["x".to_string(), "font.bold".to_string()]);
        assert_eq!(s[0], "clicked");
        assert!(s.contains(&"xChanged".to_string()) && s.contains(&"fontChanged".to_string()));
    }
}

/// A problem in hand-written JavaScript: where, from 0, and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsProblem {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// Checks that brackets, strings and comments in `code` are closed and matched, which
/// catches most typing slips before they reach the file. Template literals' `${...}` are
/// checked as code.
pub fn check_js(code: &str) -> Option<JsProblem> {
    let at = |offset: usize| {
        let before = &code[..offset];
        let line = before.matches('\n').count();
        let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count());
        (line, column)
    };
    let problem = |offset: usize, message: String| {
        let (line, column) = at(offset);
        Some(JsProblem {
            line,
            column,
            message,
        })
    };
    // Open brackets, with `` ` `` standing for a template literal being read.
    let mut stack: Vec<(char, usize)> = Vec::new();
    let chars: Vec<(usize, char)> = code.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (offset, c) = chars[i];
        let next = chars.get(i + 1).map(|(_, c)| *c);
        if stack.last().is_some_and(|(open, _)| *open == '`') {
            match c {
                '\\' => i += 1,
                '`' => {
                    stack.pop();
                }
                '$' if next == Some('{') => {
                    stack.push(('{', offset + 1));
                    i += 1;
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        match c {
            '/' if next == Some('/') => {
                while i < chars.len() && chars[i].1 != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if next == Some('*') => {
                let start = offset;
                i += 2;
                while i < chars.len()
                    && !(chars[i].1 == '*' && chars.get(i + 1).map(|c| c.1) == Some('/'))
                {
                    i += 1;
                }
                if i >= chars.len() {
                    return problem(start, "This comment is not closed with */.".into());
                }
                i += 2;
                continue;
            }
            '"' | '\'' => {
                let start = offset;
                i += 1;
                loop {
                    match chars.get(i).map(|c| c.1) {
                        None | Some('\n') => {
                            return problem(start, format!("This string is not closed with {c}."))
                        }
                        Some('\\') => i += 2,
                        Some(d) if d == c => break,
                        Some(_) => i += 1,
                    }
                }
            }
            '`' => stack.push(('`', offset)),
            '(' | '[' | '{' => stack.push((c, offset)),
            ')' | ']' | '}' => {
                let want = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                match stack.pop() {
                    Some((open, _)) if open == want => {}
                    Some((open, start)) => {
                        let (line, column) = at(start);
                        return problem(
                            offset,
                            format!(
                                "{c} does not match the {open} on line {}, column {}.",
                                line + 1,
                                column + 1
                            ),
                        );
                    }
                    None => return problem(offset, format!("{c} has nothing to close.")),
                }
            }
            _ => {}
        }
        i += 1;
    }
    let (open, start) = stack.pop()?;
    let message = match open {
        '`' => "This template string is not closed with `.".to_string(),
        _ => {
            let close = match open {
                '(' => ')',
                '[' => ']',
                _ => '}',
            };
            format!("This {open} is not closed with {close}.")
        }
    };
    problem(start, message)
}

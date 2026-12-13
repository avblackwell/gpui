use crate::ItemId;

/// An RGBA color with components in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    /// An opaque color from `0xRRGGBB`.
    pub fn rgb(hex: u32) -> Self {
        let channel = |shift: u32| ((hex >> shift) & 0xff) as f32 / 255.;
        Self {
            r: channel(16),
            g: channel(8),
            b: channel(0),
            a: 1.,
        }
    }

    /// Parses `#RRGGBB` or QML's `#AARRGGBB`.
    pub fn from_hex(text: &str) -> Option<Self> {
        let digits = text.trim().strip_prefix('#')?;
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            6 => Some(Self::rgb(value)),
            8 => Some(Self {
                a: (value >> 24) as f32 / 255.,
                ..Self::rgb(value & 0xff_ffff)
            }),
            _ => None,
        }
    }

    /// Formats as `#rrggbb`, or `#aarrggbb` when not opaque, like QML.
    pub fn to_hex(&self) -> String {
        let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
        if byte(self.a) == 255 {
            format!(
                "#{:02x}{:02x}{:02x}",
                byte(self.r),
                byte(self.g),
                byte(self.b)
            )
        } else {
            format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                byte(self.a),
                byte(self.r),
                byte(self.g),
                byte(self.b)
            )
        }
    }
}

/// A 2D vector, used for points and sizes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub origin: Vec2,
    pub size: Vec2,
}

/// A binding expression. For now only the source text is kept; a small parsed form
/// (property refs, arithmetic, ternary) for live evaluation comes later.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub source: String,
}

impl Expr {
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
        }
    }
}

/// A property value.
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    Number(f64),
    Int(i64),
    Bool(bool),
    String(String),
    Color(Rgba),
    Point(Vec2),
    Size(Vec2),
    Rect(Rect),
    Enum(String),
    Url(String),
    ItemRef(ItemId),
    Binding(Expr),
}

/// The kind of value a property holds, as declared in the [`crate::TypeRegistry`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropKind {
    Number,
    Int,
    Bool,
    String,
    Color,
    Point,
    Size,
    Rect,
    /// One of a fixed list of names.
    Enum(&'static [&'static str]),
    Url,
    ItemRef,
}

impl PropKind {
    /// Whether `value` may be stored in a property of this kind. A binding fits any kind.
    pub fn accepts(&self, value: &PropValue) -> bool {
        use PropValue as V;
        match (self, value) {
            (_, V::Binding(_)) => true,
            (PropKind::Number, V::Number(n)) => n.is_finite(),
            (PropKind::Int, V::Int(_))
            | (PropKind::Bool, V::Bool(_))
            | (PropKind::String, V::String(_))
            | (PropKind::Color, V::Color(_))
            | (PropKind::Point, V::Point(_))
            | (PropKind::Size, V::Size(_))
            | (PropKind::Rect, V::Rect(_))
            | (PropKind::Url, V::Url(_))
            | (PropKind::ItemRef, V::ItemRef(_)) => true,
            (PropKind::Enum(names), V::Enum(name)) => names.contains(&name.as_str()),
            _ => false,
        }
    }

    /// Parses text typed into a property field. Item references and bindings are not
    /// parsed from text yet.
    pub fn parse(&self, text: &str) -> Option<PropValue> {
        let text = text.trim();
        let numbers = |count: usize| -> Option<Vec<f64>> {
            let parts: Vec<f64> = text
                .split(',')
                .map(|part| part.trim().parse::<f64>().ok().filter(|n| n.is_finite()))
                .collect::<Option<_>>()?;
            (parts.len() == count).then_some(parts)
        };
        let value = match self {
            PropKind::Number => PropValue::Number(numbers(1)?[0]),
            PropKind::Int => PropValue::Int(text.parse().ok()?),
            PropKind::Bool => match text {
                "true" => PropValue::Bool(true),
                "false" => PropValue::Bool(false),
                _ => return None,
            },
            PropKind::String => PropValue::String(text.to_string()),
            PropKind::Color => PropValue::Color(Rgba::from_hex(text)?),
            PropKind::Point => {
                let n = numbers(2)?;
                PropValue::Point(Vec2 { x: n[0], y: n[1] })
            }
            PropKind::Size => {
                let n = numbers(2)?;
                PropValue::Size(Vec2 { x: n[0], y: n[1] })
            }
            PropKind::Rect => {
                let n = numbers(4)?;
                PropValue::Rect(Rect {
                    origin: Vec2 { x: n[0], y: n[1] },
                    size: Vec2 { x: n[2], y: n[3] },
                })
            }
            PropKind::Enum(names) => {
                PropValue::Enum(names.iter().find(|n| **n == text)?.to_string())
            }
            PropKind::Url => PropValue::Url(text.to_string()),
            PropKind::ItemRef => return None,
        };
        Some(value)
    }
}

fn format_number(n: f64) -> String {
    if n.fract() == 0. && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        // Trim float noise such as 0.30000000000000004 while keeping useful precision.
        let text = format!("{n:.4}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

impl PropValue {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            PropValue::Number(n) => Some(*n),
            PropValue::Int(n) => Some(*n as f64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            PropValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            PropValue::String(s) | PropValue::Enum(s) | PropValue::Url(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_color(&self) -> Option<Rgba> {
        match self {
            PropValue::Color(c) => Some(*c),
            _ => None,
        }
    }

    /// The text shown in a property field. [`PropKind::parse`] reads it back.
    pub fn display(&self) -> String {
        match self {
            PropValue::Number(n) => format_number(*n),
            PropValue::Int(n) => n.to_string(),
            PropValue::Bool(b) => b.to_string(),
            PropValue::String(s) | PropValue::Enum(s) | PropValue::Url(s) => s.clone(),
            PropValue::Color(c) => c.to_hex(),
            PropValue::Point(v) | PropValue::Size(v) => {
                format!("{}, {}", format_number(v.x), format_number(v.y))
            }
            PropValue::Rect(r) => format!(
                "{}, {}, {}, {}",
                format_number(r.origin.x),
                format_number(r.origin.y),
                format_number(r.size.x),
                format_number(r.size.y)
            ),
            PropValue::ItemRef(id) => format!("{id:?}"),
            PropValue::Binding(expr) => expr.source.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_hex_round_trips() {
        assert_eq!(Rgba::from_hex("#41cd52").unwrap().to_hex(), "#41cd52");
        assert_eq!(Rgba::from_hex("#8041cd52").unwrap().to_hex(), "#8041cd52");
        assert_eq!(Rgba::from_hex("41cd52"), None);
        assert_eq!(Rgba::from_hex("#41cd5"), None);
    }

    #[test]
    fn parse_reads_display() {
        let cases = [
            (PropKind::Number, PropValue::Number(12.5)),
            (PropKind::Number, PropValue::Number(-3.)),
            (PropKind::Int, PropValue::Int(14)),
            (PropKind::Bool, PropValue::Bool(true)),
            (PropKind::Color, PropValue::Color(Rgba::rgb(0x2d9cdb))),
            (PropKind::Size, PropValue::Size(Vec2 { x: 3., y: 4.5 })),
            (PropKind::Enum(&["A", "B"]), PropValue::Enum("B".into())),
        ];
        for (kind, value) in cases {
            assert_eq!(
                kind.parse(&value.display()),
                Some(value.clone()),
                "{kind:?}"
            );
            assert!(kind.accepts(&value));
        }
        assert_eq!(PropKind::Number.parse("abc"), None);
        assert_eq!(PropKind::Number.parse("inf"), None);
        assert_eq!(PropKind::Enum(&["A"]).parse("C"), None);
    }
}

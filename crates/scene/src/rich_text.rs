//! Styled text in Text items: the HTML subset Qt draws for `Text.RichText` and
//! `Text.StyledText`, a little Markdown for `Text.MarkdownText`, and Qt's guess for
//! `Text.AutoText`. The result is plain text plus styled ranges, for drawing and measuring.

use std::ops::Range;

use crate::eval::parse_color;
use crate::Rgba;

/// How one range of the text differs from the item's own font and color.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpanStyle {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub color: Option<Rgba>,
}

impl SpanStyle {
    fn is_plain(&self) -> bool {
        *self == SpanStyle::default()
    }

    /// `self` with whatever `over` sets on top.
    fn merged(&self, over: &SpanStyle) -> SpanStyle {
        SpanStyle {
            bold: over.bold.or(self.bold),
            italic: over.italic.or(self.italic),
            underline: over.underline.or(self.underline),
            strike: over.strike.or(self.strike),
            color: over.color.or(self.color),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    /// Byte range in [`Styled::text`].
    pub range: Range<usize>,
    pub style: SpanStyle,
}

/// Text to draw: the visible characters and the ranges with their own style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Styled {
    pub text: String,
    pub spans: Vec<Span>,
}

/// The tags Qt knows, enough to guess whether text is rich text.
const TAGS: &[&str] = &[
    "a",
    "b",
    "big",
    "blockquote",
    "body",
    "br",
    "center",
    "code",
    "dd",
    "del",
    "div",
    "dl",
    "dt",
    "em",
    "font",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "hr",
    "html",
    "i",
    "img",
    "kbd",
    "li",
    "meta",
    "nobr",
    "ol",
    "p",
    "pre",
    "qt",
    "s",
    "samp",
    "small",
    "span",
    "strike",
    "strong",
    "sub",
    "sup",
    "table",
    "td",
    "th",
    "title",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
];

/// Qt's `mightBeRichText`: a known tag in the first line.
pub fn might_be_rich(text: &str) -> bool {
    let first = text.lines().next().unwrap_or_default();
    let mut rest = first;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        let tag = rest.trim_start_matches('/');
        let name: String = tag
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '!')
            .collect::<String>()
            .to_ascii_lowercase();
        if name.starts_with('!') {
            return true;
        }
        let after = tag[name.len()..].chars().next();
        if TAGS.contains(&name.as_str()) && matches!(after, Some('>' | ' ' | '/')) {
            return true;
        }
    }
    false
}

/// The text an item of `format` (`AutoText`, `RichText`, ...) shows, or `None` when it
/// shows `text` as it is.
pub fn styled(text: &str, format: &str) -> Option<Styled> {
    match format {
        "RichText" | "StyledText" => Some(parse_html(text)),
        "MarkdownText" => Some(parse_markdown(text)),
        "AutoText" if might_be_rich(text) => Some(parse_html(text)),
        _ => None,
    }
}

struct Builder {
    out: Styled,
    stack: Vec<(String, SpanStyle)>,
}

impl Builder {
    fn style(&self) -> SpanStyle {
        self.stack
            .iter()
            .fold(SpanStyle::default(), |style, (_, over)| style.merged(over))
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let start = self.out.text.len();
        self.out.text.push_str(text);
        let style = self.style();
        if style.is_plain() {
            return;
        }
        let end = self.out.text.len();
        match self.out.spans.last_mut() {
            Some(last) if last.range.end == start && last.style == style => last.range.end = end,
            _ => self.out.spans.push(Span {
                range: start..end,
                style,
            }),
        }
    }

    fn line_break(&mut self) {
        if self.out.text.ends_with(' ') {
            self.out.text.pop();
            let len = self.out.text.len();
            for span in &mut self.out.spans {
                span.range.end = span.range.end.min(len);
            }
        }
        self.out.text.push('\n');
    }

    fn close(&mut self, name: &str) {
        if let Some(at) = self.stack.iter().rposition(|(open, _)| open == name) {
            self.stack.truncate(at);
        }
    }
}

/// The HTML subset Qt draws: `b`, `strong`, `i`, `em`, `u`, `s`, `strike`, `del`, `a`,
/// `font color`, `span style`, headings, `br` and `p`, with entities and runs of
/// whitespace shown as one space.
pub fn parse_html(source: &str) -> Styled {
    let mut b = Builder {
        out: Styled::default(),
        stack: Vec::new(),
    };
    let mut rest = source;
    while !rest.is_empty() {
        if let Some(tag_body) = rest.strip_prefix('<') {
            let Some(end) = tag_body.find('>') else {
                b.push_text(&decode(rest));
                break;
            };
            let tag = &tag_body[..end];
            rest = &tag_body[end + 1..];
            if tag.starts_with('!') {
                continue;
            }
            let closing = tag.starts_with('/');
            let tag = tag.trim_start_matches('/').trim_end_matches('/');
            let (name, attrs) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
            let name = name.to_ascii_lowercase();
            if closing {
                b.close(&name);
                if matches!(
                    name.as_str(),
                    "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                ) && !b.out.text.is_empty()
                {
                    b.line_break();
                }
                continue;
            }
            match name.as_str() {
                "br" => {
                    b.line_break();
                    continue;
                }
                "p" | "div" if !b.out.text.is_empty() && !b.out.text.ends_with('\n') => {
                    b.line_break();
                }
                _ => {}
            }
            let style = match name.as_str() {
                "b" | "strong" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "th" => SpanStyle {
                    bold: Some(true),
                    ..SpanStyle::default()
                },
                "i" | "em" | "var" | "cite" => SpanStyle {
                    italic: Some(true),
                    ..SpanStyle::default()
                },
                "u" => SpanStyle {
                    underline: Some(true),
                    ..SpanStyle::default()
                },
                "s" | "strike" | "del" => SpanStyle {
                    strike: Some(true),
                    ..SpanStyle::default()
                },
                "a" => SpanStyle {
                    underline: Some(true),
                    color: Some(Rgba::rgb(0x0000ff)),
                    ..SpanStyle::default()
                },
                "font" => SpanStyle {
                    color: attribute(attrs, "color").and_then(|c| parse_color(&c)),
                    ..SpanStyle::default()
                },
                _ => SpanStyle::default(),
            };
            let style = style.merged(&css(attribute(attrs, "style").as_deref()));
            if !matches!(name.as_str(), "img" | "hr" | "meta") {
                b.stack.push((name, style));
            }
            continue;
        }
        let end = rest.find('<').unwrap_or(rest.len());
        let chunk = decode(&rest[..end]);
        rest = &rest[end..];
        let mut text = String::new();
        for c in chunk.chars() {
            if c.is_whitespace() && c != '\u{a0}' {
                let last = text.chars().last().or_else(|| b.out.text.chars().last());
                if !matches!(last, None | Some(' ' | '\n')) {
                    text.push(' ');
                }
            } else {
                text.push(c);
            }
        }
        b.push_text(&text);
    }
    while b.out.text.ends_with(['\n', ' ']) {
        b.out.text.pop();
    }
    let len = b.out.text.len();
    b.out.spans.retain_mut(|span| {
        span.range.end = span.range.end.min(len);
        span.range.start < span.range.end
    });
    b.out
}

/// The value of `name="..."` (or `'...'`, or bare) in a tag's attributes.
fn attribute(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let mut search = 0;
    while let Some(found) = lower[search..].find(name) {
        let at = search + found;
        search = at + name.len();
        let before_ok = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = attrs[search..].trim_start();
        let Some(rest) = rest.strip_prefix('=').filter(|_| before_ok) else {
            continue;
        };
        let rest = rest.trim_start();
        return Some(match rest.chars().next() {
            Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or_default().into(),
            _ => rest.split_whitespace().next().unwrap_or_default().into(),
        });
    }
    None
}

/// The parts of a `style` attribute Qt applies to text runs.
fn css(style: Option<&str>) -> SpanStyle {
    let mut out = SpanStyle::default();
    for decl in style.unwrap_or_default().split(';') {
        let Some((key, value)) = decl.split_once(':') else {
            continue;
        };
        let value = value.trim().to_ascii_lowercase();
        match key.trim().to_ascii_lowercase().as_str() {
            "color" => out.color = parse_color(&value),
            "font-weight" => {
                out.bold = Some(
                    value == "bold"
                        || value == "bolder"
                        || value.parse::<u32>().is_ok_and(|w| w >= 600),
                )
            }
            "font-style" => out.italic = Some(value == "italic" || value == "oblique"),
            "text-decoration" => {
                out.underline = Some(value.contains("underline"));
                out.strike = Some(value.contains("line-through"));
            }
            _ => {}
        }
    }
    out
}

/// `&amp;`, `&lt;`, `&#65;` and friends.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest[1..]
            .find(';')
            .filter(|end| *end <= 10)
            .map(|end| &rest[1..1 + end]);
        let decoded = entity.and_then(|name| match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ => {
                let number = name.strip_prefix('#')?;
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                char::from_u32(code)
            }
        });
        match (entity, decoded) {
            (Some(name), Some(c)) => {
                out.push(c);
                rest = &rest[name.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Inline Markdown: `**bold**`, `*italic*`, `_italic_`, `~~struck~~`, `` `code` ``, and
/// paragraphs separated by blank lines.
pub fn parse_markdown(source: &str) -> Styled {
    let mut b = Builder {
        out: Styled::default(),
        stack: Vec::new(),
    };
    let paragraphs: Vec<String> = source
        .split("\n\n")
        .map(|p| {
            p.lines()
                .map(|line| line.trim_start_matches('#').trim())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|p| !p.is_empty())
        .collect();
    for (i, paragraph) in paragraphs.iter().enumerate() {
        if i > 0 {
            b.line_break();
        }
        let mut rest = paragraph.as_str();
        let mut text = String::new();
        while let Some(c) = rest.chars().next() {
            let marker = ["**", "__", "~~", "*", "_", "`"]
                .into_iter()
                .find(|m| rest.starts_with(m));
            if let Some(marker) = marker {
                let name = format!("md{marker}");
                let open = b.stack.iter().any(|(n, _)| *n == name);
                // Only a marker that is closed later opens a span.
                if open || rest[marker.len()..].contains(marker) {
                    b.push_text(&std::mem::take(&mut text));
                    if open {
                        b.close(&name);
                    } else {
                        let style = match marker {
                            "**" | "__" => SpanStyle {
                                bold: Some(true),
                                ..SpanStyle::default()
                            },
                            "~~" => SpanStyle {
                                strike: Some(true),
                                ..SpanStyle::default()
                            },
                            "`" => SpanStyle::default(),
                            _ => SpanStyle {
                                italic: Some(true),
                                ..SpanStyle::default()
                            },
                        };
                        b.stack.push((name, style));
                    }
                    rest = &rest[marker.len()..];
                    continue;
                }
            }
            text.push(c);
            rest = &rest[c.len_utf8()..];
        }
        b.push_text(&text);
        b.stack.clear();
    }
    b.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold() -> SpanStyle {
        SpanStyle {
            bold: Some(true),
            ..SpanStyle::default()
        }
    }

    #[test]
    fn guesses_rich_text_like_qt() {
        assert!(might_be_rich("<b>Hi</b> there"));
        assert!(might_be_rich("Hi <b>there</b>"));
        assert!(might_be_rich("<font color=\"red\">x</font>"));
        assert!(!might_be_rich("a &amp; b"));
        assert!(!might_be_rich("1 < 2 > 0"));
        assert!(!might_be_rich("<notatag>"));
        assert!(!might_be_rich("plain\n<b>second line</b>"));
    }

    #[test]
    fn reads_tags_into_spans() {
        let styled =
            parse_html("Hi <b>bold <i>both</i></b> &amp; <font color='#ff0000'>red</font>");
        assert_eq!(styled.text, "Hi bold both & red");
        assert_eq!(styled.spans.len(), 3);
        assert_eq!(&styled.text[styled.spans[0].range.clone()], "bold ");
        assert_eq!(styled.spans[0].style, bold());
        assert_eq!(&styled.text[styled.spans[1].range.clone()], "both");
        assert_eq!(styled.spans[1].style.italic, Some(true));
        assert_eq!(styled.spans[1].style.bold, Some(true));
        assert_eq!(styled.spans[2].style.color, Some(Rgba::rgb(0xff0000)));
    }

    #[test]
    fn collapses_whitespace_and_breaks_lines() {
        let styled = parse_html("<p>one\n   two</p><p>three<br>four</p>");
        assert_eq!(styled.text, "one two\nthree\nfour");
        assert!(styled.spans.is_empty());
    }

    #[test]
    fn reads_span_styles_and_named_colors() {
        let styled = parse_html(
            "<span style=\"color: blue; font-weight: 700; text-decoration: underline\">x</span><s>y</s>",
        );
        assert_eq!(styled.text, "xy");
        let style = &styled.spans[0].style;
        assert_eq!(style.color, Some(Rgba::rgb(0x0000ff)));
        assert_eq!(style.bold, Some(true));
        assert_eq!(style.underline, Some(true));
        assert_eq!(styled.spans[1].style.strike, Some(true));
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(
            decode("&lt;a&gt; &#65;&#x42; &bogus; & x"),
            "<a> AB &bogus; & x"
        );
    }

    #[test]
    fn auto_text_only_styles_rich_text() {
        assert_eq!(styled("a &amp; b", "AutoText"), None);
        assert_eq!(styled("<b>a</b>", "PlainText"), None);
        assert_eq!(styled("<b>a</b>", "AutoText").unwrap().text, "a");
        assert_eq!(styled("a &amp; b", "RichText").unwrap().text, "a & b");
    }

    #[test]
    fn reads_markdown() {
        let styled = parse_markdown("# Title\n\nSome **bold** and *it* ~~x~~ 2*3");
        assert_eq!(styled.text, "Title\nSome bold and it x 2*3");
        let pieces: Vec<&str> = styled
            .spans
            .iter()
            .map(|span| &styled.text[span.range.clone()])
            .collect();
        assert_eq!(pieces, ["bold", "it", "x"]);
    }
}

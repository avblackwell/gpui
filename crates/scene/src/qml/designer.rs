//! Qt Design Studio's trailing Designer block, where editor-only data lives:
//!
//! ```text
//! /*##^##
//! Designer {
//!     D{i:0;autoSize:true;height:480;width:640}D{i:2;locked:true}
//! }
//! ##^##*/
//! ```
//!
//! Each `D{i:N;...}` entry belongs to the Nth item in depth-first order, the root being 0.
//! The editor reads and writes `locked:true`, `invisible:true`, annotations (`customId`,
//! `annotation`, and on the root `globalAnnotation` and `globalAnnotationStatus`), and
//! keeps every other key and entry as it was.

use std::collections::BTreeMap;

use crate::annotation::{comments_from_string, comments_to_string, ReviewStatus};
use crate::{Annotation, EditorFlags, FileAnnotation};

const OPEN: &str = "/*##^##";
const CLOSE: &str = "##^##*/";

/// Keys the editor owns. Everything else in an entry is kept as it was.
const MANAGED: [&str; 6] = [
    "locked",
    "invisible",
    "customId",
    "annotation",
    "globalAnnotation",
    "globalAnnotationStatus",
];

/// The entries of the block in `footer`: index to its `key:value` pairs, values raw.
type Entries = BTreeMap<usize, Vec<(String, String)>>;

/// The editor data the Designer block holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesignerData {
    pub flags: BTreeMap<usize, EditorFlags>,
    pub annotations: BTreeMap<usize, Annotation>,
    pub file: FileAnnotation,
}

/// Splits `text` at `sep` outside double-quoted strings.
fn split_outside_quotes(text: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut quoted, mut escaped) = (0, false, false);
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && quoted {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == sep && !quoted {
            parts.push(&text[start..i]);
            start = i + c.len_utf8();
        }
    }
    parts.push(&text[start..]);
    parts
}

/// The end of the entry body starting at `text`: the first `}` outside quotes.
fn entry_end(text: &str) -> Option<usize> {
    let (mut quoted, mut escaped) = (false, false);
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && quoted {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == '}' && !quoted {
            return Some(i);
        }
    }
    None
}

/// A string value as written in the block.
fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    // A comment end inside the text would end the block.
    out.replace("*/", "*\\/")
}

/// A value read from the block: quoted strings unescaped, anything else as written.
fn unquote(raw: &str) -> String {
    let raw = raw.trim();
    let Some(inner) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else {
        return raw.to_string();
    };
    let inner = inner.replace("*\\/", "*/");
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Where the block sits in `footer`, and its entries.
fn parse(footer: &str) -> Option<(std::ops::Range<usize>, Entries)> {
    let start = footer.find(OPEN)?;
    let end = footer[start..].find(CLOSE)? + start + CLOSE.len();
    let body = &footer[start..end];
    let mut entries = Entries::new();
    let mut rest = body;
    while let Some(at) = rest.find("D{") {
        let after = &rest[at + 2..];
        let Some(close) = entry_end(after) else { break };
        let mut index = None;
        let mut pairs = Vec::new();
        for part in split_outside_quotes(&after[..close], ';') {
            let Some((k, v)) = part.split_once(':') else {
                continue;
            };
            if k.trim() == "i" {
                index = v.trim().parse().ok();
            } else {
                pairs.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        if let Some(i) = index {
            entries.entry(i).or_default().extend(pairs);
        }
        rest = &after[close + 1..];
    }
    Some((start..end, entries))
}

/// The editor data in `footer`.
pub fn read(footer: &str) -> DesignerData {
    let mut data = DesignerData::default();
    let Some((_, entries)) = parse(footer) else {
        return data;
    };
    for (i, pairs) in entries {
        let get = |key: &str| {
            pairs
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| unquote(v))
        };
        let has = |key: &str| get(key).as_deref() == Some("true");
        let flags = EditorFlags {
            locked: has("locked"),
            hidden: has("invisible"),
        };
        if flags != EditorFlags::default() {
            data.flags.insert(i, flags);
        }
        let annotation = Annotation {
            name: get("customId").unwrap_or_default(),
            comments: get("annotation")
                .map(|a| comments_from_string(&a))
                .unwrap_or_default(),
        };
        if !annotation.is_empty() {
            data.annotations.insert(i, annotation);
        }
        if i == 0 {
            if let Some(global) = get("globalAnnotation") {
                data.file.comments = comments_from_string(&global);
            }
            data.file.status = get("globalAnnotationStatus")
                .and_then(|s| s.trim().parse().ok())
                .and_then(ReviewStatus::from_code);
        }
    }
    data
}

/// `footer` with its Designer block holding `data`. The footer is kept as it is when it
/// already holds that data.
pub fn write(footer: &str, data: &DesignerData) -> String {
    if read(footer) == *data {
        return footer.to_string();
    }
    let (range, mut entries) =
        parse(footer).unwrap_or((footer.len()..footer.len(), Entries::new()));
    for pairs in entries.values_mut() {
        pairs.retain(|(k, _)| !MANAGED.contains(&k.as_str()));
    }
    let mut changed = std::collections::BTreeSet::new();
    for (i, f) in &data.flags {
        let pairs = entries.entry(*i).or_default();
        if f.locked {
            pairs.push(("locked".into(), "true".into()));
        }
        if f.hidden {
            pairs.push(("invisible".into(), "true".into()));
        }
        changed.insert(*i);
    }
    for (i, a) in &data.annotations {
        let pairs = entries.entry(*i).or_default();
        if !a.name.trim().is_empty() {
            pairs.push(("customId".into(), quote(a.name.trim())));
        }
        if !a.comments.is_empty() {
            pairs.push(("annotation".into(), quote(&comments_to_string(&a.comments))));
        }
        changed.insert(*i);
    }
    if !data.file.comments.is_empty() {
        let pairs = entries.entry(0).or_default();
        pairs.push((
            "globalAnnotation".into(),
            quote(&comments_to_string(&data.file.comments)),
        ));
    }
    if let Some(status) = data.file.status {
        let pairs = entries.entry(0).or_default();
        pairs.push((
            "globalAnnotationStatus".into(),
            quote(&status.code().to_string()),
        ));
    }
    // Qt Design Studio writes keys in alphabetical order.
    for pairs in entries.values_mut() {
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
    }
    entries.retain(|_, pairs| !pairs.is_empty());
    let block = if entries.is_empty() {
        String::new()
    } else {
        let list: String = entries
            .iter()
            .map(|(i, pairs)| {
                let mut s = format!("D{{i:{i}");
                for (k, v) in pairs {
                    s.push_str(&format!(";{k}:{v}"));
                }
                s.push('}');
                s
            })
            .collect();
        format!("{OPEN}\nDesigner {{\n    {list}\n}}\n{CLOSE}")
    };
    let mut out = String::new();
    let before = &footer[..range.start];
    out.push_str(before);
    if !block.is_empty() && !before.ends_with("\n\n") {
        // A blank line between the root's closing brace and the block.
        if !before.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
    }
    out.push_str(&block);
    let after = &footer[range.end..];
    if block.is_empty() {
        out.push_str(after.trim_start_matches('\n'));
        if !out.ends_with('\n') {
            out.push('\n');
        }
        // Drop blank lines left where the block was.
        while out.ends_with("\n\n") {
            out.pop();
        }
    } else {
        out.push_str(if after.is_empty() { "\n" } else { after });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOOTER: &str = "\n\n/*##^##\nDesigner {\n    D{i:0;autoSize:true;height:480;width:640}D{i:2;locked:true}\n}\n##^##*/\n";

    fn read_flags(footer: &str) -> BTreeMap<usize, EditorFlags> {
        read(footer).flags
    }

    fn write_flags(footer: &str, flags: &BTreeMap<usize, EditorFlags>) -> String {
        let mut data = read(footer);
        data.flags = flags.clone();
        write(footer, &data)
    }

    #[test]
    fn annotations_round_trip_with_awkward_text() {
        let mut data = DesignerData::default();
        data.annotations.insert(
            2,
            Annotation {
                name: "Primary \"button\"".into(),
                comments: vec![crate::Comment {
                    title: "Note; with } braces".into(),
                    author: "Alex".into(),
                    text: "line one\nline */ two \\ end".into(),
                    timestamp: 42,
                }],
            },
        );
        data.file.comments = vec![crate::Comment {
            title: "File".into(),
            ..Default::default()
        }];
        data.file.status = Some(ReviewStatus::InReview);
        let out = write(FOOTER, &data_with_flags(&data));
        assert!(out.contains("globalAnnotationStatus:\"1\""), "{out}");
        assert!(!out[..out.len() - CLOSE.len() - 1].contains("*/"), "{out}");
        assert_eq!(read(&out), data_with_flags(&data));
        // Unchanged data keeps the text.
        assert_eq!(write(&out, &read(&out)), out);
        // Removing them leaves the other keys.
        let mut cleared = read(&out);
        cleared.annotations.clear();
        cleared.file = FileAnnotation::default();
        let out = write(&out, &cleared);
        assert!(
            out.contains("D{i:0;autoSize:true;height:480;width:640}D{i:2;locked:true}"),
            "{out}"
        );
    }

    fn data_with_flags(data: &DesignerData) -> DesignerData {
        let mut data = data.clone();
        data.flags = read(FOOTER).flags;
        data
    }

    #[test]
    fn reads_and_writes_flags_keeping_other_keys() {
        let flags = read_flags(FOOTER);
        assert_eq!(flags.len(), 1);
        assert!(flags[&2].locked);
        assert_eq!(write_flags(FOOTER, &flags), FOOTER);

        let mut more = flags.clone();
        more.insert(
            1,
            EditorFlags {
                locked: false,
                hidden: true,
            },
        );
        let out = write_flags(FOOTER, &more);
        assert!(
            out.contains(
                "D{i:0;autoSize:true;height:480;width:640}D{i:1;invisible:true}D{i:2;locked:true}"
            ),
            "{out}"
        );
        assert_eq!(read_flags(&out), more);

        // No flags left: the block keeps only the other keys.
        let out = write_flags(FOOTER, &BTreeMap::new());
        assert!(out.contains("D{i:0;autoSize:true") && !out.contains("locked"));

        // A plain footer gains a block, and loses it again.
        let added = write_flags("\n", &flags);
        assert!(
            added.starts_with("\n\n/*##^##") && added.ends_with("##^##*/\n"),
            "{added:?}"
        );
        assert_eq!(write_flags(&added, &BTreeMap::new()), "\n");
    }
}

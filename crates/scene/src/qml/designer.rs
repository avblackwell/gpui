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
//! The editor reads and writes `locked:true` and `invisible:true`, and keeps every other
//! key and entry as it was.

use std::collections::BTreeMap;

use crate::EditorFlags;

const OPEN: &str = "/*##^##";
const CLOSE: &str = "##^##*/";

/// The entries of the block in `footer`: index to its other `key:value` pairs, in order.
type Entries = BTreeMap<usize, Vec<(String, String)>>;

/// Where the block sits in `footer`, and its entries.
fn parse(footer: &str) -> Option<(std::ops::Range<usize>, Entries)> {
    let start = footer.find(OPEN)?;
    let end = footer[start..].find(CLOSE)? + start + CLOSE.len();
    let body = &footer[start..end];
    let mut entries = Entries::new();
    let mut rest = body;
    while let Some(at) = rest.find("D{") {
        let after = &rest[at + 2..];
        let Some(close) = after.find('}') else { break };
        let mut index = None;
        let mut pairs = Vec::new();
        for part in after[..close].split(';') {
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

/// The flags each item index has in `footer`.
pub fn read_flags(footer: &str) -> BTreeMap<usize, EditorFlags> {
    let Some((_, entries)) = parse(footer) else {
        return BTreeMap::new();
    };
    entries
        .into_iter()
        .filter_map(|(i, pairs)| {
            let has = |key: &str| pairs.iter().any(|(k, v)| k == key && v == "true");
            let flags = EditorFlags {
                locked: has("locked"),
                hidden: has("invisible"),
            };
            (flags != EditorFlags::default()).then_some((i, flags))
        })
        .collect()
}

/// `footer` with its Designer block holding `flags` (by item index). The footer is kept
/// as it is when the flags are the ones it already holds.
pub fn write_flags(footer: &str, flags: &BTreeMap<usize, EditorFlags>) -> String {
    if read_flags(footer) == *flags {
        return footer.to_string();
    }
    let (range, mut entries) =
        parse(footer).unwrap_or((footer.len()..footer.len(), Entries::new()));
    for pairs in entries.values_mut() {
        pairs.retain(|(k, _)| k != "locked" && k != "invisible");
    }
    for (i, f) in flags {
        let pairs = entries.entry(*i).or_default();
        if f.locked {
            pairs.push(("locked".into(), "true".into()));
        }
        if f.hidden {
            pairs.push(("invisible".into(), "true".into()));
        }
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

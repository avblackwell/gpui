//! Checks a `.ui.qml` file against the rules Qt sets for UI files, which must stay
//! declarative so the visual editor can own them: no JavaScript functions or blocks, no
//! signal handlers, no `.js` imports, and states only on the root item.

use super::highlight::{self, Kind};

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// 0-based.
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// Whether `path` names a UI file, which these rules apply to.
pub fn is_ui_file(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".ui.qml"))
}

pub fn check(text: &str) -> Vec<Issue> {
    let tokens = highlight::tokens(text);
    let code: Vec<_> = tokens.iter().filter(|t| t.kind.is_code()).collect();
    let at = |i: usize| code.get(i).map(|t| &text[t.range.clone()]);
    let mut issues = Vec::new();
    let mut issue = |offset: usize, message: String| {
        let line = text[..offset].matches('\n').count();
        let line_start = text[..offset].rfind('\n').map_or(0, |n| n + 1);
        issues.push(Issue {
            line,
            column: text[line_start..offset].chars().count(),
            message,
        });
    };
    let mut depth = 0usize;
    for (i, t) in code.iter().enumerate() {
        let word = &text[t.range.clone()];
        match t.kind {
            Kind::Punctuation if word == "{" => depth += 1,
            Kind::Punctuation if word == "}" => depth = depth.saturating_sub(1),
            Kind::Keyword if word == "function" => issue(
                t.range.start,
                "Functions are not supported in UI files. Move them to a .qml file that uses this one.".into(),
            ),
            Kind::Keyword if word == "import" => {
                if let Some(next) = tokens.iter().find(|n| n.range.start >= t.range.end) {
                    let target = &text[next.range.clone()];
                    if next.kind == Kind::String && target.trim_matches(['"', '\'']).ends_with(".js") {
                        issue(t.range.start, "JavaScript imports are not supported in UI files.".into());
                    }
                }
            }
            Kind::Property => {
                let handler = word.len() > 2
                    && word.starts_with("on")
                    && word[2..].starts_with(|c: char| c.is_ascii_uppercase());
                if handler {
                    issue(
                        t.range.start,
                        format!("Signal handlers such as {word} are not supported in UI files. Use a Connections object in the .qml file instead."),
                    );
                } else if at(i + 1) == Some(":") && at(i + 2) == Some("{") {
                    issue(
                        t.range.start,
                        format!("The JavaScript block bound to {word} is not supported in UI files. Use a plain expression."),
                    );
                } else if word == "states" && depth > 1 {
                    issue(t.range.start, "States are only supported on the root item of a UI file.".into());
                }
            }
            _ => {}
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_ui_files_cannot_hold() {
        let text = "import \"logic.js\" as Logic\nItem {\n    width: { return 4 }\n    function f() {}\n    MouseArea {\n        onClicked: f()\n        states: []\n    }\n    states: []\n    // onPressed: ignored\n}\n";
        let issues = check(text);
        let lines: Vec<usize> = issues.iter().map(|i| i.line).collect();
        assert_eq!(lines, vec![0, 2, 3, 5, 6], "{issues:?}");
        assert!(check("Item {\n    width: 10\n    Text { text: qsTr(\"Hi\") }\n}").is_empty());
        assert!(is_ui_file(std::path::Path::new("/a/Screen01.ui.qml")));
        assert!(!is_ui_file(std::path::Path::new("/a/App.qml")));
    }
}

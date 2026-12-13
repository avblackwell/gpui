//! The text of the code editor and every edit on it, free of GPUI so it is tested
//! directly: cursor and selection movement over lines, typing with auto-indent, undo,
//! indenting, comments, find and replace, and reformatting.

use std::ops::Range;
use std::time::{Duration, Instant};

use unicode_segmentation::UnicodeSegmentation;

pub const INDENT: &str = "    ";
/// Typing within this long of the previous edit is undone together.
const TYPING_GROUP: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Buffer {
    text: String,
    /// Byte offsets; `start <= end`.
    selection: Range<usize>,
    /// The cursor is at `start` rather than `end`.
    reversed: bool,
    /// The column up and down try to keep, in characters.
    goal_column: Option<usize>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: Option<Instant>,
    /// Bumped on every change of the text.
    version: u64,
}

impl Buffer {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    /// Replaces all text from outside, keeping the cursor near where it was and dropping
    /// the undo history.
    pub fn set_text(&mut self, text: impl Into<String>) {
        let text = text.into();
        if text == self.text {
            return;
        }
        let (line, column) = self.line_col(self.cursor());
        self.text = text;
        let at = self.offset_at(line, column);
        self.selection = at..at;
        self.reversed = false;
        self.undo.clear();
        self.redo.clear();
        self.last_edit = None;
        self.version += 1;
    }

    // Lines.

    pub fn line_count(&self) -> usize {
        self.text.split('\n').count()
    }

    /// Byte offset where line `line` (0-based) starts.
    pub fn line_start(&self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        self.text
            .match_indices('\n')
            .nth(line - 1)
            .map_or(self.text.len(), |(i, _)| i + 1)
    }

    pub fn line_end(&self, line: usize) -> usize {
        let start = self.line_start(line);
        self.text[start..]
            .find('\n')
            .map_or(self.text.len(), |i| start + i)
    }

    pub fn line(&self, line: usize) -> &str {
        &self.text[self.line_start(line)..self.line_end(line)]
    }

    /// 0-based line and character column of `offset`.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.text.len());
        let before = &self.text[..offset];
        let line = before.matches('\n').count();
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        (line, self.text[start..offset].chars().count())
    }

    /// The offset at `line` and character `column`, clamped to the line.
    pub fn offset_at(&self, line: usize, column: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        let start = self.line_start(line);
        let text = self.line(line);
        start
            + text
                .char_indices()
                .nth(column)
                .map_or(text.len(), |(i, _)| i)
    }

    // Selection.

    pub fn move_to(&mut self, offset: usize, select: bool) {
        let offset = offset.min(self.text.len());
        if select {
            let anchor = if self.reversed {
                self.selection.end
            } else {
                self.selection.start
            };
            self.reversed = offset < anchor;
            self.selection = offset.min(anchor)..offset.max(anchor);
        } else {
            self.selection = offset..offset;
            self.reversed = false;
        }
    }

    pub fn select_range(&mut self, range: Range<usize>) {
        self.selection = range.start.min(self.text.len())..range.end.min(self.text.len());
        self.reversed = false;
        self.goal_column = None;
    }

    pub fn select_all(&mut self) {
        self.select_range(0..self.text.len());
    }

    pub fn left(&mut self, select: bool) {
        self.goal_column = None;
        if !select && !self.selection.is_empty() {
            let start = self.selection.start;
            return self.move_to(start, false);
        }
        let to = self.previous_boundary(self.cursor());
        self.move_to(to, select);
    }

    pub fn right(&mut self, select: bool) {
        self.goal_column = None;
        if !select && !self.selection.is_empty() {
            let end = self.selection.end;
            return self.move_to(end, false);
        }
        let to = self.next_boundary(self.cursor());
        self.move_to(to, select);
    }

    pub fn word_left(&mut self, select: bool) {
        self.goal_column = None;
        let to = self.previous_word(self.cursor());
        self.move_to(to, select);
    }

    pub fn word_right(&mut self, select: bool) {
        self.goal_column = None;
        let to = self.next_word(self.cursor());
        self.move_to(to, select);
    }

    pub fn up(&mut self, select: bool) {
        self.vertical(-1, select);
    }

    pub fn down(&mut self, select: bool) {
        self.vertical(1, select);
    }

    pub fn page(&mut self, lines: isize, select: bool) {
        self.vertical(lines, select);
    }

    fn vertical(&mut self, delta: isize, select: bool) {
        let (line, column) = self.line_col(self.cursor());
        let goal = *self.goal_column.get_or_insert(column);
        let target = line as isize + delta;
        let to = if target < 0 {
            0
        } else if target as usize >= self.line_count() {
            self.text.len()
        } else {
            self.offset_at(target as usize, goal)
        };
        self.move_to(to, select);
        self.goal_column = Some(goal);
    }

    /// To the first non-blank character of the line, or to the line start if already there.
    pub fn home(&mut self, select: bool) {
        self.goal_column = None;
        let (line, _) = self.line_col(self.cursor());
        let start = self.line_start(line);
        let text = self.line(line);
        let first = start + (text.len() - text.trim_start().len());
        let to = if self.cursor() == first { start } else { first };
        self.move_to(to, select);
    }

    pub fn end(&mut self, select: bool) {
        self.goal_column = None;
        let (line, _) = self.line_col(self.cursor());
        let to = self.line_end(line);
        self.move_to(to, select);
    }

    pub fn doc_start(&mut self, select: bool) {
        self.move_to(0, select);
    }

    pub fn doc_end(&mut self, select: bool) {
        let len = self.text.len();
        self.move_to(len, select);
    }

    /// The word at `offset`, as a byte range, for double-click.
    pub fn word_at(&self, offset: usize) -> Range<usize> {
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let start = self.text[..offset]
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_word(*c))
            .last()
            .map_or(offset, |(i, _)| i);
        let end = self.text[offset..]
            .char_indices()
            .find(|(_, c)| !is_word(*c))
            .map_or(self.text.len(), |(i, _)| offset + i);
        start..end
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection.clone()]
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.text[..offset]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.text[offset..]
            .grapheme_indices(true)
            .nth(1)
            .map_or(self.text.len(), |(i, _)| offset + i)
    }

    fn previous_word(&self, offset: usize) -> usize {
        let before = &self.text[..offset];
        let trimmed = before.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_');
        trimmed
            .char_indices()
            .rev()
            .find(|(_, c)| !c.is_alphanumeric() && *c != '_')
            .map_or(0, |(i, c)| i + c.len_utf8())
    }

    fn next_word(&self, offset: usize) -> usize {
        let after = &self.text[offset..];
        let skip = after.len()
            - after
                .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '_')
                .len();
        let rest = &after[skip..];
        offset
            + skip
            + rest
                .char_indices()
                .find(|(_, c)| !c.is_alphanumeric() && *c != '_')
                .map_or(rest.len(), |(i, _)| i)
    }

    // Editing.

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            selection: self.selection.clone(),
        }
    }

    /// Records the state before an edit. Typing in quick succession is one undo step.
    fn begin_edit(&mut self, group: bool) {
        let now = Instant::now();
        let grouped = group
            && self
                .last_edit
                .is_some_and(|last| now.duration_since(last) < TYPING_GROUP);
        if !grouped {
            self.undo.push(self.snapshot());
        }
        self.redo.clear();
        self.last_edit = group.then_some(now);
        self.goal_column = None;
        self.version += 1;
    }

    /// Replaces `range` with `text` and puts the cursor after it.
    pub fn replace(&mut self, range: Range<usize>, text: &str, group: bool) {
        self.begin_edit(group);
        let range = range.start.min(self.text.len())..range.end.min(self.text.len());
        self.text.replace_range(range.clone(), text);
        let at = range.start + text.len();
        self.selection = at..at;
        self.reversed = false;
    }

    /// Types `text` over the selection. A newline keeps the line's indentation, and adds a
    /// level after an opening bracket; a closing brace typed on a blank line dedents.
    pub fn type_text(&mut self, text: &str) {
        let range = self.selection();
        if text == "\n" {
            let (line, _) = self.line_col(range.start);
            let line_text = &self.text[self.line_start(line)..range.start];
            let mut indent: String = line_text
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            // On a blank line, indent like the code above it.
            if self.line(line).trim().is_empty() {
                if let Some(above) = (0..line)
                    .rev()
                    .map(|l| self.line(l))
                    .find(|l| !l.trim().is_empty())
                {
                    indent = above
                        .chars()
                        .take_while(|c| *c == ' ' || *c == '\t')
                        .collect();
                    if above.trim_end().ends_with(['{', '[', '(']) {
                        indent.push_str(INDENT);
                    }
                }
            }
            let opens = line_text.trim_end().ends_with(['{', '[', '(']);
            let closes_next = self.text[range.end..]
                .trim_start_matches([' ', '\t'])
                .starts_with(['}', ']', ')']);
            let mut insert = format!("\n{indent}");
            if opens {
                insert.push_str(INDENT);
                if closes_next {
                    let cursor = range.start + insert.len();
                    insert.push('\n');
                    insert.push_str(&indent);
                    self.replace(range, &insert, false);
                    self.selection = cursor..cursor;
                    return;
                }
            }
            return self.replace(range, &insert, false);
        }
        if text == "}" || text == "]" {
            let (line, _) = self.line_col(range.start);
            let start = self.line_start(line);
            let before = &self.text[start..range.start];
            if !before.is_empty() && before.trim().is_empty() && range.is_empty() {
                let keep = before.len().saturating_sub(INDENT.len());
                let new_line = format!("{}{text}", &before[..keep]);
                return self.replace(start..range.start, &new_line, true);
            }
        }
        self.replace(range, text, true);
    }

    pub fn backspace(&mut self) {
        let range = self.selection();
        if !range.is_empty() {
            return self.replace(range, "", true);
        }
        let cursor = range.start;
        if cursor == 0 {
            return;
        }
        // In leading spaces, remove back to the previous indent stop.
        let (line, column) = self.line_col(cursor);
        let start = self.line_start(line);
        let before = &self.text[start..cursor];
        if !before.is_empty() && before.chars().all(|c| c == ' ') {
            let remove = match column % INDENT.len() {
                0 => INDENT.len(),
                n => n,
            };
            return self.replace(cursor - remove..cursor, "", true);
        }
        let from = self.previous_boundary(cursor);
        self.replace(from..cursor, "", true);
    }

    pub fn delete(&mut self) {
        let range = self.selection();
        if !range.is_empty() {
            return self.replace(range, "", true);
        }
        let to = self.next_boundary(range.start);
        if to > range.start {
            self.replace(range.start..to, "", true);
        }
    }

    pub fn delete_word_left(&mut self) {
        let range = self.selection();
        let from = if range.is_empty() {
            self.previous_word(range.start)
        } else {
            range.start
        };
        self.replace(from..range.end, "", false);
    }

    /// The lines the selection touches, as a range of line numbers.
    fn selected_lines(&self) -> Range<usize> {
        let (first, _) = self.line_col(self.selection.start);
        let (mut last, col) = self.line_col(self.selection.end);
        if last > first && col == 0 {
            last -= 1;
        }
        first..last + 1
    }

    /// Rewrites whole lines with `f`, keeping the selection over the same lines.
    fn edit_lines(&mut self, f: impl Fn(&str) -> String) {
        let lines = self.selected_lines();
        let start = self.line_start(lines.start);
        let end = self.line_end(lines.end - 1);
        let new: Vec<String> = self.text[start..end].split('\n').map(&f).collect();
        let new = new.join("\n");
        let was_empty = self.selection.is_empty();
        let (cursor_line, cursor_col) = self.line_col(self.cursor());
        let old_len = self.line(cursor_line).chars().count();
        self.replace(start..end, &new, false);
        if was_empty {
            let new_len = self.line(cursor_line).chars().count();
            let col = (cursor_col + new_len).saturating_sub(old_len);
            let at = self.offset_at(cursor_line, col);
            self.selection = at..at;
        } else {
            self.selection = start..start + new.len();
        }
    }

    pub fn indent(&mut self) {
        if self.selection.is_empty() {
            let (_, col) = self.line_col(self.cursor());
            let spaces = INDENT.len() - col % INDENT.len();
            let range = self.selection();
            return self.replace(range, &" ".repeat(spaces), false);
        }
        self.edit_lines(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{INDENT}{line}")
            }
        });
    }

    pub fn outdent(&mut self) {
        self.edit_lines(|line| {
            let spaces = line.len() - line.trim_start_matches(' ').len();
            line[spaces.min(INDENT.len())..].to_string()
        });
    }

    /// Comments the selected lines out with `//`, or back in if they all are.
    pub fn toggle_comment(&mut self) {
        let lines = self.selected_lines();
        let all = lines.clone().all(|l| {
            let t = self.line(l).trim_start();
            t.is_empty() || t.starts_with("//")
        });
        let indent = lines
            .clone()
            .filter(|l| !self.line(*l).trim().is_empty())
            .map(|l| {
                let t = self.line(l);
                t.len() - t.trim_start().len()
            })
            .min()
            .unwrap_or(0);
        self.edit_lines(move |line| {
            if line.trim().is_empty() {
                return line.to_string();
            }
            if all {
                let at = line.find("//").unwrap_or(0);
                let rest = &line[at + 2..];
                format!("{}{}", &line[..at], rest.strip_prefix(' ').unwrap_or(rest))
            } else {
                format!("{}// {}", &line[..indent], &line[indent..])
            }
        });
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.text = snapshot.text;
        self.selection = snapshot.selection;
        self.reversed = false;
        self.last_edit = None;
        self.version += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.text = snapshot.text;
        self.selection = snapshot.selection;
        self.reversed = false;
        self.last_edit = None;
        self.version += 1;
        true
    }

    // Find and replace.

    /// Every match of `query`, ignoring case unless it has capitals.
    pub fn matches(&self, query: &str) -> Vec<Range<usize>> {
        if query.is_empty() {
            return Vec::new();
        }
        let smart = !query.chars().any(char::is_uppercase);
        let (hay, needle) = if smart {
            (self.text.to_lowercase(), query.to_lowercase())
        } else {
            (self.text.clone(), query.to_string())
        };
        // Lowercasing can change lengths; fall back to exact matching then.
        if hay.len() != self.text.len() {
            return self
                .text
                .match_indices(query)
                .map(|(i, m)| i..i + m.len())
                .collect();
        }
        hay.match_indices(&needle)
            .map(|(i, m)| i..i + m.len())
            .collect()
    }

    /// Selects the next (or previous) match after the cursor, wrapping around.
    pub fn find(&mut self, query: &str, forward: bool) -> bool {
        let matches = self.matches(query);
        if matches.is_empty() {
            return false;
        }
        let found = if forward {
            let from = self.selection.end;
            matches
                .iter()
                .find(|m| m.start >= from && *m != &self.selection)
                .or(matches.first())
        } else {
            let from = self.selection.start;
            matches
                .iter()
                .rev()
                .find(|m| m.end <= from)
                .or(matches.last())
        };
        if let Some(m) = found {
            self.select_range(m.clone());
        }
        true
    }

    /// Replaces the selected match and moves to the next.
    pub fn replace_one(&mut self, query: &str, with: &str) {
        let matches = self.matches(query);
        if matches.contains(&self.selection) {
            let range = self.selection();
            self.replace(range.clone(), with, false);
            self.selection = range.start + with.len()..range.start + with.len();
        }
        self.find(query, true);
    }

    pub fn replace_all(&mut self, query: &str, with: &str) -> usize {
        let matches = self.matches(query);
        if matches.is_empty() {
            return 0;
        }
        let mut text = String::with_capacity(self.text.len());
        let mut last = 0;
        for m in &matches {
            text.push_str(&self.text[last..m.start]);
            text.push_str(with);
            last = m.end;
        }
        text.push_str(&self.text[last..]);
        self.replace_keeping_cursor(&text);
        matches.len()
    }

    /// Renames every whole-word use of `from` outside strings and comments.
    pub fn rename_symbol(&mut self, from: &str, to: &str) -> usize {
        let ranges: Vec<Range<usize>> = super::highlight::tokens(&self.text)
            .into_iter()
            .filter(|t| t.kind.is_code() && &self.text[t.range.clone()] == from)
            .map(|t| t.range)
            .collect();
        if ranges.is_empty() {
            return 0;
        }
        let mut text = String::new();
        let mut last = 0;
        for r in &ranges {
            text.push_str(&self.text[last..r.start]);
            text.push_str(to);
            last = r.end;
        }
        text.push_str(&self.text[last..]);
        self.replace_keeping_cursor(&text);
        ranges.len()
    }

    /// Replaces the whole text as one undo step, keeping the cursor's line and column.
    fn replace_keeping_cursor(&mut self, text: &str) {
        let len = self.text.len();
        let (line, col) = self.line_col(self.cursor());
        self.replace(0..len, text, false);
        let at = self.offset_at(line, col);
        self.selection = at..at;
    }

    /// Re-indents every line by bracket depth, trims trailing spaces and collapses runs of
    /// blank lines.
    pub fn reformat(&mut self) {
        let formatted = reformat(&self.text);
        if formatted != self.text {
            self.replace_keeping_cursor(&formatted);
        }
    }
}

/// See [`Buffer::reformat`]. Strings, comments and template literals don't count brackets.
pub fn reformat(text: &str) -> String {
    let mut out = Vec::new();
    let mut depth: i32 = 0;
    let mut blank_run = 0;
    let mut in_block_comment = false;
    for line in text.split('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                out.push(String::new());
            }
            continue;
        }
        blank_run = 0;
        let (opens, closes_first, closes) = bracket_counts(trimmed, &mut in_block_comment);
        let level = (depth - closes_first).max(0) as usize;
        out.push(format!("{}{trimmed}", INDENT.repeat(level)));
        depth = (depth + opens - closes).max(0);
    }
    // No blank lines at the very end beyond one newline.
    while out.len() > 1 && out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    let mut result = out.join("\n");
    if text.ends_with('\n') {
        result.push('\n');
    }
    result
}

/// Opening and closing brackets on a line, and how many closers lead it.
fn bracket_counts(line: &str, in_block_comment: &mut bool) -> (i32, i32, i32) {
    let mut opens = 0;
    let mut closes = 0;
    let mut leading = 0;
    let mut seen_other = false;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if *in_block_comment {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                *in_block_comment = false;
            }
            continue;
        }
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
            '/' if chars.peek() == Some(&'/') => break,
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                *in_block_comment = true;
            }
            '"' | '\'' | '`' => {
                quote = Some(c);
                seen_other = true;
            }
            '{' | '[' | '(' => {
                opens += 1;
                seen_other = true;
            }
            '}' | ']' | ')' => {
                closes += 1;
                if !seen_other {
                    leading += 1;
                }
            }
            c if c.is_whitespace() => {}
            _ => seen_other = true,
        }
    }
    (opens, leading, closes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_columns() {
        let b = Buffer::new("ab\ncdé\n\nx");
        assert_eq!(b.line_count(), 4);
        assert_eq!(b.line(1), "cdé");
        assert_eq!(b.line_col(5), (1, 2));
        assert_eq!(b.offset_at(1, 3), 7);
        assert_eq!(b.offset_at(1, 99), 7);
        assert_eq!(b.offset_at(9, 0), 9);
    }

    #[test]
    fn moving_keeps_the_goal_column() {
        let mut b = Buffer::new("abcdef\nab\nabcdef");
        b.move_to(5, false);
        b.down(false);
        assert_eq!(b.cursor(), 9);
        b.down(false);
        assert_eq!(b.cursor(), 15);
        b.up(true);
        assert_eq!(b.selection(), 9..15);
        b.home(false);
        assert_eq!(b.cursor(), 7);
        b.word_right(false);
        assert_eq!(b.cursor(), 9);
    }

    #[test]
    fn typing_indents_and_undoes() {
        let mut b = Buffer::new("Item {}");
        b.move_to(6, false);
        b.type_text("\n");
        assert_eq!(b.text(), "Item {\n    \n}");
        assert_eq!(b.cursor(), 11);
        for c in ["w", "i", "d"] {
            b.type_text(c);
        }
        assert_eq!(b.text(), "Item {\n    wid\n}");
        assert!(b.undo());
        assert_eq!(b.text(), "Item {\n    \n}");
        assert!(b.redo());
        assert_eq!(b.text(), "Item {\n    wid\n}");

        // A brace on a blank line dedents.
        let mut b = Buffer::new("A {\n        ");
        b.doc_end(false);
        b.type_text("}");
        assert_eq!(b.text(), "A {\n    }");

        // Enter on a blank line indents like the code above.
        let mut b = Buffer::new("Item {\n    x: 1\n\n}");
        b.move_to(16, false);
        b.type_text("\n");
        assert_eq!(b.text(), "Item {\n    x: 1\n\n    \n}");

        // Backspace in indentation removes to the previous stop.
        let mut b = Buffer::new("      x");
        b.move_to(6, false);
        b.backspace();
        assert_eq!(b.text(), "    x");
    }

    #[test]
    fn indent_comment_and_reformat() {
        let mut b = Buffer::new("a\nb\nc");
        b.select_range(0..3);
        b.indent();
        assert_eq!(b.text(), "    a\n    b\nc");
        b.outdent();
        assert_eq!(b.text(), "a\nb\nc");
        b.select_range(0..3);
        b.toggle_comment();
        assert_eq!(b.text(), "// a\n// b\nc");
        b.toggle_comment();
        assert_eq!(b.text(), "a\nb\nc");

        let messy = "Item {\nwidth: 10   \n  Text {\n text: \"{\" // {\n    }\n\n\n\n}\n";
        assert_eq!(
            reformat(messy),
            "Item {\n    width: 10\n    Text {\n        text: \"{\" // {\n    }\n\n}\n"
        );
    }

    #[test]
    fn find_replace_and_rename() {
        let mut b = Buffer::new("id: box\nbox.x: 1 // box\ntext: \"box\"\nBox {}");
        assert_eq!(b.matches("box").len(), 5, "smart case ignores case");
        assert_eq!(b.matches("Box").len(), 1);
        assert!(b.find("box", true));
        assert_eq!(b.selection(), 4..7);
        b.replace_one("box", "card");
        assert!(b.text().starts_with("id: card\n"));
        assert_eq!(b.selection(), 9..12);
        let mut b = Buffer::new("id: box\nbox.x: 1 // box\ntext: \"box\"");
        assert_eq!(b.rename_symbol("box", "card"), 2);
        assert_eq!(b.text(), "id: card\ncard.x: 1 // box\ntext: \"box\"");
        assert_eq!(b.replace_all("box", "x"), 2);
    }
}

//! A multi-line code editor element over a [`Buffer`]: line numbers, QML highlighting,
//! selection, mouse and keyboard editing, scrolling, a completion popup, and marks for
//! find matches and a syntax error. The view that owns it decides what the text means.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    actions, div, fill, point, prelude::*, px, relative, size, App, Bounds, ClipboardItem,
    ContentMask, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, Font, GlobalElementId, Hsla, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent,
    ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window,
};

use super::buffer::Buffer;
use super::highlight::{self, Kind, Token};
use crate::actions::{secondary, Redo, Undo};
use crate::theme;

actions!(
    code_editor,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        PageUp,
        PageDown,
        Newline,
        Indent,
        Outdent,
        ToggleComment,
        SelectAll,
        Copy,
        Cut,
        Paste,
        ShowCompletions,
        Dismiss,
    ]
);

/// Word movement is Alt on macOS and Ctrl elsewhere.
macro_rules! word {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("alt-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("CodeEditor");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("shift-backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new(secondary!("backspace"), DeleteWordLeft, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new(word!("left"), WordLeft, ctx),
        KeyBinding::new(word!("right"), WordRight, ctx),
        KeyBinding::new(word!("shift-left"), SelectWordLeft, ctx),
        KeyBinding::new(word!("shift-right"), SelectWordRight, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new(secondary!("home"), DocStart, ctx),
        KeyBinding::new(secondary!("end"), DocEnd, ctx),
        KeyBinding::new(secondary!("shift-home"), SelectDocStart, ctx),
        KeyBinding::new(secondary!("shift-end"), SelectDocEnd, ctx),
        KeyBinding::new("pageup", PageUp, ctx),
        KeyBinding::new("pagedown", PageDown, ctx),
        KeyBinding::new("enter", Newline, ctx),
        KeyBinding::new("tab", Indent, ctx),
        KeyBinding::new("shift-tab", Outdent, ctx),
        KeyBinding::new(secondary!("/"), ToggleComment, ctx),
        KeyBinding::new(secondary!("a"), SelectAll, ctx),
        KeyBinding::new(secondary!("c"), Copy, ctx),
        KeyBinding::new(secondary!("x"), Cut, ctx),
        KeyBinding::new(secondary!("v"), Paste, ctx),
        KeyBinding::new("ctrl-space", ShowCompletions, ctx),
        KeyBinding::new("escape", Dismiss, ctx),
    ]);
}

const FONT_SIZE: Pixels = px(13.);
const LINE_HEIGHT: Pixels = px(19.);
const GUTTER_PAD: Pixels = px(12.);
const TEXT_PAD: Pixels = px(6.);
/// Lines of space kept below the last line when scrolled to the end.
const OVERSCROLL_LINES: f32 = 3.;
const MAX_COMPLETIONS: usize = 12;

/// The first installed monospace family from a preferred list.
fn mono_family(cx: &App) -> SharedString {
    const PREFERRED: &[&str] = &[
        "JetBrains Mono",
        "Menlo",
        "SF Mono",
        "Consolas",
        "Cascadia Mono",
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Courier New",
    ];
    let names = cx.text_system().all_font_names();
    PREFERRED
        .iter()
        .find(|p| names.iter().any(|n| n == *p))
        .map_or_else(|| "monospace".into(), |p| SharedString::from(*p))
}

fn color_of(kind: Kind) -> Hsla {
    use gpui::hsla;
    match kind {
        Kind::Keyword => hsla(0.58, 0.65, 0.68, 1.),
        Kind::Type => hsla(0.45, 0.50, 0.62, 1.),
        Kind::Property => hsla(0.55, 0.60, 0.76, 1.),
        Kind::Identifier => theme::text(),
        Kind::String => hsla(0.08, 0.55, 0.66, 1.),
        Kind::Number => hsla(0.27, 0.40, 0.70, 1.),
        Kind::Comment => hsla(0.30, 0.20, 0.50, 1.),
        Kind::Punctuation => hsla(0., 0., 0.70, 1.),
    }
}

/// One entry of the completion popup.
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub label: String,
    /// What to insert in place of the word typed so far. `$0` marks where the cursor
    /// goes; continuation lines get the line's indentation.
    pub insert: String,
    pub detail: SharedString,
}

/// Lists what may complete the word ending at the cursor, given the text and the cursor.
pub type Completer = Rc<dyn Fn(&str, usize) -> Vec<Completion>>;

struct CompletionMenu {
    /// The word being completed.
    word: Range<usize>,
    items: Vec<Completion>,
    selected: usize,
}

/// A mark on the text: find matches, or the place of a syntax error.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    /// 0-based.
    pub line: usize,
    pub column: usize,
    pub message: String,
}

pub enum CodeEditorEvent {
    /// The user changed the text.
    Edited,
    /// The user moved the cursor by clicking or with the keys.
    CursorMoved,
    /// The user clicked the gutter beside `line` (from 0), to set or clear a breakpoint.
    ToggleBreakpoint(usize),
}

impl EventEmitter<CodeEditorEvent> for CodeEditor {}

pub struct CodeEditor {
    focus_handle: FocusHandle,
    buffer: Buffer,
    font: Font,
    tokens: Vec<Token>,
    tokens_version: u64,
    scroll: Point<Pixels>,
    /// Scroll so the cursor shows at the next layout.
    autoscroll: bool,
    /// Scroll a line that is out of view to a third of the way down, not to the edge.
    center: bool,
    marked_range: Option<Range<usize>>,
    is_selecting: bool,
    /// The selection a double- or triple-click started with, so dragging extends by words
    /// or lines.
    drag_unit: Option<Range<usize>>,
    // From the last layout.
    bounds: Option<Bounds<Pixels>>,
    text_left: Pixels,
    visible: Vec<(usize, ShapedLine)>,
    cursor_point: Option<Point<Pixels>>,
    /// Matches to mark, such as find results.
    pub highlights: Vec<Range<usize>>,
    pub diagnostic: Option<Diagnostic>,
    /// Lines (from 0) with a breakpoint, marked in the gutter.
    pub breakpoints: std::collections::BTreeSet<usize>,
    /// The line the debugger is stopped at.
    pub exec_line: Option<usize>,
    completer: Option<Completer>,
    menu: Option<CompletionMenu>,
}

impl CodeEditor {
    pub fn new(text: impl Into<String>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            buffer: Buffer::new(text),
            font: gpui::font(mono_family(cx)),
            tokens: Vec::new(),
            tokens_version: u64::MAX,
            scroll: Point::default(),
            autoscroll: false,
            center: false,
            marked_range: None,
            is_selecting: false,
            drag_unit: None,
            bounds: None,
            text_left: px(0.),
            visible: Vec::new(),
            cursor_point: None,
            highlights: Vec::new(),
            diagnostic: None,
            breakpoints: Default::default(),
            exec_line: None,
            completer: None,
            menu: None,
        }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// The cursor's byte offset.
    pub fn cursor(&self) -> usize {
        self.buffer.cursor()
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn set_completer(&mut self, completer: Completer) {
        self.completer = Some(completer);
    }

    /// Replaces the text from outside, such as when the design changed.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.buffer.set_text(text);
        self.menu = None;
        self.marked_range = None;
        cx.notify();
    }

    /// Runs an edit on the buffer as if the user made it.
    pub fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Buffer)) {
        let version = self.buffer.version();
        f(&mut self.buffer);
        self.autoscroll = true;
        if self.buffer.version() != version {
            cx.emit(CodeEditorEvent::Edited);
        }
        cx.notify();
    }

    /// Selects `range` and scrolls it into view.
    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.buffer.select_range(range);
        self.autoscroll = true;
        self.center = true;
        self.menu = None;
        cx.notify();
    }

    fn moved(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Buffer)) {
        f(&mut self.buffer);
        self.autoscroll = true;
        self.menu = None;
        cx.emit(CodeEditorEvent::CursorMoved);
        cx.notify();
    }

    fn tokens(&mut self) -> &[Token] {
        if self.tokens_version != self.buffer.version() {
            self.tokens = highlight::tokens(self.buffer.text());
            self.tokens_version = self.buffer.version();
        }
        &self.tokens
    }

    fn visible_lines(&self) -> usize {
        self.bounds
            .map_or(20, |b| (b.size.height / LINE_HEIGHT).floor() as usize)
            .max(1)
    }

    // Completions.

    /// Opens, refreshes or closes the popup for the word before the cursor. `explicit`
    /// shows it even for an empty word.
    fn update_completions(&mut self, explicit: bool) {
        let Some(completer) = self.completer.clone() else {
            return;
        };
        let cursor = self.buffer.cursor();
        if !self.buffer.selection().is_empty() {
            self.menu = None;
            return;
        }
        let (line, _) = self.buffer.line_col(cursor);
        let line_start = self.buffer.line_start(line);
        let before = self.buffer.text()[line_start..cursor].to_string();
        let word_len = before
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .map(char::len_utf8)
            .sum::<usize>();
        let in_code = self
            .tokens()
            .iter()
            .find(|t| t.range.start < cursor && cursor <= t.range.end)
            .is_none_or(|t| t.kind.is_code());
        if !in_code || (word_len == 0 && !explicit) {
            self.menu = None;
            return;
        }
        let items = completer(self.buffer.text(), cursor);
        if items.is_empty()
            || (items.len() == 1 && items[0].insert == before[before.len() - word_len..])
        {
            self.menu = None;
            return;
        }
        let selected = self
            .menu
            .as_ref()
            .and_then(|m| m.items.get(m.selected))
            .and_then(|old| items.iter().position(|i| i.label == old.label))
            .unwrap_or(0);
        self.menu = Some(CompletionMenu {
            word: cursor - word_len..cursor,
            items,
            selected,
        });
    }

    fn accept_completion(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        let Some(item) = menu.items.get(index) else {
            return;
        };
        let (line, _) = self.buffer.line_col(menu.word.start);
        let indent: String = self
            .buffer
            .line(line)
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let text = item.insert.replace('\n', &format!("\n{indent}"));
        let cursor_at = text.find("$0");
        let text = text.replace("$0", "");
        let start = menu.word.start;
        self.edit(cx, |buffer| {
            buffer.replace(start..menu.word.end, &text, false);
            if let Some(at) = cursor_at {
                buffer.move_to(start + at, false);
            }
        });
    }

    // Actions.

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Buffer::backspace);
        if self.menu.is_some() {
            self.update_completions(false);
        }
    }
    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Buffer::delete);
    }
    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Buffer::delete_word_left);
    }
    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.left(false));
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.right(false));
    }
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.selected = menu.selected.checked_sub(1).unwrap_or(menu.items.len() - 1);
            return cx.notify();
        }
        self.moved(cx, |b| b.up(false));
    }
    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.selected = (menu.selected + 1) % menu.items.len();
            return cx.notify();
        }
        self.moved(cx, |b| b.down(false));
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.left(true));
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.right(true));
    }
    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.up(true));
    }
    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.down(true));
    }
    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.word_left(false));
    }
    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.word_right(false));
    }
    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.word_left(true));
    }
    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.word_right(true));
    }
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.home(false));
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.end(false));
    }
    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.home(true));
    }
    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.end(true));
    }
    fn doc_start(&mut self, _: &DocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.doc_start(false));
    }
    fn doc_end(&mut self, _: &DocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.doc_end(false));
    }
    fn select_doc_start(&mut self, _: &SelectDocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.doc_start(true));
    }
    fn select_doc_end(&mut self, _: &SelectDocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, |b| b.doc_end(true));
    }
    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        let lines = self.visible_lines() as isize;
        self.moved(cx, |b| b.page(-lines, false));
    }
    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        let lines = self.visible_lines() as isize;
        self.moved(cx, |b| b.page(lines, false));
    }
    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &self.menu {
            let selected = menu.selected;
            return self.accept_completion(selected, cx);
        }
        self.edit(cx, |b| b.type_text("\n"));
    }
    fn indent(&mut self, _: &Indent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &self.menu {
            let selected = menu.selected;
            return self.accept_completion(selected, cx);
        }
        self.edit(cx, Buffer::indent);
    }
    fn outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Buffer::outdent);
    }
    fn toggle_comment(&mut self, _: &ToggleComment, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Buffer::toggle_comment);
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.moved(cx, Buffer::select_all);
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.copied_text();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.copied_text();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.edit(cx, |b| {
            if b.selection().is_empty() {
                // Cut with no selection takes the whole line.
                let (line, _) = b.line_col(b.cursor());
                let end = (b.line_end(line) + 1).min(b.text().len());
                b.select_range(b.line_start(line)..end);
            }
            let range = b.selection();
            b.replace(range, "", false);
        });
    }
    /// The selection, or the cursor's whole line with its newline.
    fn copied_text(&self) -> String {
        let b = &self.buffer;
        if b.selection().is_empty() {
            let (line, _) = b.line_col(b.cursor());
            format!("{}\n", b.line(line))
        } else {
            b.selected_text().to_string()
        }
    }
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = text.replace("\r\n", "\n");
            self.edit(cx, |b| {
                let range = b.selection();
                b.replace(range, &text, false);
            });
        }
    }
    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        let mut done = false;
        self.edit(cx, |b| done = b.undo());
        if !done {
            cx.propagate();
        }
    }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        let mut done = false;
        self.edit(cx, |b| done = b.redo());
        if !done {
            cx.propagate();
        }
    }
    fn show_completions(&mut self, _: &ShowCompletions, _: &mut Window, cx: &mut Context<Self>) {
        self.update_completions(true);
        cx.notify();
    }
    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    // Mouse.

    fn offset_for_point(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.bounds else {
            return 0;
        };
        let y = position.y - bounds.top() + self.scroll.y;
        let line = (y / LINE_HEIGHT).floor();
        if line < 0. {
            return 0;
        }
        let line = line as usize;
        if line >= self.buffer.line_count() {
            return self.buffer.text().len();
        }
        let x = position.x - bounds.left() - self.text_left + self.scroll.x;
        let start = self.buffer.line_start(line);
        match self.visible.iter().find(|(l, _)| *l == line) {
            Some((_, shaped)) => start + shaped.closest_index_for_x(x.max(px(0.))),
            // Off screen while dragging: the line's start or end.
            None if x <= px(0.) => start,
            None => self.buffer.line_end(line),
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.menu = None;
        // A click in the gutter sets or clears a breakpoint.
        if let Some(bounds) = self.bounds {
            if event.position.x < bounds.left() + self.text_left - TEXT_PAD {
                let line = ((event.position.y - bounds.top() + self.scroll.y) / LINE_HEIGHT)
                    .floor()
                    .max(0.) as usize;
                if line < self.buffer.line_count() {
                    cx.emit(CodeEditorEvent::ToggleBreakpoint(line));
                }
                return;
            }
        }
        let offset = self.offset_for_point(event.position);
        self.is_selecting = true;
        match event.click_count {
            2 => {
                let word = self.buffer.word_at(offset);
                self.drag_unit = Some(word.clone());
                self.buffer.select_range(word);
            }
            n if n >= 3 => {
                let (line, _) = self.buffer.line_col(offset);
                let end = (self.buffer.line_end(line) + 1).min(self.buffer.text().len());
                let range = self.buffer.line_start(line)..end;
                self.drag_unit = Some(range.clone());
                self.buffer.select_range(range);
            }
            _ => {
                self.drag_unit = None;
                self.buffer.move_to(offset, event.modifiers.shift);
            }
        }
        cx.emit(CodeEditorEvent::CursorMoved);
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let offset = self.offset_for_point(event.position);
        match self.drag_unit.clone() {
            Some(unit) => {
                let range = if offset < unit.start {
                    offset..unit.end
                } else {
                    unit.start..offset.max(unit.end)
                };
                self.buffer.select_range(range);
            }
            None => self.buffer.move_to(offset, true),
        }
        self.autoscroll = true;
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
        self.drag_unit = None;
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(LINE_HEIGHT);
        let (dx, dy) = if event.modifiers.shift {
            (delta.y, delta.x)
        } else {
            (delta.x, delta.y)
        };
        self.scroll.x = (self.scroll.x - dx).max(px(0.));
        self.scroll.y -= dy;
        self.clamp_scroll();
        cx.stop_propagation();
        cx.notify();
    }

    fn clamp_scroll(&mut self) {
        let height = self.bounds.map_or(px(0.), |b| b.size.height);
        let content = LINE_HEIGHT * (self.buffer.line_count() as f32 + OVERSCROLL_LINES);
        let max = (content - height).max(px(0.));
        self.scroll.y = self.scroll.y.clamp(px(0.), max);
    }

    // UTF-16 conversion for the platform input handler.

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.buffer.text().chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.buffer.text()[..offset.min(self.buffer.text().len())]
            .encode_utf16()
            .count()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn completion_popup(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let menu = self.menu.as_ref()?;
        let at = self.cursor_point?;
        let first = menu.selected.saturating_sub(MAX_COMPLETIONS - 1);
        let rows = menu
            .items
            .iter()
            .enumerate()
            .skip(first)
            .take(MAX_COMPLETIONS)
            .map(|(i, item)| {
                div()
                    .id(("completion", i))
                    .flex()
                    .justify_between()
                    .gap_4()
                    .px_2()
                    .h(px(20.))
                    .items_center()
                    .when(i == menu.selected, |row| row.bg(theme::selection()))
                    .hover(|row| row.bg(theme::header_bg()))
                    .child(
                        div()
                            .font(self.font.clone())
                            .text_color(theme::text())
                            .whitespace_nowrap()
                            .child(item.label.clone()),
                    )
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child(item.detail.clone()),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.accept_completion(i, cx);
                        }),
                    )
            })
            .collect::<Vec<_>>();
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .left(at.x)
                    .top(at.y + LINE_HEIGHT)
                    .min_w(px(220.))
                    .py_1()
                    .bg(theme::panel_bg())
                    .border_1()
                    .border_color(theme::border())
                    .rounded_sm()
                    .shadow_md()
                    .text_xs()
                    .children(rows),
            )
            .with_priority(2),
        )
    }
}

impl EntityInputHandler for CodeEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.buffer.text()[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.buffer.selection();
        Some(UTF16Selection {
            range: self.range_to_utf16(&selection),
            reversed: self.buffer.cursor() == selection.start && !selection.is_empty(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.range_from_utf16(&range_utf16);
        self.buffer.select_range(range);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.buffer.text().encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked_range.take());
        self.edit(cx, |b| {
            if let Some(range) = range {
                b.select_range(range);
            }
            b.type_text(text);
        });
        let word_char = text.chars().all(|c| c.is_alphanumeric() || c == '_');
        if word_char && !text.is_empty() || (text == "." && self.completer.is_some()) {
            self.update_completions(text == ".");
        } else {
            self.menu = None;
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked_range.clone())
            .unwrap_or(self.buffer.selection());
        let start = range.start;
        self.edit(cx, |b| b.replace(range, text, true));
        self.marked_range = (!text.is_empty()).then(|| start..start + text.len());
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let bounds = self.bounds?;
        let range = self.range_from_utf16(&range_utf16);
        let (line, _) = self.buffer.line_col(range.start);
        let (_, shaped) = self.visible.iter().find(|(l, _)| *l == line)?;
        let start = range.start - self.buffer.line_start(line);
        let x = bounds.left() + self.text_left - self.scroll.x + shaped.x_for_index(start);
        let y = bounds.top() + LINE_HEIGHT * line as f32 - self.scroll.y;
        Some(Bounds::new(point(x, y), size(px(1.), LINE_HEIGHT)))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.offset_to_utf16(self.offset_for_point(point)))
    }
}

/// The runs that colour `line` (from `start` to `end` in the text) by token.
fn runs_for_line(
    tokens: &[Token],
    start: usize,
    end: usize,
    font: &Font,
    error_from: Option<usize>,
) -> Vec<TextRun> {
    let run = |len: usize, color: Hsla, at: usize| TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: error_from
            .filter(|from| at >= *from)
            .map(|_| UnderlineStyle {
                thickness: px(1.),
                color: Some(gpui::red()),
                wavy: true,
            }),
        strikethrough: None,
    };
    let mut runs = Vec::new();
    let mut at = start;
    let first = tokens.partition_point(|t| t.range.end <= start);
    let push = |from: usize, to: usize, color: Hsla, runs: &mut Vec<TextRun>| {
        // Split where the error mark begins so only its part is underlined.
        if let Some(e) = error_from.filter(|e| *e > from && *e < to) {
            runs.push(run(e - from, color, from));
            runs.push(run(to - e, color, e));
        } else if to > from {
            runs.push(run(to - from, color, from));
        }
    };
    for token in &tokens[first..] {
        if token.range.start >= end {
            break;
        }
        let s = token.range.start.max(start);
        let e = token.range.end.min(end);
        if s > at {
            push(at, s, theme::text(), &mut runs);
        }
        push(s, e, color_of(token.kind), &mut runs);
        at = e;
    }
    if at < end {
        push(at, end, theme::text(), &mut runs);
    }
    runs
}

struct CodeElement {
    editor: Entity<CodeEditor>,
}

struct LinePaint {
    line: usize,
    y: Pixels,
    number: ShapedLine,
    text: ShapedLine,
}

struct Prepaint {
    lines: Vec<LinePaint>,
    selections: Vec<Bounds<Pixels>>,
    highlights: Vec<Bounds<Pixels>>,
    cursor: Option<Bounds<Pixels>>,
    current_line: Option<Bounds<Pixels>>,
    gutter: Bounds<Pixels>,
    error_line: Option<Bounds<Pixels>>,
}

impl Element for CodeElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        self.editor.update(cx, |editor, _| {
            let text_system = window.text_system().clone();
            let font = editor.font.clone();
            let shape = |text: String, runs: &[TextRun]| {
                text_system.shape_line(text.into(), FONT_SIZE, runs, None)
            };
            let plain = |len: usize, color: Hsla| TextRun {
                len,
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line_count = editor.buffer.line_count();
            let digits = line_count.to_string().len().max(2);
            let digit_width = shape("0".into(), &[plain(1, theme::text())]).width;
            let gutter_width = digit_width * digits as f32 + GUTTER_PAD * 2.;
            editor.text_left = gutter_width + TEXT_PAD;
            editor.bounds = Some(bounds);

            // Keep the cursor in view.
            let cursor = editor.buffer.cursor();
            let (cursor_line, _) = editor.buffer.line_col(cursor);
            if editor.autoscroll {
                let top = LINE_HEIGHT * cursor_line as f32;
                let out_of_view = top < editor.scroll.y
                    || top + LINE_HEIGHT > editor.scroll.y + bounds.size.height;
                if editor.center && out_of_view {
                    editor.scroll.y = top - bounds.size.height / 3.;
                } else if top < editor.scroll.y {
                    editor.scroll.y = top;
                } else if top + LINE_HEIGHT > editor.scroll.y + bounds.size.height {
                    editor.scroll.y = top + LINE_HEIGHT - bounds.size.height;
                }
            }
            editor.clamp_scroll();

            let first = (editor.scroll.y / LINE_HEIGHT).floor().max(0.) as usize;
            let count = (bounds.size.height / LINE_HEIGHT).ceil() as usize + 1;
            let last = (first + count).min(line_count);
            let error = editor.diagnostic.clone();
            editor.tokens();
            let mut lines = Vec::new();
            editor.visible.clear();
            for line in first..last {
                let start = editor.buffer.line_start(line);
                let end = editor.buffer.line_end(line);
                let error_from = error
                    .as_ref()
                    .filter(|e| e.line == line)
                    .map(|e| editor.buffer.offset_at(line, e.column).min(end));
                let error_from = match error_from {
                    // At the very end of a line, mark the last character instead.
                    Some(from) if from == end && end > start => Some(
                        editor.buffer.text()[..end]
                            .char_indices()
                            .last()
                            .map_or(start, |(i, _)| i),
                    ),
                    other => other,
                };
                let runs = runs_for_line(&editor.tokens, start, end, &font, error_from);
                let text = shape(editor.buffer.text()[start..end].to_string(), &runs);
                let number_text = (line + 1).to_string();
                let color = if line == cursor_line {
                    theme::text()
                } else {
                    theme::text_muted()
                };
                let number = shape(number_text.clone(), &[plain(number_text.len(), color)]);
                let y = bounds.top() + LINE_HEIGHT * line as f32 - editor.scroll.y;
                editor.visible.push((line, text.clone()));
                lines.push(LinePaint {
                    line,
                    y,
                    number,
                    text,
                });
            }

            // Horizontal scroll follows the cursor too.
            let text_x = bounds.left() + editor.text_left;
            let text_width = bounds.size.width - editor.text_left - TEXT_PAD;
            if editor.autoscroll {
                if let Some((_, shaped)) = editor.visible.iter().find(|(l, _)| *l == cursor_line) {
                    let x = shaped.x_for_index(cursor - editor.buffer.line_start(cursor_line));
                    if x < editor.scroll.x {
                        editor.scroll.x = (x - digit_width * 4.).max(px(0.));
                    } else if x > editor.scroll.x + text_width {
                        editor.scroll.x = x - text_width + digit_width * 4.;
                    }
                }
                editor.autoscroll = false;
                editor.center = false;
            }

            let x_of = |editor: &CodeEditor, offset: usize| -> Option<(Pixels, Pixels)> {
                let (line, _) = editor.buffer.line_col(offset);
                let (_, shaped) = editor.visible.iter().find(|(l, _)| *l == line)?;
                let x = shaped.x_for_index(offset - editor.buffer.line_start(line));
                Some((
                    text_x - editor.scroll.x + x,
                    bounds.top() + LINE_HEIGHT * line as f32 - editor.scroll.y,
                ))
            };
            // Ranges become one box per visible line they cover.
            let boxes = |editor: &CodeEditor, range: &Range<usize>| -> Vec<Bounds<Pixels>> {
                let mut out = Vec::new();
                let (l0, _) = editor.buffer.line_col(range.start);
                let (l1, _) = editor.buffer.line_col(range.end);
                for line in l0.max(first)..=l1.min(last.saturating_sub(1)) {
                    let ls = editor.buffer.line_start(line);
                    let le = editor.buffer.line_end(line);
                    let s = range.start.max(ls);
                    let e = range.end.min(le);
                    let (Some((x0, y)), Some((x1, _))) = (x_of(editor, s), x_of(editor, e)) else {
                        continue;
                    };
                    // A selected newline shows as a little extra width.
                    let extra = if range.end > le {
                        digit_width * 0.6
                    } else {
                        px(0.)
                    };
                    out.push(Bounds::from_corners(
                        point(x0, y),
                        point(x1 + extra, y + LINE_HEIGHT),
                    ));
                }
                out
            };
            let selection = editor.buffer.selection();
            let selections = if selection.is_empty() {
                Vec::new()
            } else {
                boxes(editor, &selection)
            };
            let highlights = editor
                .highlights
                .iter()
                .filter(|r| {
                    let (l, _) = editor.buffer.line_col(r.start);
                    l + 1 >= first && l <= last
                })
                .flat_map(|r| boxes(editor, r))
                .collect();
            let cursor_box = x_of(editor, cursor)
                .map(|(x, y)| Bounds::new(point(x, y), size(px(2.), LINE_HEIGHT)));
            editor.cursor_point = cursor_box.map(|b| b.origin - bounds.origin);
            let current_line = (cursor_line >= first && cursor_line < last).then(|| {
                let y = bounds.top() + LINE_HEIGHT * cursor_line as f32 - editor.scroll.y;
                Bounds::new(
                    point(bounds.left(), y),
                    size(bounds.size.width, LINE_HEIGHT),
                )
            });
            let error_line = error.filter(|e| e.line >= first && e.line < last).map(|e| {
                let y = bounds.top() + LINE_HEIGHT * e.line as f32 - editor.scroll.y;
                Bounds::new(point(bounds.left(), y), size(px(3.), LINE_HEIGHT))
            });
            Prepaint {
                lines,
                selections,
                highlights,
                cursor: cursor_box,
                current_line,
                gutter: Bounds::new(bounds.origin, size(gutter_width, bounds.size.height)),
                error_line,
            }
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.editor.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        let focused = focus_handle.is_focused(window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(fill(bounds, theme::canvas_bg()));
            if let Some(line) = prepaint.current_line {
                window.paint_quad(fill(line, gpui::hsla(0., 0., 1., 0.04)));
            }
            let (breakpoints, exec_line) = {
                let editor = self.editor.read(cx);
                (editor.breakpoints.clone(), editor.exec_line)
            };
            for line in &prepaint.lines {
                if exec_line == Some(line.line) {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.left(), line.y),
                            size(bounds.size.width, LINE_HEIGHT),
                        ),
                        gpui::hsla(0.14, 0.9, 0.5, 0.18),
                    ));
                }
            }
            let text_mask = Bounds::from_corners(
                point(prepaint.gutter.right(), bounds.top()),
                bounds.bottom_right(),
            );
            window.with_content_mask(Some(ContentMask { bounds: text_mask }), |window| {
                for b in &prepaint.highlights {
                    window.paint_quad(fill(*b, gpui::hsla(0.13, 0.8, 0.5, 0.25)));
                }
                for b in &prepaint.selections {
                    window.paint_quad(fill(*b, theme::selection()));
                }
                let x =
                    bounds.left() + self.editor.read(cx).text_left - self.editor.read(cx).scroll.x;
                for line in &prepaint.lines {
                    line.text
                        .paint(
                            point(x, line.y),
                            LINE_HEIGHT,
                            gpui::TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .ok();
                }
                if focused {
                    if let Some(cursor) = prepaint.cursor {
                        window.paint_quad(fill(cursor, theme::accent()));
                    }
                }
            });
            window.paint_quad(fill(prepaint.gutter, theme::panel_bg()));
            for line in &prepaint.lines {
                let x = prepaint.gutter.right() - GUTTER_PAD - line.number.width;
                line.number
                    .paint(
                        point(x, line.y),
                        LINE_HEIGHT,
                        gpui::TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
                let marker = |w: Pixels| {
                    Bounds::new(
                        point(
                            prepaint.gutter.left() + (GUTTER_PAD - w) / 2.,
                            line.y + (LINE_HEIGHT - w) / 2.,
                        ),
                        size(w, w),
                    )
                };
                if breakpoints.contains(&line.line) {
                    window.paint_quad(fill(marker(px(9.)), gpui::red()).corner_radii(px(4.5)));
                }
                if exec_line == Some(line.line) {
                    window.paint_quad(fill(marker(px(5.)), gpui::yellow()));
                }
            }
            if let Some(mark) = prepaint.error_line {
                window.paint_quad(fill(mark, gpui::red()));
            }
        });
    }
}

impl Render for CodeEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .key_context("CodeEditor")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::doc_start))
            .on_action(cx.listener(Self::doc_end))
            .on_action(cx.listener(Self::select_doc_start))
            .on_action(cx.listener(Self::select_doc_end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::show_completions))
            .on_action(cx.listener(Self::dismiss))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll(cx.listener(Self::on_scroll))
            .size_full()
            .overflow_hidden()
            .child(CodeElement {
                editor: cx.entity(),
            })
            .children(self.completion_popup(cx))
    }
}

impl Focusable for CodeEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn runs_cover_the_line_and_split_at_the_error() {
        let text = "width: 10 // w";
        let tokens = highlight::tokens(text);
        let font = gpui::font("Mono");
        let runs = runs_for_line(&tokens, 0, text.len(), &font, Some(7));
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), text.len());
        let underlined: usize = runs
            .iter()
            .filter(|r| r.underline.is_some())
            .map(|r| r.len)
            .sum();
        assert_eq!(underlined, text.len() - 7);
    }

    #[gpui::test]
    fn typing_completes_and_undo_falls_through(cx: &mut TestAppContext) {
        let (editor, cx) = cx.add_window_view(|_, cx| CodeEditor::new("Item {\n}", cx));
        editor.update_in(cx, |editor, window, cx| {
            editor.set_completer(Rc::new(|text: &str, cursor: usize| {
                let before = &text[..cursor];
                let word = before
                    .rsplit(|c: char| !c.is_alphanumeric())
                    .next()
                    .unwrap_or("");
                ["width", "wrapMode"]
                    .iter()
                    .filter(|w| w.starts_with(word))
                    .map(|w| Completion {
                        label: w.to_string(),
                        insert: format!("{w}: $0"),
                        detail: "property".into(),
                    })
                    .collect()
            }));
            editor.buffer.move_to(6, false);
            editor.newline(&Newline, window, cx);
            assert_eq!(editor.text(), "Item {\n    \n}");
            editor.replace_text_in_range(None, "w", window, cx);
            assert_eq!(editor.menu.as_ref().map(|m| m.items.len()), Some(2));
            editor.replace_text_in_range(None, "i", window, cx);
            assert_eq!(editor.menu.as_ref().map(|m| m.items.len()), Some(1));
            editor.newline(&Newline, window, cx);
            assert_eq!(editor.text(), "Item {\n    width: \n}");
            assert_eq!(editor.buffer.cursor(), "Item {\n    width: ".len());
            assert!(editor.menu.is_none());
        });
    }
}

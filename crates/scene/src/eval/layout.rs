//! Geometry: implicit sizes, anchors, positioners and layouts.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::{AnchorLine, Evaluator, Value};
use crate::{ItemId, Rect, SceneDocument, Vec2};

/// A Text item's font.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    /// `None` for the default font.
    pub family: Option<String>,
    pub pixel_size: f64,
    pub bold: bool,
    pub italic: bool,
}

impl Font {
    /// The height of one line of text, about what Qt uses for common fonts.
    pub fn line_height(&self) -> f64 {
        (self.pixel_size * 1.2).ceil()
    }
}

/// What a positioner or layout decides for one child. `None` leaves it to the child.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Placement {
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
}

/// How an item arranges its children.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Arranger {
    Row,
    Column,
    Grid,
    RowLayout,
    ColumnLayout,
    GridLayout,
    /// A TabBar: its buttons side by side, sharing its width equally.
    TabBar,
    /// A StackLayout or SwipeView: every child fills it, and only the current one shows.
    Stack,
    /// A Flow: children side by side, wrapping onto a new row at its width.
    Flow,
}

impl Arranger {
    fn of(type_name: &str) -> Option<Self> {
        Some(match type_name {
            "Row" => Self::Row,
            "Column" => Self::Column,
            "Grid" => Self::Grid,
            "RowLayout" => Self::RowLayout,
            // A Menu lists its items one under another, each as wide as the menu.
            "ColumnLayout" | "Menu" => Self::ColumnLayout,
            "GridLayout" => Self::GridLayout,
            "TabBar" => Self::TabBar,
            "StackLayout" | "SwipeView" => Self::Stack,
            "Flow" => Self::Flow,
            _ => return None,
        })
    }

    fn is_layout(self) -> bool {
        matches!(
            self,
            Self::RowLayout | Self::ColumnLayout | Self::GridLayout | Self::Stack | Self::TabBar
        )
    }
}

/// The height a Group Box's title takes above its frame.
pub const GROUP_BOX_TITLE: f64 = 18.;

/// A layout child's size hints along one axis.
#[derive(Clone, Copy, Debug)]
struct Hint {
    preferred: f64,
    minimum: f64,
    maximum: f64,
    fill: bool,
}

impl Hint {
    fn clamp(&self, len: f64) -> f64 {
        len.min(self.maximum).max(self.minimum)
    }
}

/// Where a grid child asks to go: an explicit `Layout.row` and `Layout.column`, if set,
/// and how many rows and columns it spans.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CellRequest {
    pub row: Option<usize>,
    pub column: Option<usize>,
    pub row_span: usize,
    pub column_span: usize,
}

/// Places grid children in cells, as GridLayout does: children with an explicit row and
/// column go there; the rest flow into the next free cells, along rows of `columns`
/// (or, flowing top to bottom, down columns of `rows`). Returns `(row, column, row span,
/// column span)` for each child.
pub(crate) fn grid_cells(
    requests: &[CellRequest],
    columns: usize,
    rows: usize,
    top_to_bottom: bool,
) -> Vec<(usize, usize, usize, usize)> {
    let mut taken: HashSet<(usize, usize)> = HashSet::new();
    let (mut r, mut c) = (0usize, 0usize);
    let limit = if top_to_bottom {
        rows.max(1)
    } else {
        columns.max(1)
    };
    let mut out = Vec::with_capacity(requests.len());
    for req in requests {
        let (rs, cs) = (req.row_span.max(1), req.column_span.max(1));
        let fits = |r: usize, c: usize, taken: &HashSet<(usize, usize)>| {
            (0..rs).all(|i| (0..cs).all(|j| !taken.contains(&(r + i, c + j))))
        };
        let (row, column) = match (req.row, req.column) {
            (Some(row), Some(column)) => (row, column),
            (row, column) => {
                if let Some(row) = row {
                    r = row;
                }
                if let Some(column) = column {
                    c = column;
                }
                // The next free cell along the flow.
                loop {
                    let along = if top_to_bottom { r } else { c };
                    let span = if top_to_bottom { rs } else { cs };
                    if along + span > limit && along > 0 {
                        if top_to_bottom {
                            r = 0;
                            c += 1;
                        } else {
                            c = 0;
                            r += 1;
                        }
                        continue;
                    }
                    if fits(r, c, &taken) {
                        break;
                    }
                    if top_to_bottom {
                        r += 1;
                    } else {
                        c += 1;
                    }
                }
                (r, c)
            }
        };
        for i in 0..rs {
            for j in 0..cs {
                taken.insert((row + i, column + j));
            }
        }
        out.push((row, column, rs, cs));
        if top_to_bottom {
            r = row + rs;
            c = column;
        } else {
            r = row;
            c = column + cs;
        }
    }
    out
}

/// Lays out `hints` along one axis in `available` space (or at their preferred sizes when
/// `None`), sharing extra or missing space among the children that fill. Returns each
/// child's start and length, and the total length used.
fn distribute(hints: &[Hint], available: Option<f64>, spacing: f64) -> (Vec<(f64, f64)>, f64) {
    let gaps = spacing * hints.len().saturating_sub(1) as f64;
    let preferred: f64 = hints.iter().map(|h| h.preferred).sum::<f64>() + gaps;
    let fillers = hints.iter().filter(|h| h.fill).count();
    let share = match available {
        Some(available) if fillers > 0 => (available - preferred) / fillers as f64,
        _ => 0.,
    };
    let mut out = Vec::with_capacity(hints.len());
    let mut pos = 0.;
    for hint in hints {
        let len = if hint.fill {
            hint.clamp(hint.preferred + share)
        } else {
            hint.preferred
        };
        out.push((pos, len));
        pos += len + spacing;
    }
    (out, (pos - spacing).max(0.))
}

impl Evaluator<'_> {
    fn arranger(&self, id: ItemId) -> Option<Arranger> {
        Arranger::of(&self.doc.item(id)?.type_name)
    }

    /// Where a Repeater's delegates go, relative to the Repeater: one after another along
    /// a Row or Column parent (with its spacing), in cells of a Grid parent, else at their
    /// own `x` and `y`.
    pub fn repeater_cells(&self, id: ItemId) -> Vec<Rect> {
        let Some(item) = self.doc.item(id) else {
            return Vec::new();
        };
        if item.type_name != "Repeater" {
            return Vec::new();
        }
        let Some(base) = self.doc.delegate_document(id) else {
            return Vec::new();
        };
        let boxes: Vec<Rect> = self
            .model_rows(id)
            .into_iter()
            .map(|row| {
                let mut delegate = base.clone();
                let mut globals = (**delegate.globals()).clone();
                globals.extend(row);
                delegate.set_globals(std::sync::Arc::new(globals));
                let eval = Evaluator::with_measure(&delegate, None, self.measure);
                eval.geometry(delegate.root())
            })
            .collect();
        let parent = item.parent;
        let spacing = parent.and_then(|p| self.num(p, "spacing")).unwrap_or(0.);
        let mut cursor = 0.;
        match parent.and_then(|p| self.arranger(p)) {
            Some(Arranger::Row | Arranger::RowLayout) => boxes
                .into_iter()
                .map(|b| {
                    let at = cursor;
                    cursor += b.size.x + spacing;
                    Rect {
                        origin: Vec2 { x: at, y: 0. },
                        size: b.size,
                    }
                })
                .collect(),
            Some(Arranger::Column | Arranger::ColumnLayout) => boxes
                .into_iter()
                .map(|b| {
                    let at = cursor;
                    cursor += b.size.y + spacing;
                    Rect {
                        origin: Vec2 { x: 0., y: at },
                        size: b.size,
                    }
                })
                .collect(),
            Some(Arranger::Grid | Arranger::GridLayout) => {
                let columns = parent
                    .and_then(|p| self.num(p, "columns"))
                    .filter(|c| *c >= 1.)
                    .unwrap_or(4.) as usize;
                let (cw, ch) = boxes
                    .iter()
                    .fold((0f64, 0f64), |(w, h), b| (w.max(b.size.x), h.max(b.size.y)));
                boxes
                    .into_iter()
                    .enumerate()
                    .map(|(i, b)| Rect {
                        origin: Vec2 {
                            x: (i % columns) as f64 * (cw + spacing),
                            y: (i / columns) as f64 * (ch + spacing),
                        },
                        size: b.size,
                    })
                    .collect()
            }
            // In a Flow, its delegates wrap at the Flow's width.
            Some(Arranger::Flow) => {
                let parent = parent.expect("a Flow is the parent");
                let horizontal = !self
                    .raw(parent, "flow")
                    .to_text()
                    .ends_with("TopToBottom");
                let sides = if horizontal {
                    ["left", "right"]
                } else {
                    ["top", "bottom"]
                };
                let padding: f64 = sides
                    .iter()
                    .map(|side| {
                        self.num(parent, &format!("{side}Padding"))
                            .or_else(|| self.num(parent, "padding"))
                            .unwrap_or(0.)
                    })
                    .sum();
                let limit = self.guarded(
                    (parent, "flow-limit", ""),
                    || f64::INFINITY,
                    || self.axis(parent, horizontal).1,
                ) - padding;
                let sizes: Vec<Vec2> = boxes.iter().map(|b| b.size).collect();
                let (origins, _) = flow_positions(&sizes, limit, spacing, horizontal);
                boxes
                    .into_iter()
                    .zip(origins)
                    .map(|(b, origin)| Rect {
                        origin,
                        size: b.size,
                    })
                    .collect()
            }
            _ => boxes,
        }
    }

    /// Whether `id` is a positioner or layout (`Row`, `ColumnLayout`, ...) that places its
    /// children, so anchors and positions on them have no effect.
    pub fn arranges_children(&self, id: ItemId) -> bool {
        self.arranger(id).is_some()
    }

    fn num(&self, id: ItemId, prop: &str) -> Option<f64> {
        self.raw(id, prop).as_number()
    }

    /// A Text item's font.
    pub fn font(&self, id: ItemId) -> Font {
        let pixel_size = if !self.is_declared(id, "font.pixelSize") {
            self.num(id, "font.pointSize")
                .map(|pt| (pt * 4. / 3.).round())
        } else {
            None
        }
        .or_else(|| self.num(id, "font.pixelSize"))
        .unwrap_or(14.)
        .max(1.);
        let weight_bold = self.font_weight(id) >= 600;
        Font {
            family: self
                .raw(id, "font.family")
                .as_text()
                .filter(|family| !family.is_empty()),
            pixel_size,
            bold: self.raw(id, "font.bold").truthy() || weight_bold,
            italic: self.raw(id, "font.italic").truthy(),
        }
    }

    /// A text item's `font.weight` as a CSS weight, 400 when it sets none.
    pub fn font_weight(&self, id: ItemId) -> u16 {
        let name = match self.raw(id, "font.weight") {
            Value::Enum(name) | Value::String(name) => name,
            Value::Number(n) => return (n as u16).clamp(1, 1000),
            _ => return 400,
        };
        match name.strip_prefix("Font.").unwrap_or(&name) {
            "Thin" => 100,
            "ExtraLight" => 200,
            "Light" => 300,
            "Medium" => 500,
            "DemiBold" => 600,
            "Bold" => 700,
            "ExtraBold" => 800,
            "Black" => 900,
            _ => 400,
        }
    }

    /// The text a text item shows: its `text` with any markup taken out, and the styled
    /// ranges, by its `textFormat`. TextInput and TextEdit default to plain text.
    pub fn display_text(&self, id: ItemId) -> crate::rich_text::Styled {
        let text = self.raw(id, "text").as_text().unwrap_or_default();
        let type_name = self.doc.item(id).map(|item| item.type_name.as_str());
        if type_name == Some("TextInput") {
            let echo = self.enum_name(id, "echoMode").unwrap_or_default();
            let text = match echo.rsplit('.').next().unwrap_or_default() {
                "Password" | "PasswordEchoOnEdit" => "\u{25cf}".repeat(text.chars().count()),
                "NoEcho" => String::new(),
                _ => text,
            };
            return crate::rich_text::Styled {
                text,
                spans: Vec::new(),
            };
        }
        let format = self.enum_name(id, "textFormat").unwrap_or_else(|| {
            match type_name {
                Some("Text" | "Label") => "AutoText",
                _ => "PlainText",
            }
            .into()
        });
        let format = format.rsplit('.').next().unwrap_or_default();
        crate::rich_text::styled(&text, format).unwrap_or(crate::rich_text::Styled {
            text,
            spans: Vec::new(),
        })
    }

    /// Whether a Text item wraps its lines.
    pub fn wraps(&self, id: ItemId) -> bool {
        self.enum_name(id, "wrapMode")
            .is_some_and(|mode| mode != "NoWrap")
    }

    /// The size an item has when nothing sets it: a Text's text extent, a positioner's
    /// content, a control's usual size. `width` is the Text wrap width, if known.
    pub(super) fn implicit_size(&self, id: ItemId, width: Option<f64>) -> Vec2 {
        // A declared `implicitWidth: 38` wins over the type's own, as in Qt.
        let declared = |prop: &str| {
            self.is_declared(id, prop)
                .then(|| self.num(id, prop))
                .flatten()
        };
        let (w, h) = (declared("implicitWidth"), declared("implicitHeight"));
        if let (Some(x), Some(y)) = (w, h) {
            return Vec2 { x, y };
        }
        let natural = self.natural_size(id, width);
        Vec2 {
            x: w.unwrap_or(natural.x),
            y: h.unwrap_or(natural.y),
        }
    }

    fn natural_size(&self, id: ItemId, width: Option<f64>) -> Vec2 {
        let Some(item) = self.doc.item(id) else {
            return Vec2::default();
        };
        let declared_or_default = |prop: &str| self.num(id, prop).unwrap_or(0.);
        match item.type_name.as_str() {
            "Text" | "Label" | "TextEdit" | "TextInput" => {
                let font = self.font(id);
                let text = self.display_text(id).text;
                let wrap = width.filter(|_| self.wraps(id));
                let size = self.measure.measure(&text, &font, wrap);
                Vec2 {
                    x: size.x,
                    y: size.y.max(font.line_height()),
                }
            }
            "Button" => {
                let text = self.raw(id, "text").as_text().unwrap_or_default();
                let font = Font {
                    family: None,
                    pixel_size: 14.,
                    bold: false,
                    italic: false,
                };
                let size = self.measure.measure(&text, &font, None);
                Vec2 {
                    x: size.x + 24.,
                    y: 40.,
                }
            }
            "TextField" => Vec2 { x: 200., y: 40. },
            "LayoutItemProxy" => match self.proxy_target(id) {
                Some(target) => self.size(target),
                None => Vec2::default(),
            },
            // An image is as big as its picture, or its `sourceSize`, as in Qt.
            "Image" | "AnimatedImage" | "BorderImage" if !self.is_declared(id, "implicitWidth") => {
                let source = self.raw(id, "source").as_text().unwrap_or_default();
                let pixels = self.measure.image_size(&source).unwrap_or_default();
                let sw = self.num(id, "sourceSize.width").unwrap_or(0.);
                let sh = self.num(id, "sourceSize.height").unwrap_or(0.);
                let (x, y) = match (sw > 0., sh > 0.) {
                    (true, true) => (sw, sh),
                    (true, false) if pixels.x > 0. => (sw, pixels.y * sw / pixels.x),
                    (false, true) if pixels.y > 0. => (pixels.x * sh / pixels.y, sh),
                    _ => (pixels.x, pixels.y),
                };
                Vec2 { x, y }
            }
            // A Repeater takes the room its delegates fill, so a positioner places what
            // follows it after them.
            "Repeater" => self
                .repeater_cells(id)
                .iter()
                .fold(Vec2::default(), |size, cell| Vec2 {
                    x: size.x.max(cell.origin.x + cell.size.x),
                    y: size.y.max(cell.origin.y + cell.size.y),
                }),
            name if crate::controls::implicit_size(name, 0.).is_some() => {
                let text = if crate::controls::has_text(name) {
                    let text = self.raw(id, "text").as_text().unwrap_or_default();
                    let font = Font {
                        family: None,
                        pixel_size: 14.,
                        bold: false,
                        italic: false,
                    };
                    if text.is_empty() {
                        0.
                    } else {
                        self.measure.measure(&text, &font, None).x
                    }
                } else {
                    0.
                };
                crate::controls::implicit_size(name, text).unwrap_or_default()
            }
            _ if self.arranger(id).is_some() => self.arrange_contents(id, None).1,
            "Frame" | "Pane" | "GroupBox" | "Page" | "ScrollView" | "Control" | "GroupItem"
            | "Popup" | "Dialog" | "Menu" | "Drawer" => {
                let [l, t, r, b] = self.content_inset(id);
                // A container with one child fits that child's implicit size, as Qt's
                // Pane does; otherwise it wraps what its children reach.
                let visual: Vec<ItemId> = item
                    .children
                    .iter()
                    .copied()
                    .filter(|c| self.doc.type_info(*c).is_none_or(|info| info.visual))
                    .collect();
                let bounds = match visual.as_slice() {
                    [only] if item.type_name != "GroupItem" => {
                        let declared = |prop: &str| {
                            self.is_declared(*only, prop)
                                .then(|| self.num(*only, prop))
                                .flatten()
                        };
                        let implicit = self.implicit_size(*only, None);
                        Vec2 {
                            x: declared("width").unwrap_or(implicit.x),
                            y: declared("height").unwrap_or(implicit.y),
                        }
                    }
                    _ => self.children_rect(id),
                };
                Vec2 {
                    x: bounds.x + l + r,
                    y: bounds.y + t + b,
                }
            }
            // A component instance is as big as its component's root.
            _ if self
                .doc
                .type_info(id)
                .is_some_and(crate::components::is_component) =>
            {
                self.instance_size(id).unwrap_or_else(|| Vec2 {
                    x: declared_or_default("width"),
                    y: declared_or_default("height"),
                })
            }
            _ => Vec2 {
                x: declared_or_default("implicitWidth"),
                y: declared_or_default("implicitHeight"),
            },
        }
    }

    /// The item's own width or height: declared, else implicit. Axes are separate, as in
    /// QML, so a Column's height can depend on children whose width is `parent.width`.
    fn size_axis(&self, id: ItemId, horizontal: bool) -> f64 {
        if let Some(len) = self.sizes.borrow().get(&(id, horizontal)) {
            return *len;
        }
        let prop = if horizontal { "width" } else { "height" };
        let loops = self.loops_now();
        let len = self.guarded(
            (id, "size", prop),
            || 0.,
            || {
                if self.is_declared(id, prop) {
                    if let Some(len) = self.num(id, prop) {
                        return len;
                    }
                }
                if horizontal {
                    self.implicit_size(id, None).x
                } else {
                    // Wrapped text is as tall as its lines at its final width.
                    let width = self.wraps(id).then(|| self.axis(id, true).1);
                    self.implicit_size(id, width).y
                }
            },
        );
        if self.keeps(loops) {
            self.sizes.borrow_mut().insert((id, horizontal), len);
        }
        len
    }

    fn size(&self, id: ItemId) -> Vec2 {
        Vec2 {
            x: self.size_axis(id, true),
            y: self.size_axis(id, false),
        }
    }

    /// The item's box in its parent's coordinates, after anchors and layouts. The root is
    /// always at the origin.
    pub fn geometry(&self, id: ItemId) -> Rect {
        let (x, width) = self.axis(id, true);
        let (y, height) = self.axis(id, false);
        Rect {
            origin: Vec2 { x, y },
            size: Vec2 {
                x: width,
                y: height,
            },
        }
    }

    /// The item's position and length along one axis, in its parent's coordinates.
    pub(super) fn axis(&self, id: ItemId, horizontal: bool) -> (f64, f64) {
        if let Some(axis) = self.geometry.borrow().get(&(id, horizontal)) {
            return *axis;
        }
        let (pos_prop, len_prop) = if horizontal {
            ("x", "width")
        } else {
            ("y", "height")
        };
        let loops = self.loops_now();
        let axis = self.guarded(
            (id, "geometry", len_prop),
            || {
                (
                    self.num(id, pos_prop).unwrap_or(0.),
                    self.size_axis(id, horizontal),
                )
            },
            || self.compute_axis(id, horizontal),
        );
        if self.keeps(loops) {
            self.geometry.borrow_mut().insert((id, horizontal), axis);
        }
        axis
    }

    /// The item's box relative to the root's top-left corner.
    pub fn scene_rect(&self, id: ItemId) -> Rect {
        let mut rect = self.geometry(id);
        let mut current = self.doc.item(id).and_then(|item| item.parent);
        while let Some(ancestor) = current {
            let offset = self.content_offset(ancestor);
            rect.origin.x += offset.x;
            rect.origin.y += offset.y;
            if ancestor == self.doc.root() {
                break;
            }
            let geometry = self.geometry(ancestor);
            rect.origin.x += geometry.origin.x;
            rect.origin.y += geometry.origin.y;
            current = self.doc.item(ancestor).and_then(|item| item.parent);
        }
        rect
    }

    /// How far the children placed by `x`, `y`, `width` and `height` reach, from the
    /// item's content origin: QtQuick's `childrenRect` size. Anchored children follow
    /// the item's size rather than set it, so they are left out.
    fn children_rect(&self, id: ItemId) -> Vec2 {
        let Some(item) = self.doc.item(id) else {
            return Vec2::default();
        };
        let mut out = Vec2::default();
        for child in &item.children {
            if !self.doc.type_info(*child).is_none_or(|info| info.visual)
                || self.doc.has_file_bindings(*child, "anchors.")
                || !self.visible(*child)
            {
                continue;
            }
            let x = self.num(*child, "x").unwrap_or(0.);
            let y = self.num(*child, "y").unwrap_or(0.);
            let size = self.size(*child);
            out.x = out.x.max(x + size.x);
            out.y = out.y.max(y + size.y);
        }
        out
    }

    /// The padding a container control (Frame, Pane, Group Box, Page, Scroll View,
    /// Control) keeps between its edges and its content, as `[left, top, right, bottom]`:
    /// its `padding` and side paddings, else the Basic style's. A Group Box's title sits
    /// in its top padding. Other items have none.
    pub fn content_inset(&self, id: ItemId) -> [f64; 4] {
        let Some(item) = self.doc.item(id) else {
            return [0.; 4];
        };
        let default = match item.type_name.as_str() {
            "Frame" | "Pane" | "GroupBox" | "Popup" | "Dialog" => 12.,
            "Menu" | "Drawer" => 0.,
            "Page" | "ScrollView" | "Control" => 0.,
            "ApplicationWindow" => {
                let [menu, header, footer] = self.bars(id);
                return [0., menu + header, 0., footer];
            }
            _ => return [0.; 4],
        };
        let padding = self.num(id, "padding").unwrap_or(default);
        let side = |name: &str| {
            self.is_declared(id, name)
                .then(|| self.num(id, name))
                .flatten()
                .unwrap_or(padding)
        };
        let mut top = side("topPadding");
        let mut bottom = side("bottomPadding");
        if item.type_name == "Page" {
            let [_, header, footer] = self.bars(id);
            top += header;
            bottom += footer;
        }
        if matches!(item.type_name.as_str(), "GroupBox" | "Dialog")
            && !self.is_declared(id, "topPadding")
            && !self.raw(id, "title").to_text().is_empty()
        {
            top += GROUP_BOX_TITLE + crate::controls::SPACING;
        }
        [
            side("leftPadding"),
            top,
            side("rightPadding"),
            bottom,
        ]
    }

    /// A window's or page's `menuBar`, `header` or `footer` as a document of its own,
    /// which sees the values of this file's named items, such as `window.title`.
    pub fn bar_document(&self, id: ItemId, name: &str) -> Option<SceneDocument> {
        self.doc.slot(id, name)?;
        let key = (id, name.to_string());
        if let Some(part) = self.parts.borrow().get(&key) {
            return part.clone();
        }
        let part = self.guarded((id, "part", name), || None, || self.make_part(id, name));
        self.parts.borrow_mut().insert(key, part.clone());
        part
    }

    fn make_part(&self, id: ItemId, name: &str) -> Option<SceneDocument> {
        let mut bar = self.doc.slot_document(id, name)?;
        let mut globals = (**self.doc.globals()).clone();
        for item in self.doc.items().filter(|item| !item.name.is_empty()) {
            let Some(info) = self.doc.type_info(item.id) else {
                continue;
            };
            for spec in &info.props {
                if !self.is_declared(item.id, spec.name) {
                    continue;
                }
                if let Some(value) =
                    super::to_prop_value(spec.kind, self.value(item.id, spec.name))
                {
                    globals.insert(format!("{}.{}", item.name, spec.name), value);
                }
            }
        }
        bar.set_globals(std::sync::Arc::new(globals));
        Some(bar)
    }

    /// The heights of a window's or page's `menuBar`, `header` and `footer`: each its own
    /// height, or what its contents need, and 0 when it has none.
    pub fn bars(&self, id: ItemId) -> [f64; 3] {
        if let Some(bars) = self.bars.borrow().get(&id) {
            return *bars;
        }
        let height = |name: &str| {
            self.bar_document(id, name).map_or(0., |bar| {
                let eval = Evaluator::with_measure(&bar, None, self.measure);
                eval.geometry(bar.root()).size.y.max(0.)
            })
        };
        let bars = [height("menuBar"), height("header"), height("footer")];
        self.bars.borrow_mut().insert(id, bars);
        bars
    }

    /// How far an item's children are moved from where they are placed: a Flickable
    /// scrolled to `contentX` and `contentY` shows its content moved up and left, and a
    /// container control's content sits inside its padding.
    pub fn content_offset(&self, id: ItemId) -> Vec2 {
        let flickable = self
            .doc
            .item(id)
            .is_some_and(|item| item.type_name == "Flickable");
        if !flickable {
            let [left, top, ..] = self.content_inset(id);
            return Vec2 { x: left, y: top };
        }
        Vec2 {
            x: -self.num(id, "contentX").unwrap_or(0.),
            y: -self.num(id, "contentY").unwrap_or(0.),
        }
    }

    fn compute_axis(&self, id: ItemId, horizontal: bool) -> (f64, f64) {
        if let Some(axis) = self.proxied_axis(id, horizontal) {
            return axis;
        }
        // An item whose anchors stretch it gets its length from them; its own size is
        // not worked out, since a Column's comes from children that may read it.
        let stretched = {
            let set = |name: &str| self.doc.file_binding(id, &format!("anchors.{name}")).is_some();
            let (start, end) = if horizontal { ("left", "right") } else { ("top", "bottom") };
            set("fill") || (set(start) && set(end))
        };
        let parent_arranges = self
            .doc
            .item(id)
            .and_then(|item| item.parent)
            .is_some_and(|parent| self.arranger(parent).is_some());
        let mut len = if stretched && !parent_arranges && id != self.doc.root() {
            0.
        } else {
            self.size_axis(id, horizontal)
        };
        let Some(parent) = self
            .doc
            .item(id)
            .and_then(|item| item.parent)
            .filter(|_| id != self.doc.root())
        else {
            return (0., len);
        };
        let pos_prop = if horizontal { "x" } else { "y" };
        let mut pos = self.num(id, pos_prop).unwrap_or(0.);

        let placement = self
            .arranger(parent)
            .and_then(|_| self.arrange(parent).get(&id).copied())
            .unwrap_or_default();
        let (placed_pos, placed_len) = if horizontal {
            (placement.x, placement.width)
        } else {
            (placement.y, placement.height)
        };
        pos = placed_pos.unwrap_or(pos);
        len = placed_len.unwrap_or(len);
        if let Some((slot_pos, slot_len)) = self.control_slot(id, parent, horizontal) {
            return (slot_pos, slot_len);
        }
        // Anchors apply on axes the parent does not manage.
        if placed_pos.is_none() {
            self.anchor_axis(id, parent, horizontal, &mut pos, &mut len);
        }
        (pos, len)
    }

    /// The size of a component instance that passes its component's own properties,
    /// worked out by running the component with them, as a `NumberPad` whose
    /// `implicitWidth` depends on its `isPortraitMode`. `None` for other instances.
    fn instance_size(&self, id: ItemId) -> Option<Vec2> {
        if let Some(size) = self.instances.borrow().get(&id) {
            return *size;
        }
        let size = self.guarded((id, "instance", ""), || None, || self.run_instance(id));
        self.instances.borrow_mut().insert(id, size);
        size
    }

    fn run_instance(&self, id: ItemId) -> Option<Vec2> {
        use std::cell::Cell;
        thread_local! {
            static DEPTH: Cell<usize> = const { Cell::new(0) };
        }
        let info = self.doc.type_info(id)?;
        let passed: Vec<&crate::PropSpec> = info
            .props
            .iter()
            .filter(|spec| spec.group == "Component" && self.is_declared(id, spec.name))
            .collect();
        // A width given without a height (or the other way) is passed too, since the
        // component's other side may follow it, as a Column of rows `width: root.width`.
        let sides: Vec<&str> = ["width", "height"]
            .into_iter()
            .filter(|prop| self.is_declared(id, prop))
            .collect();
        if (passed.is_empty() && sides.len() != 1) || DEPTH.with(Cell::get) >= 4 {
            return None;
        }
        let mut file = match self.doc.inline_component(info.name) {
            Some(file) => file,
            None => {
                let text = self.doc.types().source(info.name)?;
                SceneDocument::from_qml_with_types(text, self.doc.types_arc())
                    .ok()?
                    .document
            }
        };
        file.set_globals(self.doc.globals().clone());
        let root = file.root();
        let mut inner = Evaluator::with_measure(&file, None, self.measure);
        for spec in passed {
            let Some(value) = super::to_prop_value(spec.kind, self.value(id, spec.name)) else {
                continue;
            };
            inner = match crate::components::alias_target(&file, spec.name) {
                Some((target, prop)) => inner.with_override(target, &prop, value),
                None => inner.with_override(root, spec.name, value),
            };
        }
        for prop in sides {
            let horizontal = prop == "width";
            let len = self.size_axis(id, horizontal);
            inner = inner.with_override(root, prop, crate::PropValue::Number(len));
        }
        DEPTH.with(|d| d.set(d.get() + 1));
        let size = inner.geometry(root).size;
        DEPTH.with(|d| d.set(d.get() - 1));
        Some(size)
    }

    /// The item a `LayoutItemProxy` stands in for: the one its `target` names.
    pub(super) fn proxy_target(&self, id: ItemId) -> Option<ItemId> {
        let item = self.doc.item(id)?;
        if item.type_name.rsplit('.').next() != Some("LayoutItemProxy") {
            return None;
        }
        let name = self.doc.file_binding(id, "target")?.source.trim().to_string();
        self.doc.find_by_name(&name).map(|target| target.id)
    }

    /// Where a proxy's layout attached property `prop` is read: the proxy when it sets
    /// it, else its target, as Qt does. Other items read their own.
    fn attached_of(&self, child: ItemId, prop: &str) -> ItemId {
        match self.proxy_target(child) {
            Some(target) if !self.is_declared(child, prop) => target,
            _ => child,
        }
    }

    /// An item placed by a shown `LayoutItemProxy` takes the proxy's box, in its own
    /// parent's coordinates.
    fn proxied_axis(&self, id: ItemId, horizontal: bool) -> Option<(f64, f64)> {
        let name = &self.doc.item(id)?.name;
        if name.is_empty() {
            return None;
        }
        let parent = self.doc.item(id)?.parent?;
        let proxy = self.doc.flatten().into_iter().map(|(p, _)| p).find(|p| {
            self.proxy_target(*p) == Some(id) && self.shown(*p)
        })?;
        let rect = self.scene_rect(proxy);
        let base = self.scene_rect(parent);
        let offset = self.content_offset(parent);
        Some(if horizontal {
            (rect.origin.x - base.origin.x - offset.x, rect.size.x)
        } else {
            (rect.origin.y - base.origin.y - offset.y, rect.size.y)
        })
    }

    /// Whether `id` and every item above it are visible.
    fn shown(&self, id: ItemId) -> bool {
        let mut current = Some(id);
        while let Some(at) = current {
            if !self.visible(at) {
                return false;
            }
            current = self.doc.item(at).and_then(|item| item.parent);
        }
        true
    }

    /// Where a control places the child it names as its `background` or `contentItem`,
    /// as custom controls built on Qt Quick Templates do (`background: buttonBackground`):
    /// the background fills the control and the content item fills it inside its
    /// paddings, on each axis the child does not size itself.
    fn control_slot(&self, id: ItemId, parent: ItemId, horizontal: bool) -> Option<(f64, f64)> {
        let name = &self.doc.item(id)?.name;
        let names = |prop: &str| {
            self.doc
                .file_binding(parent, prop)
                .is_some_and(|expr| expr.source.trim() == name)
        };
        let len_prop = if horizontal { "width" } else { "height" };
        // The parent's size is read only for the child it places, since reading it for
        // every child would make a parent sized by its children depend on itself.
        if names("background") {
            if self.is_declared(id, len_prop) {
                return None;
            }
            return Some((0., self.axis(parent, horizontal).1));
        }
        if !names("contentItem") {
            return None;
        }
        let parent_len = self.axis(parent, horizontal).1;
        let padding = self.num(parent, "padding").unwrap_or(0.);
        let side = |prop: &str| {
            self.is_declared(parent, prop)
                .then(|| self.num(parent, prop))
                .flatten()
                .unwrap_or(padding)
        };
        let (start, end) = if horizontal {
            (side("leftPadding"), side("rightPadding"))
        } else {
            (side("topPadding"), side("bottomPadding"))
        };
        Some((start, (parent_len - start - end).max(0.)))
    }

    /// Where an anchor line of `target` is, in `parent`'s coordinates.
    fn line_position(&self, target: ItemId, line: AnchorLine, parent: ItemId) -> Option<f64> {
        let horizontal = matches!(
            line,
            AnchorLine::Left | AnchorLine::Right | AnchorLine::HorizontalCenter
        );
        let (start, len) = if target == parent {
            // Inside a container control, `parent` is its content area.
            let [l, t, r, b] = self.content_inset(parent);
            let inset = if horizontal { l + r } else { t + b };
            (0., (self.axis(parent, horizontal).1 - inset).max(0.))
        } else if self.doc.item(target)?.parent == Some(parent) {
            self.axis(target, horizontal)
        } else {
            let rect = self.scene_rect(target);
            let parent_origin = if parent == self.doc.root() {
                Vec2::default()
            } else {
                self.scene_rect(parent).origin
            };
            if horizontal {
                (rect.origin.x - parent_origin.x, rect.size.x)
            } else {
                (rect.origin.y - parent_origin.y, rect.size.y)
            }
        };
        Some(match line {
            AnchorLine::Left | AnchorLine::Top => start,
            AnchorLine::Right | AnchorLine::Bottom => start + len,
            AnchorLine::HorizontalCenter | AnchorLine::VerticalCenter => start + len / 2.,
        })
    }

    /// Applies `anchors.*` along one axis.
    fn anchor_axis(
        &self,
        id: ItemId,
        parent: ItemId,
        horizontal: bool,
        pos: &mut f64,
        len: &mut f64,
    ) {
        if !self.doc.has_file_bindings(id, "anchors.") {
            return;
        }
        let (start_name, end_name, center_name, offset_name) = if horizontal {
            (
                "left",
                "right",
                "horizontalCenter",
                "horizontalCenterOffset",
            )
        } else {
            ("top", "bottom", "verticalCenter", "verticalCenterOffset")
        };
        let margin = |side: &str| {
            self.num(id, &format!("anchors.{side}Margin"))
                .or_else(|| self.num(id, "anchors.margins"))
                .unwrap_or(0.)
        };
        let line = |name: &str| match self.raw(id, &format!("anchors.{name}")) {
            Value::Anchor(target, line) => self.line_position(target, line, parent),
            _ => None,
        };
        let item_lines = |target_value: Value| match target_value {
            Value::Item(target) => {
                let (start, end, center) = if horizontal {
                    (
                        AnchorLine::Left,
                        AnchorLine::Right,
                        AnchorLine::HorizontalCenter,
                    )
                } else {
                    (
                        AnchorLine::Top,
                        AnchorLine::Bottom,
                        AnchorLine::VerticalCenter,
                    )
                };
                Some((
                    self.line_position(target, start, parent)?,
                    self.line_position(target, end, parent)?,
                    self.line_position(target, center, parent)?,
                ))
            }
            _ => None,
        };
        if let Some((start, end, _)) = item_lines(self.raw(id, "anchors.fill")) {
            *pos = start + margin(start_name);
            *len = (end - margin(end_name) - *pos).max(0.);
            return;
        }
        if let Some((_, _, center)) = item_lines(self.raw(id, "anchors.centerIn")) {
            *pos = center - *len / 2.
                + self
                    .num(id, &format!("anchors.{offset_name}"))
                    .unwrap_or(0.);
            return;
        }
        let start = line(start_name).map(|p| p + margin(start_name));
        let end = line(end_name).map(|p| p - margin(end_name));
        match (start, end) {
            (Some(start), Some(end)) => {
                *pos = start;
                *len = (end - start).max(0.);
            }
            (Some(start), None) => *pos = start,
            (None, Some(end)) => *pos = end - *len,
            (None, None) => {
                if let Some(center) = line(center_name) {
                    *pos = center - *len / 2.
                        + self
                            .num(id, &format!("anchors.{offset_name}"))
                            .unwrap_or(0.);
                }
            }
        }
    }

    /// The children a positioner or layout places: visible ones, and for positioners only
    /// those with a size.
    fn arranged_children(&self, id: ItemId, arranger: Arranger) -> Vec<ItemId> {
        let Some(item) = self.doc.item(id) else {
            return Vec::new();
        };
        item.children
            .iter()
            .copied()
            .filter(|child| self.visible(*child))
            .filter(|child| {
                arranger.is_layout() || {
                    let size = self.size(*child);
                    size.x > 0. && size.y > 0.
                }
            })
            .collect()
    }

    fn hint(&self, child: ItemId, horizontal: bool) -> Hint {
        let (axis, size) = if horizontal {
            ("Width", self.size(child).x)
        } else {
            ("Height", self.size(child).y)
        };
        let attached = |name: &str| {
            let prop = format!("Layout.{name}{axis}");
            self.num(self.attached_of(child, &prop), &prop)
        };
        let minimum = attached("minimum").unwrap_or(0.);
        let maximum = attached("maximum").unwrap_or(f64::INFINITY).max(minimum);
        let preferred = attached("preferred").filter(|p| *p >= 0.).unwrap_or(size);
        // Margins add to what the child asks for; the child sits inside them.
        let (lead, trail) = self.margins(child, horizontal);
        let extra = lead + trail;
        Hint {
            preferred: preferred.min(maximum).max(minimum) + extra,
            minimum: minimum + extra,
            maximum: maximum + extra,
            fill: {
                let prop = format!("Layout.fill{axis}");
                self.raw(self.attached_of(child, &prop), &prop).truthy()
            },
        }
    }

    /// A layout child's `Layout.margins` (or side margins) before and after it on one
    /// axis.
    fn margins(&self, child: ItemId, horizontal: bool) -> (f64, f64) {
        let all_from = self.attached_of(child, "Layout.margins");
        let all = self.num(all_from, "Layout.margins").unwrap_or(0.);
        let side = |name: &str| {
            let prop = format!("Layout.{name}Margin");
            let from = self.attached_of(child, &prop);
            self.is_declared(from, &prop)
                .then(|| self.num(from, &prop))
                .flatten()
                .unwrap_or(all)
        };
        if horizontal {
            (side("left"), side("right"))
        } else {
            (side("top"), side("bottom"))
        }
    }

    /// A placement that includes the child's margins, moved and shrunk to the child.
    fn inset_by_margins(&self, child: ItemId, p: Placement) -> Placement {
        let (l, r) = self.margins(child, true);
        let (t, b) = self.margins(child, false);
        Placement {
            x: p.x.map(|x| x + l),
            y: p.y.map(|y| y + t),
            width: p.width.map(|w| (w - l - r).max(0.)),
            height: p.height.map(|h| (h - t - b).max(0.)),
        }
    }

    /// Where a layout puts a child of `len` in a cell of `cell` along one axis.
    fn align(&self, child: ItemId, horizontal: bool, cell: f64, len: f64) -> f64 {
        let alignment = self
            .raw(self.attached_of(child, "Layout.alignment"), "Layout.alignment")
            .to_text();
        let has = |name: &str| alignment.split('|').any(|part| part == name);
        let (start, end, center) = if horizontal {
            ("AlignLeft", "AlignRight", "AlignHCenter")
        } else {
            ("AlignTop", "AlignBottom", "AlignVCenter")
        };
        if has(start) {
            0.
        } else if has(end) {
            cell - len
        } else if has(center) || has("AlignCenter") || !horizontal {
            // Layouts center vertically and start on the left by default.
            (cell - len) / 2.
        } else {
            0.
        }
    }

    fn arrange(&self, id: ItemId) -> Rc<HashMap<ItemId, Placement>> {
        if let Some(arranged) = self.arranged.borrow().get(&id) {
            return arranged.clone();
        }
        let arranged = self.guarded(
            (id, "arrange", ""),
            || Rc::new(HashMap::new()),
            || {
                // A Flow is a positioner, but wraps at its own width.
                let available = self
                    .arranger(id)
                    .is_some_and(|a| a.is_layout() || a == Arranger::Flow)
                    .then(|| self.geometry(id).size);
                Rc::new(self.arrange_contents(id, available).0)
            },
        );
        self.arranged.borrow_mut().insert(id, arranged.clone());
        arranged
    }

    /// Places `id`'s children. Layouts fit them into `available` (their own size) when
    /// given; positioners ignore it. Also returns the content size, which is the
    /// container's implicit size.
    fn arrange_contents(
        &self,
        id: ItemId,
        available: Option<Vec2>,
    ) -> (HashMap<ItemId, Placement>, Vec2) {
        let Some(arranger) = self.arranger(id) else {
            return Default::default();
        };
        let children = self.arranged_children(id, arranger);
        let mut placements = HashMap::new();
        let spacing = |name: &str, default: f64| {
            self.num(id, name)
                .or_else(|| self.num(id, "spacing"))
                .unwrap_or(default)
        };
        let padding = |side: &str| {
            self.num(id, &format!("{side}Padding"))
                .or_else(|| self.num(id, "padding"))
                .unwrap_or(0.)
        };

        let content = match arranger {
            Arranger::TabBar => {
                let gap = spacing("spacing", 1.);
                let n = children.len();
                let natural =
                    children
                        .iter()
                        .map(|c| self.size(*c))
                        .fold(Vec2::default(), |a, s| Vec2 {
                            x: a.x.max(s.x),
                            y: a.y.max(s.y),
                        });
                let gaps = gap * n.saturating_sub(1) as f64;
                let each = match available {
                    Some(a) if n > 0 => ((a.x - gaps) / n as f64).max(0.),
                    _ => natural.x,
                };
                let height = available.map_or(natural.y, |a| a.y);
                for (ix, child) in children.iter().enumerate() {
                    placements.insert(
                        *child,
                        Placement {
                            x: Some(ix as f64 * (each + gap)),
                            y: Some(0.),
                            width: Some(each),
                            height: Some(height),
                        },
                    );
                }
                Vec2 {
                    x: each * n as f64 + gaps,
                    y: natural.y,
                }
            }
            Arranger::Stack => {
                let mut natural = Vec2::default();
                for child in &children {
                    let size = self.size(*child);
                    natural.x = natural.x.max(size.x);
                    natural.y = natural.y.max(size.y);
                }
                let fill = available.unwrap_or(natural);
                for child in &children {
                    placements.insert(
                        *child,
                        Placement {
                            x: Some(0.),
                            y: Some(0.),
                            width: Some(fill.x),
                            height: Some(fill.y),
                        },
                    );
                }
                natural
            }
            Arranger::Flow => {
                let horizontal = !self.raw(id, "flow").to_text().ends_with("TopToBottom");
                let (lead, cross_lead) = if horizontal {
                    (padding("left"), padding("top"))
                } else {
                    (padding("top"), padding("left"))
                };
                let (trail, cross_trail) = if horizontal {
                    (padding("right"), padding("bottom"))
                } else {
                    (padding("bottom"), padding("right"))
                };
                let declared = |prop: &str| {
                    self.is_declared(id, prop)
                        .then(|| self.num(id, prop))
                        .flatten()
                };
                let limit = match (available, horizontal) {
                    (Some(a), true) => a.x,
                    (Some(a), false) => a.y,
                    (None, true) => declared("width").unwrap_or(f64::INFINITY),
                    (None, false) => declared("height").unwrap_or(f64::INFINITY),
                } - lead
                    - trail;
                let sizes: Vec<Vec2> = children.iter().map(|c| self.size(*c)).collect();
                let (origins, extent) =
                    flow_positions(&sizes, limit, spacing("spacing", 0.), horizontal);
                for (child, origin) in children.iter().zip(origins) {
                    let (main, cross) = if horizontal {
                        (origin.x, origin.y)
                    } else {
                        (origin.y, origin.x)
                    };
                    let (x, y) = if horizontal {
                        (lead + main, cross_lead + cross)
                    } else {
                        (cross_lead + cross, lead + main)
                    };
                    placements.insert(
                        *child,
                        Placement {
                            x: Some(x),
                            y: Some(y),
                            ..Default::default()
                        },
                    );
                }
                if horizontal {
                    Vec2 {
                        x: extent.x + lead + trail,
                        y: extent.y + cross_lead + cross_trail,
                    }
                } else {
                    Vec2 {
                        x: extent.x + cross_lead + cross_trail,
                        y: extent.y + lead + trail,
                    }
                }
            }
            Arranger::Row | Arranger::Column => {
                let horizontal = arranger == Arranger::Row;
                let gap = spacing("spacing", 0.);
                let (lead, trail, cross_lead, cross_trail) = if horizontal {
                    (
                        padding("left"),
                        padding("right"),
                        padding("top"),
                        padding("bottom"),
                    )
                } else {
                    (
                        padding("top"),
                        padding("bottom"),
                        padding("left"),
                        padding("right"),
                    )
                };
                let mut pos = lead;
                let mut cross: f64 = 0.;
                for child in &children {
                    let size = self.size(*child);
                    let (main, other) = if horizontal {
                        (size.x, size.y)
                    } else {
                        (size.y, size.x)
                    };
                    let placement = if horizontal {
                        Placement {
                            x: Some(pos),
                            ..Default::default()
                        }
                    } else {
                        Placement {
                            y: Some(pos),
                            ..Default::default()
                        }
                    };
                    placements.insert(*child, placement);
                    pos += main + gap;
                    cross = cross.max(other);
                }
                let main = if children.is_empty() { lead } else { pos - gap } + trail;
                let cross = cross + cross_lead + cross_trail;
                if horizontal {
                    Vec2 { x: main, y: cross }
                } else {
                    Vec2 { x: cross, y: main }
                }
            }
            Arranger::Grid | Arranger::GridLayout => {
                let layout = arranger == Arranger::GridLayout;
                let count = children.len().max(1);
                let declared = |prop: &str| {
                    self.is_declared(id, prop)
                        .then(|| self.num(id, prop))
                        .flatten()
                        .filter(|n| *n >= 1.)
                        .map(|n| n as usize)
                };
                let columns = match (declared("columns"), declared("rows")) {
                    (Some(columns), _) => columns,
                    (None, Some(rows)) => count.div_ceil(rows),
                    // A Grid defaults to 4 columns; a GridLayout to one row.
                    (None, None) if layout => count,
                    (None, None) => 4,
                };
                let default_gap = if layout { 5. } else { 0. };
                let column_gap = spacing("columnSpacing", default_gap);
                let row_gap = spacing("rowSpacing", default_gap);
                let top_to_bottom = self.raw(id, "flow").to_text().ends_with("TopToBottom");
                let rows = declared("rows").unwrap_or(match declared("columns") {
                    Some(columns) => count.div_ceil(columns),
                    None => count,
                });
                let attached = |child: ItemId, name: &str| {
                    let from = self.attached_of(child, name);
                    (layout && self.is_declared(from, name))
                        .then(|| self.num(from, name))
                        .flatten()
                };
                let requests: Vec<CellRequest> = children
                    .iter()
                    .map(|child| CellRequest {
                        row: attached(*child, "Layout.row").map(|n| n.max(0.) as usize),
                        column: attached(*child, "Layout.column").map(|n| n.max(0.) as usize),
                        row_span: attached(*child, "Layout.rowSpan")
                            .map_or(1, |n| n.max(1.) as usize),
                        column_span: attached(*child, "Layout.columnSpan")
                            .map_or(1, |n| n.max(1.) as usize),
                    })
                    .collect();
                let cells = grid_cells(&requests, columns, rows, top_to_bottom);
                let column_count = cells.iter().map(|c| c.1 + c.3).max().unwrap_or(0);
                let row_count = cells.iter().map(|c| c.0 + c.2).max().unwrap_or(0);
                let merge = |hints: Vec<Hint>| {
                    hints
                        .into_iter()
                        .fold(None::<Hint>, |acc, h| {
                            Some(match acc {
                                None => h,
                                Some(a) => Hint {
                                    preferred: a.preferred.max(h.preferred),
                                    minimum: a.minimum.max(h.minimum),
                                    maximum: a.maximum.max(h.maximum),
                                    fill: a.fill || h.fill,
                                },
                            })
                        })
                        .unwrap_or(Hint {
                            preferred: 0.,
                            minimum: 0.,
                            maximum: f64::INFINITY,
                            fill: false,
                        })
                };
                let hint = |child: ItemId, horizontal: bool| {
                    if layout {
                        self.hint(child, horizontal)
                    } else {
                        let size = self.size(child);
                        let preferred = if horizontal { size.x } else { size.y };
                        Hint {
                            preferred,
                            minimum: preferred,
                            maximum: preferred,
                            fill: false,
                        }
                    }
                };
                // Each column (row) takes the hints of the children in it alone.
                // A child that spans and fills makes the columns (rows) it spans grow.
                let spanned_fill = |horizontal: bool, index: usize| {
                    children.iter().zip(&cells).any(|(child, &(r, c, rs, cs))| {
                        let (start, n) = if horizontal { (c, cs) } else { (r, rs) };
                        n > 1
                            && (start..start + n).contains(&index)
                            && hint(*child, horizontal).fill
                    })
                };
                let column_hints: Vec<Hint> = (0..column_count)
                    .map(|c| {
                        let mut h = merge(
                            children
                                .iter()
                                .zip(&cells)
                                .filter(|(_, cell)| cell.1 == c && cell.3 == 1)
                                .map(|(child, _)| hint(*child, true))
                                .collect(),
                        );
                        h.fill |= spanned_fill(true, c);
                        h
                    })
                    .collect();
                let row_hints: Vec<Hint> = (0..row_count)
                    .map(|r| {
                        let mut h = merge(
                            children
                                .iter()
                                .zip(&cells)
                                .filter(|(_, cell)| cell.0 == r && cell.2 == 1)
                                .map(|(child, _)| hint(*child, false))
                                .collect(),
                        );
                        h.fill |= spanned_fill(false, r);
                        h
                    })
                    .collect();
                let (column_cells, width) =
                    distribute(&column_hints, available.map(|a| a.x), column_gap);
                let (row_cells, height) = distribute(&row_hints, available.map(|a| a.y), row_gap);
                // The start and length of a run of cells.
                let span = |cells: &[(f64, f64)], from: usize, n: usize| {
                    let (start, _) = cells[from];
                    let (last, len) = cells[from + n - 1];
                    (start, last + len - start)
                };
                for (child, &(r, c, rs, cs)) in children.iter().zip(&cells) {
                    let (cx, cw) = span(&column_cells, c, cs);
                    let (cy, ch) = span(&row_cells, r, rs);
                    let placement = if layout {
                        let h = self.hint(*child, true);
                        let v = self.hint(*child, false);
                        let w = if h.fill { h.clamp(cw) } else { h.preferred };
                        let hgt = if v.fill { v.clamp(ch) } else { v.preferred };
                        self.inset_by_margins(
                            *child,
                            Placement {
                                x: Some(cx + self.align(*child, true, cw, w)),
                                y: Some(cy + self.align(*child, false, ch, hgt)),
                                width: Some(w),
                                height: Some(hgt),
                            },
                        )
                    } else {
                        Placement {
                            x: Some(cx + padding("left")),
                            y: Some(cy + padding("top")),
                            ..Default::default()
                        }
                    };
                    placements.insert(*child, placement);
                }
                if layout {
                    Vec2 {
                        x: width,
                        y: height,
                    }
                } else {
                    Vec2 {
                        x: width + padding("left") + padding("right"),
                        y: height + padding("top") + padding("bottom"),
                    }
                }
            }
            Arranger::RowLayout | Arranger::ColumnLayout => {
                let horizontal = arranger == Arranger::RowLayout;
                let gap = spacing("spacing", 5.);
                let main_hints: Vec<Hint> =
                    children.iter().map(|c| self.hint(*c, horizontal)).collect();
                let cross_hints: Vec<Hint> = children
                    .iter()
                    .map(|c| self.hint(*c, !horizontal))
                    .collect();
                let (main_available, cross_available) = match available {
                    Some(a) if horizontal => (Some(a.x), Some(a.y)),
                    Some(a) => (Some(a.y), Some(a.x)),
                    None => (None, None),
                };
                let (cells, main) = distribute(&main_hints, main_available, gap);
                let cross_content = cross_hints.iter().map(|h| h.preferred).fold(0., f64::max);
                let cell = cross_available.unwrap_or(cross_content);
                for (ix, child) in children.iter().enumerate() {
                    let (pos, len) = cells[ix];
                    let hint = cross_hints[ix];
                    let cross_len = if hint.fill {
                        hint.clamp(cell)
                    } else {
                        hint.preferred
                    };
                    let cross_pos = self.align(*child, !horizontal, cell, cross_len);
                    let placement = self.inset_by_margins(
                        *child,
                        if horizontal {
                            Placement {
                                x: Some(pos),
                                y: Some(cross_pos),
                                width: Some(len),
                                height: Some(cross_len),
                            }
                        } else {
                            Placement {
                                x: Some(cross_pos),
                                y: Some(pos),
                                width: Some(cross_len),
                                height: Some(len),
                            }
                        },
                    );
                    placements.insert(*child, placement);
                }
                if horizontal {
                    Vec2 {
                        x: main,
                        y: cross_content,
                    }
                } else {
                    Vec2 {
                        x: cross_content,
                        y: main,
                    }
                }
            }
        };
        (placements, content)
    }
}

/// Where a Flow puts items of `sizes`: along a row (or column) until the next would pass
/// `limit`, then on a new one. Returns each origin and the size they take together.
fn flow_positions(sizes: &[Vec2], limit: f64, gap: f64, horizontal: bool) -> (Vec<Vec2>, Vec2) {
    let mut origins = Vec::with_capacity(sizes.len());
    let (mut main, mut cross, mut line, mut extent_main) = (0f64, 0f64, 0f64, 0f64);
    for size in sizes {
        let (len, thick) = if horizontal {
            (size.x, size.y)
        } else {
            (size.y, size.x)
        };
        if main > 0. && main + len > limit {
            main = 0.;
            cross += line + gap;
            line = 0.;
        }
        origins.push(if horizontal {
            Vec2 { x: main, y: cross }
        } else {
            Vec2 { x: cross, y: main }
        });
        extent_main = extent_main.max(main + len);
        main += len + gap;
        line = line.max(thick);
    }
    let extent_cross = if sizes.is_empty() { 0. } else { cross + line };
    let extent = if horizontal {
        Vec2 {
            x: extent_main,
            y: extent_cross,
        }
    } else {
        Vec2 {
            x: extent_cross,
            y: extent_main,
        }
    };
    (origins, extent)
}

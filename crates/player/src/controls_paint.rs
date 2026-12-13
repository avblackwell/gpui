//! Draws Qt Quick Controls on the canvas in one of the built-in styles (Basic, Fusion,
//! Material, Universal, Imagine), close to how Qt shows them: buttons, check boxes,
//! radio buttons, switches, delegates, sliders, dial, spin box, combo box, tumbler,
//! progress and busy indicators, page indicator, tab and tool bars, text fields and areas
//! and the containers' frames.
//!
//! The style is a project setting, kept where Qt reads it: `Style=` in the `[Controls]`
//! section of `qtquickcontrols2.conf` beside the project's files.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{canvas, div, point, prelude::*, px, AnyElement, Div, PathBuilder, Pixels, Point};
use scene::studio_shapes::arc_points;
use scene::{Evaluator, ItemId, Rgba, Vec2};

use crate::render::hsla;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Basic,
    Fusion,
    Material,
    Universal,
    Imagine,
}

impl Style {
    pub const ALL: [Style; 5] = [
        Style::Basic,
        Style::Fusion,
        Style::Material,
        Style::Universal,
        Style::Imagine,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Style::Basic => "Basic",
            Style::Fusion => "Fusion",
            Style::Material => "Material",
            Style::Universal => "Universal",
            Style::Imagine => "Imagine",
        }
    }

    pub fn from_name(name: &str) -> Option<Style> {
        Style::ALL
            .into_iter()
            .find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The style the canvas draws controls in.
pub fn current() -> Style {
    Style::ALL[CURRENT.load(Ordering::Relaxed) % Style::ALL.len()]
}

pub fn set_current(style: Style) {
    let index = Style::ALL.iter().position(|s| *s == style).unwrap_or(0);
    CURRENT.store(index, Ordering::Relaxed);
}

pub const CONF_FILE: &str = "qtquickcontrols2.conf";

/// The `qtquickcontrols2.conf` that applies to a file in `dir`: the nearest one in it or
/// its parents, up to the project folder (one with a `.qmlproject`).
pub fn find_conf(dir: &Path) -> Option<PathBuf> {
    for folder in dir.ancestors().take(4) {
        let conf = folder.join(CONF_FILE);
        if scene::files::is_file(&conf) {
            return Some(conf);
        }
        let is_project = scene::files::read_dir(folder).is_ok_and(|entries| {
            entries
                .iter()
                .any(|e| e.extension().is_some_and(|ext| ext == "qmlproject"))
        });
        if is_project {
            break;
        }
    }
    None
}

/// The style named in a `qtquickcontrols2.conf`.
pub fn read_style(conf: &str) -> Option<Style> {
    let mut in_controls = false;
    for line in conf.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_controls = line.eq_ignore_ascii_case("[Controls]");
        } else if in_controls {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "Style" {
                    return Style::from_name(value);
                }
            }
        }
    }
    None
}

/// `conf` with its `[Controls]` `Style=` set to `style`, keeping everything else.
pub fn write_style(conf: &str, style: Style) -> String {
    let mut out = Vec::new();
    let mut in_controls = false;
    let mut done = false;
    for line in conf.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            if in_controls && !done {
                out.push(format!("Style={}", style.name()));
                done = true;
            }
            in_controls = trimmed.eq_ignore_ascii_case("[Controls]");
        } else if in_controls
            && trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == "Style")
        {
            out.push(format!("Style={}", style.name()));
            done = true;
            continue;
        }
        out.push(line.to_string());
    }
    if !done {
        if !in_controls {
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push("[Controls]".into());
        }
        out.push(format!("Style={}", style.name()));
    }
    out.join("\n") + "\n"
}

/// Colours and sizes that set one style apart.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub button: Rgba,
    pub button_text: Rgba,
    pub button_border: Option<Rgba>,
    /// Corner radius of buttons; `None` for fully round ends.
    pub button_radius: Option<f64>,
    pub accent: Rgba,
    /// Check boxes and radio buttons filled with the accent when on, rather than marked.
    pub filled_checks: bool,
    pub track: Rgba,
    pub groove: f64,
    pub handle: Rgba,
    pub handle_border: Option<Rgba>,
    pub handle_size: f64,
    /// A slider handle drawn as an upright bar rather than a round knob.
    pub bar_handle: bool,
    pub field: Rgba,
    pub field_border: Rgba,
    pub field_border_width: f64,
    pub radius: f64,
    pub box_size: f64,
    pub box_border: Rgba,
    pub text: Rgba,
    pub placeholder: Rgba,
    pub toolbar: Rgba,
    pub toolbar_text: Rgba,
    pub frame: Rgba,
    pub pane: Rgba,
}

pub fn palette(style: Style) -> Palette {
    let c = Rgba::rgb;
    let fade = |color: Rgba, a: f32| Rgba { a, ..color };
    match style {
        Style::Basic => Palette {
            button: c(0xe0e0e0),
            button_text: c(0x26282a),
            button_border: None,
            button_radius: Some(0.),
            accent: c(0x353637),
            filled_checks: false,
            track: c(0xe0e0e0),
            groove: 4.,
            handle: c(0xf6f6f6),
            handle_border: Some(c(0xbdbebf)),
            handle_size: 28.,
            bar_handle: false,
            field: c(0xffffff),
            field_border: c(0xbdbebf),
            field_border_width: 1.,
            radius: 0.,
            box_size: 28.,
            box_border: c(0x353637),
            text: c(0x26282a),
            placeholder: c(0x99a0a6),
            toolbar: c(0xe0e0e0),
            toolbar_text: c(0x26282a),
            frame: c(0xbdbebf),
            pane: c(0xffffff),
        },
        Style::Fusion => Palette {
            button: c(0xf0f0f0),
            button_text: c(0x000000),
            button_border: Some(c(0xb5b5b5)),
            button_radius: Some(2.),
            accent: c(0x308cc6),
            filled_checks: false,
            track: c(0xe1e1e1),
            groove: 4.,
            handle: c(0xf0f0f0),
            handle_border: Some(c(0x9a9a9a)),
            handle_size: 16.,
            bar_handle: false,
            field: c(0xffffff),
            field_border: c(0xb5b5b5),
            field_border_width: 1.,
            radius: 2.,
            box_size: 14.,
            box_border: c(0x9a9a9a),
            text: c(0x000000),
            placeholder: c(0x9a9a9a),
            toolbar: c(0xf0f0f0),
            toolbar_text: c(0x000000),
            frame: c(0xc0c0c0),
            pane: c(0xefefef),
        },
        Style::Material => Palette {
            button: c(0xd6d7d7),
            button_text: c(0x1c1b1f),
            button_border: None,
            button_radius: None,
            accent: c(0xe91e63),
            filled_checks: true,
            track: fade(c(0xe91e63), 0.3),
            groove: 4.,
            handle: c(0xe91e63),
            handle_border: None,
            handle_size: 14.,
            bar_handle: false,
            field: c(0xffffff),
            field_border: c(0x79747e),
            field_border_width: 1.,
            radius: 4.,
            box_size: 18.,
            box_border: c(0x49454f),
            text: c(0x1c1b1f),
            placeholder: c(0x938f96),
            toolbar: c(0x3f51b5),
            toolbar_text: c(0xffffff),
            frame: c(0xcac4d0),
            pane: c(0xffffff),
        },
        Style::Universal => Palette {
            button: c(0xcccccc),
            button_text: c(0x000000),
            button_border: None,
            button_radius: Some(0.),
            accent: c(0x3e65ff),
            filled_checks: true,
            track: c(0x999999),
            groove: 2.,
            handle: c(0x3e65ff),
            handle_border: None,
            handle_size: 8.,
            bar_handle: true,
            field: c(0xffffff),
            field_border: c(0x666666),
            field_border_width: 2.,
            radius: 0.,
            box_size: 20.,
            box_border: c(0x333333),
            text: c(0x000000),
            placeholder: c(0x666666),
            toolbar: c(0xe6e6e6),
            toolbar_text: c(0x000000),
            frame: c(0x999999),
            pane: c(0xffffff),
        },
        Style::Imagine => Palette {
            button: c(0xaab2bd),
            button_text: c(0xffffff),
            button_border: None,
            button_radius: Some(3.),
            accent: c(0x4fc1e9),
            filled_checks: true,
            track: c(0xe6e9ed),
            groove: 8.,
            handle: c(0xffffff),
            handle_border: Some(c(0xe6e9ed)),
            handle_size: 30.,
            bar_handle: false,
            field: c(0xffffff),
            field_border: c(0xaab2bd),
            field_border_width: 1.,
            radius: 3.,
            box_size: 20.,
            box_border: c(0xaab2bd),
            text: c(0x434a54),
            placeholder: c(0xaab2bd),
            toolbar: c(0x4fc1e9),
            toolbar_text: c(0xffffff),
            frame: c(0xe6e9ed),
            pane: c(0xffffff),
        },
    }
}

/// Whether the canvas draws `type_name` as a control.
pub fn is_control(type_name: &str) -> bool {
    matches!(
        type_name,
        "Button"
            | "DelayButton"
            | "RoundButton"
            | "ToolButton"
            | "TabButton"
            | "CheckBox"
            | "RadioButton"
            | "Switch"
            | "ItemDelegate"
            | "MenuItem"
            | "CheckDelegate"
            | "RadioDelegate"
            | "SwitchDelegate"
            | "SwipeDelegate"
            | "TextField"
            | "TextArea"
            | "Slider"
            | "RangeSlider"
            | "Dial"
            | "ProgressBar"
            | "BusyIndicator"
            | "PageIndicator"
            | "SpinBox"
            | "ComboBox"
            | "Tumbler"
            | "TabBar"
            | "ToolBar"
            | "ToolSeparator"
            | "Frame"
            | "GroupBox"
            | "Pane"
            | "Page"
            | "Popup"
            | "Dialog"
            | "Menu"
            | "Drawer"
            | "ToolTip"
    )
}

/// Draws onto an item's box at a zoom of `scale` pixels per unit.
struct Painter {
    scale: f64,
    p: Palette,
}

impl Painter {
    fn f(&self, n: f64) -> Pixels {
        px((n * self.scale) as f32)
    }

    /// An absolutely placed box.
    fn rect(&self, x: f64, y: f64, w: f64, h: f64) -> Div {
        div()
            .absolute()
            .left(self.f(x))
            .top(self.f(y))
            .w(self.f(w.max(0.)))
            .h(self.f(h.max(0.)))
    }

    fn circle(&self, cx: f64, cy: f64, r: f64) -> Div {
        self.rect(cx - r, cy - r, 2. * r, 2. * r).rounded_full()
    }

    /// One line of text, laid out in a box, `align` 0 left, 1 centred, 2 right.
    fn label(
        &self,
        text: String,
        (x, y, w, h): (f64, f64, f64, f64),
        color: Rgba,
        align: u8,
    ) -> Div {
        self.rect(x, y, w, h)
            .flex()
            .items_center()
            .map(|d| match align {
                0 => d.justify_start(),
                1 => d.justify_center(),
                _ => d.justify_end(),
            })
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(self.f(14.))
            .line_height(self.f(18.))
            .text_color(hsla(color))
            .child(text)
    }

    /// Lines through `points` in the item's coordinates.
    fn lines(&self, points: Vec<(f64, f64)>, color: Rgba, width: f64, closed: bool) -> AnyElement {
        let scale = self.scale;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                if points.len() < 2 {
                    return;
                }
                let at = |(x, y): (f64, f64)| -> Point<Pixels> {
                    bounds.origin + point(px((x * scale) as f32), px((y * scale) as f32))
                };
                let mut path = PathBuilder::stroke(px((width * scale) as f32));
                path.move_to(at(points[0]));
                for p in &points[1..] {
                    path.line_to(at(*p));
                }
                if closed {
                    path.close();
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, hsla(color));
                }
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    fn button_box(&self, x: f64, y: f64, w: f64, h: f64, bg: Rgba) -> Div {
        let p = self.p;
        let radius = p.button_radius.unwrap_or(h / 2.);
        self.rect(x, y, w, h)
            .bg(hsla(bg))
            .rounded(self.f(radius))
            .when_some(p.button_border, |d, c| d.border_1().border_color(hsla(c)))
    }

    /// A check box's square at `(x, y)`.
    fn check_box(&self, x: f64, y: f64, on: bool) -> Vec<AnyElement> {
        let p = self.p;
        let s = p.box_size;
        let filled = on && p.filled_checks;
        let mut out = vec![self
            .rect(x, y, s, s)
            .rounded(self.f(p.radius.min(3.)))
            .bg(hsla(if filled { p.accent } else { p.field }))
            .border(px(if filled {
                0.
            } else {
                (self.scale as f32).max(1.)
            }))
            .border_color(hsla(p.box_border))
            .into_any_element()];
        if on {
            let mark = if filled {
                Rgba::rgb(0xffffff)
            } else {
                p.accent
            };
            let pts = vec![
                (x + s * 0.22, y + s * 0.52),
                (x + s * 0.42, y + s * 0.72),
                (x + s * 0.78, y + s * 0.3),
            ];
            out.push(self.lines(pts, mark, (s / 9.).max(1.5), false));
        }
        out
    }

    fn radio(&self, x: f64, y: f64, on: bool) -> Vec<AnyElement> {
        let p = self.p;
        let s = p.box_size;
        let r = s / 2.;
        let ring = if on && p.filled_checks {
            p.accent
        } else {
            p.box_border
        };
        let mut out = vec![self
            .circle(x + r, y + r, r)
            .bg(hsla(p.field))
            .border(self.f(if p.filled_checks && on { 2. } else { 1. }))
            .border_color(hsla(ring))
            .into_any_element()];
        if on {
            out.push(
                self.circle(x + r, y + r, r * 0.5)
                    .bg(hsla(p.accent))
                    .into_any_element(),
            );
        }
        out
    }

    fn switch(&self, x: f64, y: f64, h: f64, on: bool) -> Vec<AnyElement> {
        let p = self.p;
        let (w, track_h) = (scene::controls::SWITCH_WIDTH, (p.box_size * 0.6).max(14.));
        let cy = y + h / 2.;
        let knob = p.box_size.max(track_h + 4.) / 2.;
        let track = self
            .rect(x, cy - track_h / 2., w, track_h)
            .rounded(self.f(track_h / 2.))
            .bg(hsla(if on { p.accent } else { p.track }));
        let kx = if on { x + w - knob } else { x + knob };
        vec![
            track.into_any_element(),
            self.circle(kx, cy, knob)
                .bg(hsla(Rgba::rgb(0xffffff)))
                .border_1()
                .border_color(hsla(p.handle_border.unwrap_or(p.box_border)))
                .into_any_element(),
        ]
    }

    /// A slider's groove from `a` to `b` along the axis, filled between `lo` and `hi`
    /// (fractions), with knobs at `knobs`.
    fn slider(
        &self,
        w: f64,
        h: f64,
        vertical: bool,
        lo: f64,
        hi: f64,
        knobs: &[f64],
    ) -> Vec<AnyElement> {
        let p = self.p;
        let hs = p.handle_size;
        let len = if vertical { h } else { w } - hs;
        let along = |t: f64| hs / 2. + len * if vertical { 1. - t } else { t };
        let g = p.groove;
        let groove = |from: f64, to: f64, color: Rgba| {
            let (a, b) = (along(from).min(along(to)), along(from).max(along(to)));
            if vertical {
                self.rect(w / 2. - g / 2., a, g, b - a)
            } else {
                self.rect(a, h / 2. - g / 2., b - a, g)
            }
            .rounded(self.f(g / 2.))
            .bg(hsla(color))
            .into_any_element()
        };
        let mut out = vec![groove(0., 1., p.track), groove(lo, hi, p.accent)];
        for t in knobs {
            let c = along(*t);
            let (cx, cy) = if vertical { (w / 2., c) } else { (c, h / 2.) };
            let knob = if p.bar_handle {
                let (kw, kh) = if vertical { (24., 8.) } else { (8., 24.) };
                self.rect(cx - kw / 2., cy - kh / 2., kw, kh)
                    .rounded(self.f(4.))
            } else {
                self.circle(cx, cy, hs / 2.)
            };
            out.push(
                knob.bg(hsla(p.handle))
                    .when_some(p.handle_border, |d, c| d.border_1().border_color(hsla(c)))
                    .into_any_element(),
            );
        }
        out
    }
}

fn fraction(eval: &Evaluator, id: ItemId, value: &str, default: f64) -> f64 {
    let from = eval.number(id, "from").unwrap_or(0.);
    let to = eval.number(id, "to").unwrap_or(1.);
    let v = eval.number(id, value).unwrap_or(default);
    if (to - from).abs() < f64::EPSILON {
        0.
    } else {
        ((v - from) / (to - from)).clamp(0., 1.)
    }
}

/// The entries of a `model`: an array's items, or `0..n` for a number.
fn model_entries(eval: &Evaluator, id: ItemId) -> Vec<String> {
    match eval.value(id, "model") {
        scene::Value::Array(items) => items.iter().map(|v| v.to_text()).collect(),
        scene::Value::Number(n) => (0..n.max(0.) as usize).map(|i| i.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// The children that draw a control of `size` in the current style, or `None` for a type
/// that is not a control.
/// A control's `text` alone, centered inside its padding, for a control that draws its
/// own background. `None` when it has no text.
pub fn label_only(eval: &Evaluator, id: ItemId, size: Vec2, scale: f64) -> Option<AnyElement> {
    let text = eval.text(id, "text").filter(|t| !t.is_empty())?;
    let p = palette(current());
    let painter = Painter { scale, p };
    let pad = scene::controls::PADDING;
    Some(
        painter
            .label(text, (pad, 0., size.x - 2. * pad, size.y), p.button_text, 1)
            .into_any_element(),
    )
}

pub fn control(eval: &Evaluator, id: ItemId, size: Vec2, scale: f64) -> Option<Vec<AnyElement>> {
    let type_name = eval.document().item(id)?.type_name.clone();
    if !is_control(&type_name) {
        return None;
    }
    let style = current();
    let p = palette(style);
    let painter = Painter { scale, p };
    let (w, h) = (size.x, size.y);
    let text = |prop: &str| eval.text(id, prop).unwrap_or_default();
    let flag = |prop: &str| eval.bool(id, prop).unwrap_or(false);
    let enabled = eval.bool(id, "enabled").unwrap_or(true);
    let text_color = |c: Rgba| if enabled { c } else { Rgba { a: 0.4, ..c } };
    let pad = scene::controls::PADDING;
    let mut out: Vec<AnyElement> = Vec::new();
    match type_name.as_str() {
        "Button" | "DelayButton" | "RoundButton" => {
            let mut box_ = painter.button_box(0., 0., w, h, p.button);
            if type_name == "RoundButton" {
                box_ = box_.rounded(painter.f(w.min(h) / 2.));
            }
            if flag("checked") {
                box_ = box_.bg(hsla(p.accent));
            }
            out.push(box_.into_any_element());
            let color = if flag("checked") {
                Rgba::rgb(0xffffff)
            } else {
                p.button_text
            };
            out.push(
                painter
                    .label(
                        text("text"),
                        (pad, 0., w - 2. * pad, h),
                        text_color(color),
                        1,
                    )
                    .into_any_element(),
            );
        }
        "ToolButton" => {
            let doc = eval.document();
            let on_bar = doc
                .item(id)
                .and_then(|item| item.parent)
                .and_then(|parent| doc.item(parent))
                .is_some_and(|parent| parent.type_name == "ToolBar");
            let fg = if on_bar { p.toolbar_text } else { p.text };
            if flag("checked") {
                out.push(
                    painter
                        .button_box(0., 0., w, h, p.button)
                        .into_any_element(),
                );
            }
            out.push(
                painter
                    .label(text("text"), (pad, 0., w - 2. * pad, h), text_color(fg), 1)
                    .into_any_element(),
            );
        }
        "TabButton" => {
            // A tab is current when its bar's currentIndex points at it.
            let doc = eval.document();
            let current = doc
                .item(id)
                .and_then(|item| item.parent)
                .filter(|parent| doc.item(*parent).is_some_and(|p| p.type_name == "TabBar"))
                .map(|parent| {
                    let index = eval.number(parent, "currentIndex").unwrap_or(0.) as usize;
                    doc.item(parent)
                        .and_then(|p| p.children.get(index).copied())
                        == Some(id)
                })
                .unwrap_or_else(|| flag("checked"));
            let (bg, fg) = match style {
                Style::Basic => {
                    if current {
                        (p.pane, p.text)
                    } else {
                        (p.accent, Rgba::rgb(0xffffff))
                    }
                }
                Style::Material | Style::Universal => (
                    p.pane,
                    if current {
                        p.accent
                    } else {
                        Rgba { a: 0.6, ..p.text }
                    },
                ),
                _ => {
                    if current {
                        (p.accent, Rgba::rgb(0xffffff))
                    } else {
                        (p.button, p.button_text)
                    }
                }
            };
            out.push(painter.rect(0., 0., w, h).bg(hsla(bg)).into_any_element());
            if current && style == Style::Material {
                out.push(
                    painter
                        .rect(0., h - 2., w, 2.)
                        .bg(hsla(p.accent))
                        .into_any_element(),
                );
            }
            out.push(
                painter
                    .label(text("text"), (pad, 0., w - 2. * pad, h), text_color(fg), 1)
                    .into_any_element(),
            );
        }
        "CheckBox" | "RadioButton" | "Switch" => {
            let on = flag("checked");
            let s = if type_name == "Switch" {
                scene::controls::SWITCH_WIDTH
            } else {
                p.box_size
            };
            let y = (h - p.box_size) / 2.;
            out.extend(match type_name.as_str() {
                "CheckBox" => painter.check_box(pad, y, on),
                "RadioButton" => painter.radio(pad, y, on),
                _ => painter.switch(pad, 0., h, on),
            });
            let x = pad + s + scene::controls::SPACING;
            out.push(
                painter
                    .label(
                        text("text"),
                        (x, 0., (w - x - pad).max(0.), h),
                        text_color(p.text),
                        0,
                    )
                    .into_any_element(),
            );
        }
        "ItemDelegate" | "MenuItem" | "SwipeDelegate" | "CheckDelegate" | "RadioDelegate"
        | "SwitchDelegate" => {
            let on = flag("checked");
            let indicator = match type_name.as_str() {
                "CheckDelegate" | "RadioDelegate" => p.box_size,
                "SwitchDelegate" => scene::controls::SWITCH_WIDTH,
                _ => 0.,
            };
            let right = w - 12. - indicator;
            let y = (h - p.box_size) / 2.;
            out.extend(match type_name.as_str() {
                "CheckDelegate" => painter.check_box(right, y, on),
                "RadioDelegate" => painter.radio(right, y, on),
                "SwitchDelegate" => painter.switch(right, 0., h, on),
                _ => Vec::new(),
            });
            out.push(
                painter
                    .label(
                        text("text"),
                        (12., 0., (right - 24.).max(0.), h),
                        text_color(p.text),
                        0,
                    )
                    .into_any_element(),
            );
        }
        "TextField" | "TextArea" => {
            let field = type_name == "TextField";
            if field || style != Style::Basic {
                out.push(
                    painter
                        .rect(0., 0., w, h)
                        .bg(hsla(p.field))
                        .rounded(painter.f(p.radius))
                        .border(painter.f(p.field_border_width))
                        .border_color(hsla(p.field_border))
                        .into_any_element(),
                );
            }
            let value = text("text");
            let (shown, color) = if value.is_empty() {
                (text("placeholderText"), p.placeholder)
            } else {
                (value, p.text)
            };
            let line = if field { h } else { 24f64.min(h) };
            out.push(
                painter
                    .label(shown, (10., 0., w - 20., line), text_color(color), 0)
                    .into_any_element(),
            );
        }
        "Slider" => {
            let vertical = eval.enum_name(id, "orientation").as_deref() == Some("Vertical");
            let t = fraction(eval, id, "value", 0.5);
            out.extend(painter.slider(w, h, vertical, 0., t, &[t]));
        }
        "RangeSlider" => {
            let vertical = eval.enum_name(id, "orientation").as_deref() == Some("Vertical");
            let a = fraction(eval, id, "first.value", 0.);
            let b = fraction(eval, id, "second.value", 1.);
            out.extend(painter.slider(w, h, vertical, a, b, &[a, b]));
        }
        "ProgressBar" => {
            let g = if style == Style::Fusion {
                h.min(24.)
            } else {
                p.groove.max(6.).min(h)
            };
            let y = (h - g) / 2.;
            let t = if flag("indeterminate") {
                0.3
            } else {
                fraction(eval, id, "value", 0.)
            };
            out.push(
                painter
                    .rect(0., y, w, g)
                    .bg(hsla(p.track))
                    .rounded(painter.f(p.radius))
                    .into_any_element(),
            );
            out.push(
                painter
                    .rect(0., y, w * t, g)
                    .bg(hsla(p.accent))
                    .rounded(painter.f(p.radius))
                    .into_any_element(),
            );
        }
        "Dial" => {
            let r = w.min(h) / 2. - 2.;
            let (cx, cy) = (w / 2., h / 2.);
            out.push(
                painter
                    .circle(cx, cy, r)
                    .border_1()
                    .border_color(hsla(p.frame))
                    .bg(hsla(if style == Style::Fusion {
                        p.button
                    } else {
                        p.pane
                    }))
                    .into_any_element(),
            );
            // Qt dials turn from -140° to 140° around 12 o'clock.
            let t = fraction(eval, id, "value", 0.);
            let angle = -140. + 280. * t;
            if t > 0. && matches!(style, Style::Basic | Style::Imagine) {
                let inner = r - 6.;
                out.push(painter.lines(
                    arc_points((cx, cy), (inner, inner), -140., angle),
                    if style == Style::Basic {
                        p.accent
                    } else {
                        p.box_border
                    },
                    6.,
                    false,
                ));
            }
            let dot = arc_points((cx, cy), (r * 0.75, r * 0.75), angle, angle)[0];
            out.push(
                painter
                    .circle(dot.0, dot.1, (r * 0.07).clamp(3., 8.))
                    .bg(hsla(p.accent))
                    .into_any_element(),
            );
        }
        "BusyIndicator" => {
            if eval.bool(id, "running").unwrap_or(true) {
                let r = w.min(h) / 2. - 6.;
                for i in 0..8 {
                    let a = i as f64 * 45.;
                    let (x, y) = arc_points((w / 2., h / 2.), (r, r), a, a)[0];
                    let alpha = 0.25 + 0.75 * (i as f32 / 7.);
                    out.push(
                        painter
                            .circle(x, y, (r / 6.).max(2.))
                            .bg(hsla(Rgba {
                                a: alpha,
                                ..p.accent
                            }))
                            .into_any_element(),
                    );
                }
            }
        }
        "PageIndicator" => {
            let count = eval.number(id, "count").unwrap_or(0.).max(0.) as usize;
            let current = eval.number(id, "currentIndex").unwrap_or(0.) as usize;
            let (d, gap) = (8., 6.);
            let total = count as f64 * d + count.saturating_sub(1) as f64 * gap;
            let x0 = (w - total) / 2.;
            for i in 0..count {
                let color = if i == current {
                    p.text
                } else {
                    Rgba { a: 0.35, ..p.text }
                };
                out.push(
                    painter
                        .circle(x0 + d / 2. + i as f64 * (d + gap), h / 2., d / 2.)
                        .bg(hsla(color))
                        .into_any_element(),
                );
            }
        }
        "SpinBox" => {
            let value = eval.number(id, "value").unwrap_or(0.);
            let b = h.min(w / 3.);
            out.push(
                painter
                    .rect(0., 0., w, h)
                    .bg(hsla(p.field))
                    .border(painter.f(p.field_border_width))
                    .border_color(hsla(p.field_border))
                    .rounded(painter.f(p.radius))
                    .into_any_element(),
            );
            for (x, glyph) in [(0., "−"), (w - b, "+")] {
                if style != Style::Material && style != Style::Universal {
                    out.push(painter.button_box(x, 0., b, h, p.button).into_any_element());
                }
                out.push(
                    painter
                        .label(glyph.into(), (x, 0., b, h), text_color(p.button_text), 1)
                        .text_size(painter.f(20.))
                        .into_any_element(),
                );
            }
            out.push(
                painter
                    .label(
                        scene::Value::Number(value).to_text(),
                        (b, 0., w - 2. * b, h),
                        text_color(p.text),
                        1,
                    )
                    .into_any_element(),
            );
        }
        "ComboBox" => {
            let entries = model_entries(eval, id);
            let index = eval.number(id, "currentIndex").unwrap_or(-1.);
            let shown = if eval.is_declared(id, "displayText") {
                text("displayText")
            } else {
                entries
                    .get(index.max(0.) as usize)
                    .cloned()
                    .unwrap_or_default()
            };
            let outlined = matches!(style, Style::Material | Style::Universal);
            let box_ = if outlined {
                painter
                    .rect(0., 0., w, h)
                    .bg(hsla(p.field))
                    .border(painter.f(p.field_border_width))
                    .border_color(hsla(p.field_border))
                    .rounded(painter.f(p.radius))
            } else {
                painter.button_box(0., 0., w, h, p.button)
            };
            out.push(box_.into_any_element());
            let fg = if outlined { p.text } else { p.button_text };
            out.push(
                painter
                    .label(shown, (12., 0., w - 40., h), text_color(fg), 0)
                    .into_any_element(),
            );
            let (ax, ay) = (w - 20., h / 2.);
            out.push(painter.lines(
                vec![(ax - 5., ay - 2.5), (ax, ay + 2.5), (ax + 5., ay - 2.5)],
                fg,
                1.5,
                false,
            ));
        }
        "Tumbler" => {
            let entries = model_entries(eval, id);
            let shown = eval.number(id, "visibleItemCount").unwrap_or(5.).max(1.) as usize;
            let current = eval.number(id, "currentIndex").unwrap_or(0.).max(0.) as usize;
            let row = h / shown as f64;
            let half = shown as isize / 2;
            for k in 0..shown as isize {
                let offset = k - half;
                if entries.is_empty() {
                    break;
                }
                let n = entries.len() as isize;
                let index = (current as isize + offset).rem_euclid(n) as usize;
                let fade = 1. - (offset.unsigned_abs() as f32 / (half as f32 + 1.));
                out.push(
                    painter
                        .label(
                            entries[index].clone(),
                            (0., k as f64 * row, w, row),
                            Rgba {
                                a: fade.max(0.2),
                                ..p.text
                            },
                            1,
                        )
                        .into_any_element(),
                );
            }
        }
        "TabBar" => {
            out.push(
                painter
                    .rect(0., 0., w, h)
                    .bg(hsla(p.pane))
                    .into_any_element(),
            );
        }
        "ToolBar" => {
            out.push(
                painter
                    .rect(0., 0., w, h)
                    .bg(hsla(p.toolbar))
                    .into_any_element(),
            );
        }
        "ToolSeparator" => {
            out.push(
                painter
                    .rect(w / 2. - 0.5, 6., 1., (h - 12.).max(0.))
                    .bg(hsla(p.frame))
                    .into_any_element(),
            );
        }
        "Frame" => {
            out.push(
                painter
                    .rect(0., 0., w, h)
                    .border_1()
                    .border_color(hsla(p.frame))
                    .rounded(painter.f(p.radius))
                    .into_any_element(),
            );
        }
        "GroupBox" => {
            let title = text("title");
            let top = if title.is_empty() { 0. } else { 24. };
            out.push(
                painter
                    .rect(0., top, w, h - top)
                    .border_1()
                    .border_color(hsla(p.frame))
                    .rounded(painter.f(p.radius))
                    .into_any_element(),
            );
            if !title.is_empty() {
                out.push(
                    painter
                        .label(title, (6., 0., w - 12., 22.), text_color(p.text), 0)
                        .into_any_element(),
                );
            }
        }
        "Popup" | "Dialog" | "Menu" => {
            out.push(
                painter
                    .rect(0., 0., w, h)
                    .bg(hsla(p.pane))
                    .border_1()
                    .border_color(hsla(p.frame))
                    .into_any_element(),
            );
            let title = text("title");
            if type_name == "Dialog" && !title.is_empty() {
                out.push(
                    painter
                        .label(title, (12., 12., w - 24., 22.), text_color(p.text), 0)
                        .into_any_element(),
                );
            }
        }
        "ToolTip" => {
            out.push(
                painter
                    .rect(0., 0., w, h)
                    .bg(hsla(p.pane))
                    .border_1()
                    .border_color(hsla(p.text))
                    .into_any_element(),
            );
            out.push(
                painter
                    .label(text("text"), (6., 0., w - 12., h), text_color(p.text), 0)
                    .into_any_element(),
            );
        }
        "Drawer" | "Pane" | "Page" => {
            out.push(
                painter
                    .rect(0., 0., w, h)
                    .bg(hsla(p.pane))
                    .into_any_element(),
            );
        }
        _ => {}
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_are_read_and_written_in_the_conf_file() {
        assert_eq!(
            read_style("[Controls]\nStyle=Material\n"),
            Some(Style::Material)
        );
        assert_eq!(read_style("[Material]\nStyle=Material\n"), None);
        assert_eq!(
            read_style("; c\n[Controls]\n Style = fusion\n"),
            Some(Style::Fusion)
        );
        assert_eq!(
            write_style("", Style::Universal),
            "[Controls]\nStyle=Universal\n"
        );
        assert_eq!(
            write_style(
                "[Controls]\nStyle=Basic\n\n[Material]\nTheme=Dark\n",
                Style::Material
            ),
            "[Controls]\nStyle=Material\n\n[Material]\nTheme=Dark\n"
        );
        assert_eq!(
            write_style("[Material]\nTheme=Dark", Style::Imagine),
            "[Material]\nTheme=Dark\n\n[Controls]\nStyle=Imagine\n"
        );
        assert_eq!(
            write_style("[Controls]\n[Universal]\nTheme=Light\n", Style::Basic),
            "[Controls]\nStyle=Basic\n[Universal]\nTheme=Light\n"
        );
    }

    #[test]
    fn the_conf_file_is_found_up_to_the_project_folder() {
        let dir = tempfile::tempdir().unwrap();
        let content = dir.path().join("content");
        std::fs::create_dir(&content).unwrap();
        assert_eq!(find_conf(&content), None);
        std::fs::write(dir.path().join(CONF_FILE), "[Controls]\nStyle=Material\n").unwrap();
        assert_eq!(find_conf(&content), Some(dir.path().join(CONF_FILE)));
    }
}

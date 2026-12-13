//! Property editor: the properties of the selected item, generated from its type
//! description, with its anchors and margins. With several items selected it edits the
//! properties they share and aligns and distributes them. Edits go to the current editing
//! context (base or the active state).

use std::collections::HashMap;

use gpui::{
    anchored, deferred, div, prelude::*, px, Context, CursorStyle, Entity, FontWeight, IntoElement,
    MouseButton, MouseDownEvent, Pixels, Point, Render, SharedString, Subscription, Window,
};
use scene::{
    DesignEffect, ItemId, Op, PropKind, PropSpec, PropValue, Rgba, SceneDocument, Shadow,
    DESIGN_EFFECTS_MODULE,
};

use super::{small_button, track_drag};
use crate::assets::{self, Asset, AssetKind};
use crate::color_picker::ColorPicker;
use crate::design_tokens::{TokenKind, TokenStore, MODULE as TOKENS_MODULE};
use crate::document::{DocEvent, Document};
use crate::gradient_editor::{GradientEditor, ShowPicker};
use crate::layout_commands::{self as layout, Align, AlignTo, Anchor, Anchors, Distribute, Side};
use crate::selection::Selection;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

/// A drag on a number property's label that scrubs its value.
struct Scrub {
    id: ItemId,
    prop: &'static str,
    start_x: Pixels,
    start: f64,
    step: f64,
}

/// Text fields for the items currently shown: one item, or several edited together.
struct Fields {
    ids: Vec<ItemId>,
    name: Entity<TextField>,
    props: HashMap<&'static str, (Entity<TextField>, PropSpec)>,
    /// Anchor margins and offsets by property name, such as `anchors.leftMargin`.
    margins: HashMap<String, Entity<TextField>>,
    /// The gap for Distribute Spacing; empty spreads the items evenly.
    spacing: Entity<TextField>,
    /// Design effect values by key (`layerBlur`, `s0.blur`, ...), rebuilt when the number
    /// of shadows changes.
    effect: HashMap<String, Entity<TextField>>,
    effect_shape: Option<usize>,
    /// The property whose binding is being typed, and its field.
    binding: Option<(&'static str, Entity<TextField>)>,
    _effect_subscriptions: Vec<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl Fields {
    fn id(&self) -> ItemId {
        self.ids[0]
    }

    fn single(&self) -> bool {
        self.ids.len() == 1
    }
}

/// What a popup menu picks.
#[derive(Clone, Copy, PartialEq)]
enum Menu {
    /// The target of one side's anchor.
    SideTarget(Side),
    /// The target that Fill and Center use and new anchors start with.
    DefaultTarget,
    /// The item behind a background blur.
    BackgroundLayer,
    /// The values of an enum property.
    Enum(&'static str),
    /// Project images (and a file browser) for a URL property.
    Url(&'static str),
    /// Project and system font families.
    Font(&'static str),
    /// Set Binding, Reset, Insert Keyframe and Export as Alias for one property.
    Actions(&'static str),
    /// The design tokens a property can bind to.
    Tokens(&'static str),
    /// The items an object reference property can name.
    ItemRef(&'static str),
    /// The 2D effects that can be added to the item.
    Effect2D,
}

pub struct Properties {
    /// The property row under the pointer, for context help.
    hovered_prop: Option<&'static str>,
    document: Entity<Document>,
    selection: Entity<Selection>,
    fields: Option<Fields>,
    scrub: Option<Scrub>,
    menu: Option<(Point<Pixels>, Menu)>,
    /// What Fill, Center and new anchors attach to: `parent` or a sibling's id.
    default_target: String,
    align_to: AlignTo,
    color_picker: Entity<ColorPicker>,
    color_picker_at: Point<Pixels>,
    gradient_editor: Entity<GradientEditor>,
    tokens: Entity<TokenStore>,
    _subscriptions: Vec<Subscription>,
}

/// The properties every type in `ids` has with the same kind, in the first type's order.
fn common_specs(doc: &SceneDocument, ids: &[ItemId]) -> Vec<PropSpec> {
    let infos: Vec<_> = ids.iter().filter_map(|id| doc.type_info(*id)).collect();
    let Some((first, rest)) = infos.split_first() else {
        return Vec::new();
    };
    first
        .props
        .iter()
        .filter(|spec| {
            rest.iter().all(|info| {
                info.prop(spec.name)
                    .is_some_and(|other| other.kind == spec.kind)
            })
        })
        .cloned()
        .collect()
}

/// Kinds edited by typing. Bools and enums are clicked; item references are read-only.
fn edited_as_text(kind: PropKind) -> bool {
    !matches!(kind, PropKind::Bool | PropKind::Enum(_) | PropKind::ItemRef)
}

/// The margin and offset properties shown in the Anchors section.
fn margin_names() -> Vec<String> {
    Side::ALL
        .into_iter()
        .map(Side::margin_name)
        .chain(["anchors.margins".to_string()])
        .collect()
}

fn parse_margin(text: &str) -> Result<Option<f64>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse().map(Some).map_err(|_| ())
}

impl Properties {
    pub fn new(
        document: Entity<Document>,
        selection: Entity<Selection>,
        tokens: Entity<TokenStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        // Drop stale drafts: when a shown item changes underneath (undo, a canvas drag,
        // a state switch), fields without a pending edit show the new values.
        let subscription = cx.subscribe(&document, |this, _, event: &DocEvent, cx| {
            let DocEvent::Changed { touched, .. } = event;
            if this
                .fields
                .as_ref()
                .is_some_and(|fields| fields.ids.iter().any(|id| touched.contains(id)))
            {
                this.sync_fields(cx);
            }
            cx.notify();
        });
        // Clicking another item commits pending drafts before the fields are rebuilt.
        let observe = cx.observe(&selection, |this, _, cx| {
            let shown = this.shown(cx);
            if this
                .fields
                .as_ref()
                .is_some_and(|fields| fields.ids != shown)
            {
                this.commit_drafts(cx);
            }
            this.menu = None;
        });
        let color_picker = cx.new(|_| ColorPicker::new(document.clone()));
        let picker_observe = cx.observe(&color_picker, |_, _, cx| cx.notify());
        let gradient_editor =
            cx.new(|cx| GradientEditor::new(document.clone(), color_picker.clone(), cx));
        let show_picker = cx.subscribe(&gradient_editor, |this, _, event: &ShowPicker, cx| {
            this.menu = None;
            this.color_picker_at = event.0;
            cx.notify();
        });
        Self {
            hovered_prop: None,
            document: document.clone(),
            selection,
            fields: None,
            scrub: None,
            menu: None,
            default_target: "parent".into(),
            align_to: AlignTo::Selection,
            color_picker,
            color_picker_at: Point::default(),
            gradient_editor,
            tokens,
            _subscriptions: vec![subscription, observe, picker_observe, show_picker],
        }
    }

    /// The selected items that exist, primary first.
    fn shown(&self, cx: &gpui::App) -> Vec<ItemId> {
        let scene = self.document.read(cx).scene();
        self.selection
            .read(cx)
            .items()
            .iter()
            .copied()
            .filter(|id| scene.contains(*id))
            .collect()
    }

    /// The value shown for `prop`: the items' shared value, or empty when they differ.
    fn display_all(&self, ids: &[ItemId], prop: &str, cx: &gpui::App) -> String {
        let doc = self.document.read(cx);
        let mut values = ids.iter().map(|id| doc.resolve(*id, prop));
        let first = values.next().flatten();
        if values.all(|value| value == first) {
            first
                .map(|value| match translated_key(&value) {
                    // Text marked for translation shows as the text itself.
                    Some(key) => key,
                    None => value.display(),
                })
                .unwrap_or_default()
        } else {
            String::new()
        }
    }

    fn margin_text(&self, id: ItemId, name: &str, cx: &gpui::App) -> String {
        self.document
            .read(cx)
            .scene()
            .file_binding(id, name)
            .map(|expr| expr.source.clone())
            .unwrap_or_default()
    }

    fn sync_fields(&mut self, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let ids = fields.ids.clone();
        let doc = self.document.read(cx);
        let name = doc
            .scene()
            .item(ids[0])
            .map(|item| item.name.clone())
            .unwrap_or_default();
        let mut values: Vec<_> = fields
            .props
            .iter()
            .map(|(prop, (field, _))| (field.clone(), self.display_all(&ids, prop, cx)))
            .collect();
        values.extend(
            fields
                .margins
                .iter()
                .map(|(name, field)| (field.clone(), self.margin_text(ids[0], name, cx))),
        );
        values.push((fields.name.clone(), name));
        if let Some(effect) = self
            .document
            .read(cx)
            .scene()
            .item(ids[0])
            .and_then(|item| item.effect.clone())
        {
            values.extend(
                fields
                    .effect
                    .iter()
                    .filter_map(|(key, field)| Some((field.clone(), effect_value(&effect, key)?))),
            );
        }
        for (field, value) in values {
            field.update(cx, |field, cx| {
                if !field.is_dirty() {
                    field.set_text(value, cx);
                }
            });
        }
    }

    /// Creates the text fields for the shown items' properties.
    fn build_fields(&mut self, ids: Vec<ItemId>, window: &mut Window, cx: &mut Context<Self>) {
        let doc = self.document.read(cx);
        let specs = common_specs(doc.scene(), &ids);
        if doc.scene().type_info(ids[0]).is_none() {
            self.fields = None;
            return;
        }
        let id = ids[0];
        let name = doc
            .scene()
            .item(id)
            .map(|item| item.name.clone())
            .unwrap_or_default();
        let mut subscriptions = Vec::new();

        let name_field = cx.new(|cx| TextField::new(name, window, cx));
        subscriptions.push(cx.subscribe(
            &name_field,
            move |this, field, event: &TextFieldEvent, cx| {
                let TextFieldEvent::Commit(text) = event;
                this.commit_name(id, &field, text, cx);
            },
        ));

        let mut props = HashMap::new();
        for spec in specs.iter().filter(|spec| edited_as_text(spec.kind)) {
            let value = self.display_all(&ids, spec.name, cx);
            let field = cx.new(|cx| {
                let mut field = TextField::new(value, window, cx);
                if ids.len() > 1 {
                    field.set_placeholder("Mixed");
                }
                field
            });
            let commit_spec = spec.clone();
            let commit_ids = ids.clone();
            subscriptions.push(cx.subscribe(
                &field,
                move |this, field, event: &TextFieldEvent, cx| {
                    let TextFieldEvent::Commit(text) = event;
                    this.commit_prop(&commit_ids, &commit_spec, &field, text, cx);
                },
            ));
            props.insert(spec.name, (field, spec.clone()));
        }

        let mut margins = HashMap::new();
        if ids.len() == 1 {
            for name in margin_names() {
                let value = self.margin_text(id, &name, cx);
                let field = cx.new(|cx| {
                    let mut field = TextField::new(value, window, cx);
                    field.set_placeholder("0");
                    field
                });
                let commit_name = name.clone();
                subscriptions.push(cx.subscribe(
                    &field,
                    move |this, field, event: &TextFieldEvent, cx| {
                        let TextFieldEvent::Commit(text) = event;
                        this.commit_margin(id, &commit_name, &field, text, cx);
                    },
                ));
                margins.insert(name, field);
            }
        }
        let spacing = cx.new(|cx| {
            let mut field = TextField::new("", window, cx);
            field.set_placeholder("even");
            field
        });

        self.fields = Some(Fields {
            ids,
            name: name_field,
            props,
            margins,
            spacing,
            effect: HashMap::new(),
            effect_shape: None,
            binding: None,
            _effect_subscriptions: Vec::new(),
            _subscriptions: subscriptions,
        });
    }

    /// Commits every field with a pending edit. Called before the fields are rebuilt for
    /// another selection, so clicking elsewhere never loses a half-typed value, and before
    /// saving.
    pub fn commit_drafts(&mut self, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let ids = fields.ids.clone();
        // After opening another file the fields may show an item that no longer exists.
        if !ids
            .iter()
            .all(|id| self.document.read(cx).scene().contains(*id))
        {
            return;
        }
        let name = fields.name.clone();
        let props: Vec<_> = fields.props.values().cloned().collect();
        let margins: Vec<_> = fields
            .margins
            .iter()
            .map(|(n, f)| (n.clone(), f.clone()))
            .collect();
        let draft = |field: &Entity<TextField>, cx: &Context<Self>| {
            let field = field.read(cx);
            field.is_dirty().then(|| field.text().to_string())
        };
        if ids.len() == 1 {
            if let Some(text) = draft(&name, cx) {
                self.commit_name(ids[0], &name, &text, cx);
            }
        }
        for (field, spec) in props {
            if let Some(text) = draft(&field, cx) {
                self.commit_prop(&ids, &spec, &field, &text, cx);
            }
        }
        for (margin, field) in margins {
            if let Some(text) = draft(&field, cx) {
                self.commit_margin(ids[0], &margin, &field, &text, cx);
            }
        }
    }

    fn commit_name(
        &mut self,
        id: ItemId,
        field: &Entity<TextField>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim().to_string();
        let _ = self.document.update(cx, |doc, cx| {
            doc.transact(format!("Rename to {text}"), None, cx, |tx| {
                tx.apply(Op::RenameItem {
                    id,
                    name: text.clone(),
                })
            })
        });
        let name = self
            .document
            .read(cx)
            .scene()
            .item(id)
            .map(|item| item.name.clone())
            .unwrap_or_default();
        field.update(cx, |field, cx| field.set_text(name, cx));
    }

    fn commit_prop(
        &mut self,
        ids: &[ItemId],
        spec: &PropSpec,
        field: &Entity<TextField>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let (prop, label) = (spec.name, spec.label);
        // An empty field for several items that differ leaves them as they are.
        if ids.len() > 1 && text.trim().is_empty() {
            return;
        }
        let current: Vec<_> = ids
            .iter()
            .map(|id| self.document.read(cx).resolve(*id, prop))
            .collect();
        let parsed = parse_entry(spec, text, &current, crate::translations::auto_wrap());
        self.document.update(cx, |doc, cx| match parsed {
            Some(value) if ids.len() == 1 => {
                let _ = doc.set_prop(ids[0], prop, Some(value), cx);
            }
            Some(value) => {
                let edits = ids
                    .iter()
                    .map(|id| (*id, prop.to_string(), Some(value.clone())))
                    .collect();
                let _ = doc.set_props(format!("Set {label} of {} items", ids.len()), edits, cx);
            }
            None => doc.report_error(
                format!("\"{}\" is not a valid value for {label}", text.trim()),
                cx,
            ),
        });
        let value = self.display_all(ids, prop, cx);
        field.update(cx, |field, cx| field.set_text(value, cx));
    }

    /// Sets or clears a margin or offset. Anything but a number is kept as a binding.
    fn commit_margin(
        &mut self,
        id: ItemId,
        name: &str,
        field: &Entity<TextField>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let label = format!("Set {}", name.trim_start_matches("anchors."));
        let ops = match parse_margin(text) {
            Ok(value) => layout::margin_ops(id, name, value),
            Err(()) => vec![Op::SetFileBinding {
                id,
                name: name.to_string(),
                value: Some(text.trim().to_string()),
            }],
        };
        layout::apply(&self.document, label, |_| ops, cx);
        let value = self.margin_text(id, name, cx);
        field.update(cx, |field, cx| field.set_text(value, cx));
    }

    /// Applies a multi-item edit of a clicked property (a bool or an enum).
    fn set_all(
        &mut self,
        ids: &[ItemId],
        prop: &'static str,
        value: PropValue,
        cx: &mut Context<Self>,
    ) {
        let edits = ids
            .iter()
            .map(|id| (*id, prop.to_string(), Some(value.clone())))
            .collect();
        let _ = self.document.update(cx, |doc, cx| {
            if ids.len() == 1 {
                doc.set_prop(ids[0], prop, Some(value), cx)
            } else {
                doc.set_props(format!("Set {prop} of {} items", ids.len()), edits, cx)
            }
        });
    }

    fn begin_scrub(
        &mut self,
        id: ItemId,
        spec: &PropSpec,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let start = self
            .document
            .read(cx)
            .resolve(id, spec.name)
            .and_then(|v| v.as_f64())
            .unwrap_or(0.);
        let step = if spec.name == "opacity" { 0.01 } else { 1. };
        self.document.update(cx, |doc, cx| {
            doc.begin_gesture(format!("Change {}", spec.label), cx)
        });
        self.scrub = Some(Scrub {
            id,
            prop: spec.name,
            start_x: event.position.x,
            start,
            step,
        });
        cx.notify();
    }

    fn on_scrub_move(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(scrub) = &self.scrub else { return };
        if !self.document.read(cx).gesture_active() {
            self.scrub = None;
            cx.notify();
            return;
        }
        let delta = f64::from(f32::from(position.x - scrub.start_x)).round() * scrub.step;
        let mut value = scrub.start + delta;
        if scrub.prop == "opacity" {
            value = (value.clamp(0., 1.) * 100.).round() / 100.;
        }
        let state = self.document.read(cx).active_state();
        let op = Op::SetProp {
            id: scrub.id,
            state,
            prop: scrub.prop.into(),
            value: Some(PropValue::Number(value)),
        };
        let _ = self
            .document
            .update(cx, |doc, cx| doc.preview(vec![op], cx));
    }

    fn on_scrub_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.scrub.take().is_some() {
            self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
            cx.notify();
        }
    }

    fn property_row(
        &self,
        ids: &[ItemId],
        spec: &PropSpec,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = ids[0];
        let single = ids.len() == 1;
        let doc = self.document.read(cx);
        let is_set = ids.iter().any(|id| doc.is_set(*id, spec.name));
        let inherited = doc.inherited_from(id, spec.name).is_some();
        let animated = single && doc.is_animated(id, spec.name);
        let keyed_here = single
            && doc
                .timeline()
                .and_then(|t| doc.scene().timeline(t))
                .and_then(|t| t.group(id, spec.name))
                .is_some_and(|g| g.at(doc.frame()).is_some());
        let values: Vec<_> = ids.iter().map(|id| doc.resolve(*id, spec.name)).collect();
        let mixed = values.iter().any(|v| *v != values[0]);
        let value = values[0].clone();
        let prop = spec.name;

        let label = div()
            .id(SharedString::from(format!("prop-label-{prop}")))
            .w(px(90.))
            .flex_none()
            .text_color(if animated {
                // Animated by the shown timeline: edits write keyframes.
                theme::animated()
            } else if is_set {
                theme::text()
            } else if inherited {
                // Set by a state the active state extends.
                theme::inherited()
            } else {
                theme::text_muted()
            })
            .child(spec.label)
            .when(single && spec.kind == PropKind::Number, |label| {
                let spec = spec.clone();
                label.cursor(CursorStyle::ResizeLeftRight).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.begin_scrub(id, &spec, event, cx)
                    }),
                )
            });

        let editor = match (spec.kind, &value) {
            (PropKind::Bool, value) => {
                let on = !mixed && value.as_ref().and_then(|v| v.as_bool()).unwrap_or(false);
                let text = if mixed {
                    "▣  mixed"
                } else if on {
                    "☑  true"
                } else {
                    "☐  false"
                };
                let ids = ids.to_vec();
                clickable_value(prop, text).on_click(cx.listener(move |this, _, _, cx| {
                    this.set_all(&ids, prop, PropValue::Bool(!on), cx);
                }))
            }
            (PropKind::ItemRef, value) => {
                let doc = self.document.read(cx);
                let shown = match value {
                    _ if mixed => "mixed".to_string(),
                    Some(PropValue::ItemRef(target)) => doc
                        .scene()
                        .item(*target)
                        .map_or_else(|| "null".into(), |item| item.name.clone()),
                    Some(PropValue::Binding(expr)) => expr.source.clone(),
                    _ => "null".to_string(),
                };
                clickable_value(prop, format!("{shown}  ▾")).on_click(cx.listener(
                    move |this, event: &gpui::ClickEvent, _, cx| {
                        this.menu = Some((event.position(), Menu::ItemRef(prop)));
                        cx.notify();
                    },
                ))
            }
            (PropKind::Enum(_), value) => {
                let current = value
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let shown = if mixed {
                    "mixed".to_string()
                } else {
                    enum_label(&current)
                };
                clickable_value(prop, format!("{shown}  ▾")).on_click(cx.listener(
                    move |this, event: &gpui::ClickEvent, _, cx| {
                        this.menu = Some((event.position(), Menu::Enum(prop)));
                        cx.notify();
                    },
                ))
            }
            _ => {
                let binding = self
                    .fields
                    .as_ref()
                    .and_then(|fields| fields.binding.as_ref())
                    .filter(|(p, _)| *p == prop)
                    .map(|(_, field)| field.clone());
                let field = binding.clone().or_else(|| {
                    self.fields
                        .as_ref()
                        .and_then(|fields| fields.props.get(prop))
                        .map(|(field, _)| field.clone())
                });
                let swatch = (spec.kind == PropKind::Color && binding.is_none()).then(|| {
                    // A bound color shows what its binding evaluates to.
                    let color = value
                        .as_ref()
                        .filter(|_| !mixed)
                        .and_then(|v| v.as_color())
                        .or_else(|| {
                            let doc = self.document.read(cx);
                            scene::Evaluator::new(doc.scene(), doc.active_state())
                                .color(ids[0], prop)
                        })
                        .unwrap_or(Rgba::rgb(0x808080));
                    let picker_ids = ids.to_vec();
                    swatch(color)
                        .id(SharedString::from(format!("prop-swatch-{prop}")))
                        .cursor_pointer()
                        .on_click(
                            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                                this.menu = None;
                                this.color_picker_at = event.position();
                                let ids = picker_ids.clone();
                                this.color_picker
                                    .update(cx, |picker, cx| picker.open(ids, prop, window, cx));
                            }),
                        )
                });
                let menu_kind = match spec.kind {
                    PropKind::Url => Some(Menu::Url(prop)),
                    _ if prop == "font.family" => Some(Menu::Font(prop)),
                    _ => None,
                };
                let dropdown = menu_kind.filter(|_| binding.is_none()).map(|kind| {
                    div()
                        .id(SharedString::from(format!("prop-pick-{prop}")))
                        .px_1()
                        .cursor_pointer()
                        .text_color(theme::text_muted())
                        .hover(|s| s.text_color(theme::text()))
                        .child("▾")
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                            this.menu = Some((event.position(), kind));
                            cx.notify();
                        }))
                });
                let bound = matches!(value, Some(PropValue::Binding(_)));
                div()
                    .id(SharedString::from(format!("prop-value-{prop}")))
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap_1()
                    .h(px(18.))
                    .when(bound || binding.is_some(), |el| {
                        el.child(div().text_color(theme::accent()).child("ƒ"))
                    })
                    .children(swatch)
                    .children(field)
                    .children(dropdown)
            }
        };

        // The property's actions: Set Binding, Reset, Insert Keyframe, Export as Alias.
        let actions = div()
            .id(SharedString::from(format!("prop-actions-{prop}")))
            .w(px(12.))
            .flex_none()
            .cursor_pointer()
            .text_color(theme::text_muted())
            .hover(|style| style.text_color(theme::text()))
            .child("⋯")
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                this.menu = Some((event.position(), Menu::Actions(prop)));
                cx.notify();
            }));

        let reset_ids = ids.to_vec();
        let reset = div()
            .id(SharedString::from(format!("prop-reset-{prop}")))
            .w(px(14.))
            .flex_none()
            .text_color(theme::text_muted())
            .when(is_set, |reset| {
                reset
                    .child("↺")
                    .cursor_pointer()
                    .hover(|style| style.text_color(theme::text()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let ids = reset_ids.clone();
                        let _ = this.document.update(cx, |doc, cx| {
                            if ids.len() == 1 {
                                doc.set_prop(ids[0], prop, None, cx)
                            } else {
                                let edits =
                                    ids.iter().map(|id| (*id, prop.to_string(), None)).collect();
                                doc.set_props(format!("Reset {prop}"), edits, cx)
                            }
                        });
                    }))
            });

        // Insert Keyframe: a keyframe at the playhead with the value shown now.
        let keyframe = div()
            .id(SharedString::from(format!("prop-keyframe-{prop}")))
            .w(px(12.))
            .flex_none()
            .when(single, |keyframe| {
                keyframe
                    .cursor_pointer()
                    .text_color(if keyed_here {
                        theme::animated()
                    } else if animated {
                        theme::text()
                    } else {
                        theme::text_muted()
                    })
                    .hover(|style| style.text_color(theme::animated()))
                    .child(if keyed_here { "◆" } else { "◇" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        crate::timeline_commands::insert_keyframe(&this.document, id, prop, cx);
                    }))
            });

        div()
            .id(SharedString::from(format!("prop-row-{prop}")))
            .flex()
            .items_center()
            .h(theme::ROW_HEIGHT)
            .px_2()
            .gap_2()
            .text_xs()
            .on_hover(cx.listener(move |this, hovered: &bool, _, _| {
                if *hovered {
                    this.hovered_prop = Some(prop);
                } else if this.hovered_prop == Some(prop) {
                    this.hovered_prop = None;
                }
            }))
            .child(label)
            .child(editor)
            .child(actions)
            .child(keyframe)
            .child(reset)
    }

    /// The property under the pointer and the item it shows, for context help.
    pub fn hovered_property(&self, cx: &gpui::App) -> Option<(ItemId, &'static str)> {
        Some((self.shown(cx).first().copied()?, self.hovered_prop?))
    }

    /// The Anchors section of a single item: a row per side with its target, line and
    /// margin, Fill and Center, the shared margin and Reset.
    fn anchors_section(&self, id: ItemId, cx: &mut Context<Self>) -> gpui::AnyElement {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        if let Some(reason) = layout::anchoring_blocked(scene, id) {
            return section("Anchors", vec![note(reason).into_any_element()]).into_any_element();
        }
        let anchors = Anchors::read(scene, id);
        let in_state = doc.active_state().is_some();
        let target = self.default_target.clone();
        let Some(fields) = &self.fields else {
            return div().into_any_element();
        };
        let margin_field = |name: &str| fields.margins.get(name).cloned();

        let mut rows = Vec::new();
        let fill_on = anchors.fill.is_some();
        let center_on = anchors.center_in.is_some();
        rows.push(
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .h(theme::ROW_HEIGHT)
                .text_xs()
                .child(
                    toggle("anchor-fill", "Fill", fill_on).on_click(cx.listener({
                        let target = target.clone();
                        move |this, _, _, cx| {
                            let target = target.clone();
                            if fill_on {
                                layout::apply(
                                    &this.document,
                                    "Reset anchors",
                                    |d| layout::reset_ops(d, id),
                                    cx,
                                );
                            } else {
                                layout::apply(
                                    &this.document,
                                    format!("Fill {target}"),
                                    |d| layout::fill_ops(d, id, &target),
                                    cx,
                                );
                            }
                        }
                    })),
                )
                .child(
                    toggle("anchor-center", "Center", center_on).on_click(cx.listener({
                        let target = target.clone();
                        move |this, _, _, cx| {
                            let target = target.clone();
                            if center_on {
                                layout::apply(
                                    &this.document,
                                    "Reset anchors",
                                    |d| layout::reset_ops(d, id),
                                    cx,
                                );
                            } else {
                                layout::apply(
                                    &this.document,
                                    format!("Center in {target}"),
                                    |d| layout::center_ops(d, id, &target),
                                    cx,
                                );
                            }
                        }
                    })),
                )
                .child(div().text_color(theme::text_muted()).child("in"))
                .child(
                    picker("anchor-default-target", fill_or(&anchors, &target)).on_click(
                        cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                            this.menu = Some((event.position(), Menu::DefaultTarget));
                            cx.notify();
                        }),
                    ),
                )
                .child(div().flex_1())
                .child(
                    small_button("anchor-reset", "Reset", !anchors.is_empty()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            layout::apply(
                                &this.document,
                                "Reset anchors",
                                |d| layout::reset_ops(d, id),
                                cx,
                            );
                        }),
                    ),
                )
                .into_any_element(),
        );

        for side in Side::ALL {
            let anchor = anchors.side(side).cloned();
            let on = anchor.is_some();
            let shown = anchor
                .clone()
                .unwrap_or_else(|| Anchor::new(target.clone(), side.default_line(&target)));
            let next_line = {
                let lines = side.lines();
                let ix = lines.iter().position(|l| *l == shown.line).unwrap_or(0);
                lines[(ix + 1) % lines.len()]
            };
            let name = side.name();
            let margin_name = side.margin_name();
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h(theme::ROW_HEIGHT)
                    .text_xs()
                    .child(
                        toggle(
                            SharedString::from(format!("anchor-{name}")),
                            side.label(),
                            on,
                        )
                        .w(px(66.))
                        .on_click(cx.listener({
                            let shown = shown.clone();
                            move |this, _, _, cx| {
                                let anchor = (!on).then(|| shown.clone());
                                let label = if on {
                                    format!("Remove {} anchor", side.label())
                                } else {
                                    format!("Anchor {} to {}", side.label(), shown.target)
                                };
                                layout::apply(
                                    &this.document,
                                    label,
                                    |d| layout::anchor_ops(d, id, side, anchor),
                                    cx,
                                );
                            }
                        })),
                    )
                    .child(
                        picker(
                            SharedString::from(format!("anchor-target-{name}")),
                            shown.target.clone(),
                        )
                        .when(!on, |p| p.text_color(theme::text_muted()))
                        .on_click(cx.listener(
                            move |this, event: &gpui::ClickEvent, _, cx| {
                                this.menu = Some((event.position(), Menu::SideTarget(side)));
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        picker(
                            SharedString::from(format!("anchor-line-{name}")),
                            format!(".{}", shown.line.label().to_lowercase()),
                        )
                        .when(!on, |p| p.text_color(theme::text_muted()))
                        .on_click(cx.listener({
                            let target = shown.target.clone();
                            move |this, _, _, cx| {
                                let anchor = Anchor::new(target.clone(), next_line);
                                layout::apply(
                                    &this.document,
                                    format!("Anchor {} to {}", side.label(), target),
                                    |d| layout::anchor_ops(d, id, side, Some(anchor)),
                                    cx,
                                );
                            }
                        })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(18.))
                            .children(margin_field(&margin_name)),
                    )
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .h(theme::ROW_HEIGHT)
                .text_xs()
                .child(
                    div()
                        .w(px(90.))
                        .text_color(theme::text_muted())
                        .child("Margins"),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(18.))
                        .children(margin_field("anchors.margins")),
                )
                .into_any_element(),
        );
        if in_state {
            rows.push(note("Anchors apply to every state.").into_any_element());
        }
        section("Anchors", rows).into_any_element()
    }

    /// Align and Distribute for several items.
    fn arrange_section(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let align_to = self.align_to;
        let mut align_h: Vec<_> = Align::ALL
            .into_iter()
            .map(|how| {
                small_button(
                    SharedString::from(format!("align-{how:?}")),
                    how.short(),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let to = match this.align_to {
                        AlignTo::KeyObject(_) => match this.shown(cx).first() {
                            Some(key) => AlignTo::KeyObject(*key),
                            None => return,
                        },
                        to => to,
                    };
                    layout::arrange_selection(
                        &this.document,
                        how.label(),
                        |d, s, ids| layout::align_ops(d, s, ids, how, to),
                        cx,
                    );
                }))
                .into_any_element()
            })
            .collect();
        let align_v = align_h.split_off(3);
        let mut distribute_h: Vec<_> = Align::ALL
            .into_iter()
            .map(|how| {
                small_button(
                    SharedString::from(format!("distribute-{how:?}")),
                    how.short(),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    layout::arrange_selection(
                        &this.document,
                        "Distribute",
                        |d, s, ids| layout::distribute_ops(d, s, ids, Distribute::Lines(how)),
                        cx,
                    );
                }))
                .into_any_element()
            })
            .collect();
        let distribute_v = distribute_h.split_off(3);
        let spacing_button = |horizontal: bool, cx: &mut Context<Self>| {
            small_button(
                if horizontal {
                    "distribute-spacing-h"
                } else {
                    "distribute-spacing-v"
                },
                if horizontal { "⇹ H" } else { "⇳ V" },
                true,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(fields) = &this.fields else { return };
                let text = fields.spacing.read(cx).text().to_string();
                let spacing = match parse_margin(&text) {
                    Ok(spacing) => spacing,
                    Err(()) => {
                        this.document.update(cx, |doc, cx| {
                            doc.report_error(format!("\"{}\" is not a spacing", text.trim()), cx)
                        });
                        return;
                    }
                };
                layout::arrange_selection(
                    &this.document,
                    "Distribute spacing",
                    |d, s, ids| {
                        layout::distribute_ops(
                            d,
                            s,
                            ids,
                            Distribute::Spacing {
                                horizontal,
                                spacing,
                            },
                        )
                    },
                    cx,
                );
            }))
        };
        let row = || {
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .h(theme::ROW_HEIGHT)
                .text_xs()
        };
        let caption = |text: &'static str| {
            div()
                .w(px(76.))
                .flex_none()
                .text_color(theme::text_muted())
                .child(text)
        };
        let spacing = self.fields.as_ref().map(|f| f.spacing.clone());
        let to_buttons = [
            AlignTo::Selection,
            AlignTo::Root,
            AlignTo::KeyObject(ItemId::default()),
        ]
        .into_iter()
        .map(|to| {
            let on = std::mem::discriminant(&to) == std::mem::discriminant(&align_to);
            toggle(
                SharedString::from(format!("align-to-{}", to.label())),
                to.label(),
                on,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.align_to = to;
                cx.notify();
            }))
        });
        let rows = vec![
            row()
                .child(caption("Align H"))
                .children(align_h)
                .into_any_element(),
            row()
                .child(caption("Align V"))
                .children(align_v)
                .into_any_element(),
            row()
                .child(caption("Align to"))
                .children(to_buttons)
                .into_any_element(),
            row()
                .child(caption("Distribute H"))
                .children(distribute_h)
                .into_any_element(),
            row()
                .child(caption("Distribute V"))
                .children(distribute_v)
                .into_any_element(),
            row()
                .child(caption("Spacing"))
                .child(spacing_button(true, cx))
                .child(spacing_button(false, cx))
                .child(div().w(px(60.)).h(px(18.)).children(spacing))
                .into_any_element(),
        ];
        section("Align and distribute", rows).into_any_element()
    }

    /// Applies a change to `id`'s design effects as one undo step.
    fn edit_effect(
        &mut self,
        id: ItemId,
        label: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut DesignEffect),
    ) {
        self.document.update(cx, |doc, cx| {
            let Some(mut effect) = doc.scene().item(id).and_then(|i| i.effect.clone()) else {
                return;
            };
            change(&mut effect);
            let _ = doc.transact(label.to_string(), None, cx, |tx| {
                tx.apply(Op::SetDesignEffect {
                    id,
                    effect: Some(effect),
                })
            });
        });
    }

    /// Adds design effects (one drop shadow) to `id`, importing their module if needed.
    fn add_effects(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| {
            let import = !doc.scene().has_import(DESIGN_EFFECTS_MODULE);
            let _ = doc.transact("Add design effects", None, cx, |tx| {
                if import {
                    tx.apply(Op::AddImport {
                        module: DESIGN_EFFECTS_MODULE.into(),
                    })?;
                }
                tx.apply(Op::SetDesignEffect {
                    id,
                    effect: Some(DesignEffect::with_drop_shadow()),
                })
            });
        });
    }

    /// Rebuilds the effect fields when the shown item's shadows were added or removed.
    fn ensure_effect_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let id = fields.id();
        let effect = self
            .document
            .read(cx)
            .scene()
            .item(id)
            .and_then(|item| item.effect.clone());
        let shape = effect.as_ref().map(|e| e.shadows.len());
        if fields.effect_shape == shape && (shape.is_none() || !fields.effect.is_empty()) {
            return;
        }
        let mut map = HashMap::new();
        let mut subscriptions = Vec::new();
        if let Some(effect) = &effect {
            for key in effect_keys(effect) {
                let value = effect_value(effect, &key).unwrap_or_default();
                let field = cx.new(|cx| TextField::new(value, window, cx));
                let commit_key = key.clone();
                subscriptions.push(cx.subscribe(
                    &field,
                    move |this, field, event: &TextFieldEvent, cx| {
                        let TextFieldEvent::Commit(text) = event;
                        this.commit_effect(id, &commit_key, &field, text, cx);
                    },
                ));
                map.insert(key, field);
            }
        }
        if let Some(fields) = &mut self.fields {
            fields.effect = map;
            fields.effect_shape = shape;
            fields._effect_subscriptions = subscriptions;
        }
    }

    fn commit_effect(
        &mut self,
        id: ItemId,
        key: &str,
        field: &Entity<TextField>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(mut effect) = self
            .document
            .read(cx)
            .scene()
            .item(id)
            .and_then(|item| item.effect.clone())
        else {
            return;
        };
        if set_effect_value(&mut effect, key, text).is_some() {
            if self
                .document
                .read(cx)
                .scene()
                .item(id)
                .and_then(|i| i.effect.as_ref())
                != Some(&effect)
            {
                self.document.update(cx, |doc, cx| {
                    let _ = doc.transact("Change design effect", None, cx, |tx| {
                        tx.apply(Op::SetDesignEffect {
                            id,
                            effect: Some(effect.clone()),
                        })
                    });
                });
            }
        } else {
            self.document.update(cx, |doc, cx| {
                doc.report_error(format!("\"{}\" is not a valid value here", text.trim()), cx)
            });
        }
        let shown = self
            .document
            .read(cx)
            .scene()
            .item(id)
            .and_then(|item| item.effect.as_ref())
            .and_then(|e| effect_value(e, key))
            .unwrap_or_default();
        field.update(cx, |field, cx| field.set_text(shown, cx));
    }

    /// The Effects section: Qt Design Studio's design effects on a single item.
    fn effects_section(&self, id: ItemId, cx: &mut Context<Self>) -> gpui::AnyElement {
        let effect = self
            .document
            .read(cx)
            .scene()
            .item(id)
            .and_then(|item| item.effect.clone());
        let Some(effect) = effect else {
            let add = small_button("effects-add", "Add Effects", true)
                .on_click(cx.listener(move |this, _, _, cx| this.add_effects(id, cx)));
            let row = div()
                .flex()
                .items_center()
                .px_2()
                .h(theme::ROW_HEIGHT)
                .text_xs()
                .child(add);
            return section("Effects", vec![row.into_any_element()]).into_any_element();
        };
        let field = |key: &str| {
            self.fields
                .as_ref()
                .and_then(|f| f.effect.get(key).cloned())
        };
        let row = || {
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .h(theme::ROW_HEIGHT)
                .text_xs()
        };
        let caption = |text: String| {
            div()
                .w(px(90.))
                .flex_none()
                .text_color(theme::text_muted())
                .child(text)
        };
        let input = |key: &str| div().w(px(60.)).h(px(18.)).children(field(key));
        let mut rows: Vec<gpui::AnyElement> = Vec::new();

        rows.push(
            row()
                .child(caption("Layer blur".into()))
                .child(input("layerBlur"))
                .child(
                    toggle(
                        "effects-layer-visible",
                        if effect.layer_blur_visible {
                            "Shown"
                        } else {
                            "Hidden"
                        },
                        effect.layer_blur_visible,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_effect(id, "Toggle layer blur", cx, |e| {
                            e.layer_blur_visible = !e.layer_blur_visible
                        })
                    })),
                )
                .into_any_element(),
        );
        rows.push(
            row()
                .child(caption("Bg blur".into()))
                .child(input("backgroundBlur"))
                .child(
                    toggle(
                        "effects-background-visible",
                        if effect.background_blur_visible {
                            "Shown"
                        } else {
                            "Hidden"
                        },
                        effect.background_blur_visible,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_effect(id, "Toggle background blur", cx, |e| {
                            e.background_blur_visible = !e.background_blur_visible
                        })
                    })),
                )
                .child(
                    picker(
                        "effects-background-layer",
                        effect
                            .background_layer
                            .clone()
                            .unwrap_or_else(|| "no layer".into()),
                    )
                    .on_click(cx.listener(
                        |this, event: &gpui::ClickEvent, _, cx| {
                            this.menu = Some((event.position(), Menu::BackgroundLayer));
                            cx.notify();
                        },
                    )),
                )
                .into_any_element(),
        );
        for (i, shadow) in effect.shadows.iter().enumerate() {
            let inner = shadow.inner;
            let visible = shadow.visible;
            let behind = shadow.show_behind;
            rows.push(
                row()
                    .mt_1()
                    .child(
                        toggle(
                            ("effects-kind", i),
                            if inner { "Inner shadow" } else { "Drop shadow" },
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_effect(id, "Change shadow type", cx, |e| {
                                let s = &mut e.shadows[i];
                                s.inner = !s.inner;
                                s.show_behind = !s.inner;
                            })
                        })),
                    )
                    .child(
                        toggle(
                            ("effects-visible", i),
                            if visible { "Shown" } else { "Hidden" },
                            visible,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_effect(id, "Toggle shadow", cx, |e| {
                                e.shadows[i].visible = !e.shadows[i].visible
                            })
                        })),
                    )
                    .when(!inner, |row| {
                        row.child(
                            toggle(("effects-behind", i), "Show behind", behind).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.edit_effect(id, "Toggle show behind", cx, |e| {
                                        e.shadows[i].show_behind = !e.shadows[i].show_behind
                                    })
                                }),
                            ),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        small_button(("effects-remove-shadow", i), "✕", true).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.edit_effect(id, "Remove shadow", cx, |e| {
                                    e.shadows.remove(i);
                                })
                            }),
                        ),
                    )
                    .into_any_element(),
            );
            rows.push(
                row()
                    .child(caption("Blur, spread".into()))
                    .child(input(&format!("s{i}.blur")))
                    .child(input(&format!("s{i}.spread")))
                    .into_any_element(),
            );
            rows.push(
                row()
                    .child(caption("Offset x, y".into()))
                    .child(input(&format!("s{i}.offsetX")))
                    .child(input(&format!("s{i}.offsetY")))
                    .into_any_element(),
            );
            rows.push(
                row()
                    .child(caption("Color".into()))
                    .child(swatch(shadow.color))
                    .child(
                        div()
                            .w(px(90.))
                            .h(px(18.))
                            .children(field(&format!("s{i}.color"))),
                    )
                    .into_any_element(),
            );
        }
        rows.push(
            row()
                .mt_1()
                .child(
                    small_button("effects-add-drop", "+ Drop", true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.edit_effect(id, "Add drop shadow", cx, |e| {
                                e.shadows.push(Shadow::new(false))
                            })
                        },
                    )),
                )
                .child(
                    small_button("effects-add-inner", "+ Inner", true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.edit_effect(id, "Add inner shadow", cx, |e| {
                                e.shadows.push(Shadow::new(true))
                            })
                        },
                    )),
                )
                .child(div().flex_1())
                .child(
                    small_button("effects-remove", "Remove all", true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.document.update(cx, |doc, cx| {
                                let _ = doc.transact("Remove design effects", None, cx, |tx| {
                                    tx.apply(Op::SetDesignEffect { id, effect: None })
                                });
                            });
                        },
                    )),
                )
                .into_any_element(),
        );
        rows.push(note("The canvas shows shadows; blurs show in Live Preview.").into_any_element());
        section("Effects", rows).into_any_element()
    }

    /// The project folder and its assets, if the document has been saved.
    fn project_assets(&self, cx: &gpui::App) -> Option<(std::path::PathBuf, Vec<Asset>)> {
        let path = self.document.read(cx).path()?.to_path_buf();
        let root = path.parent()?.to_path_buf();
        let assets = assets::scan(&root, Some(&path));
        Some((root, assets))
    }

    /// Sets `prop` of the shown items to `value` as one undo step.
    fn set_value(&mut self, prop: &'static str, value: Option<PropValue>, cx: &mut Context<Self>) {
        let Some(ids) = self.fields.as_ref().map(|f| f.ids.clone()) else {
            return;
        };
        let edits = ids
            .iter()
            .map(|id| (*id, prop.to_string(), value.clone()))
            .collect();
        let label = if value.is_some() {
            format!("Set {prop}")
        } else {
            format!("Reset {prop}")
        };
        let _ = self
            .document
            .update(cx, |doc, cx| doc.set_props(label, edits, cx));
        self.sync_fields(cx);
    }

    /// Binds `prop` of the shown items to the design token at `path`, importing the token
    /// module when the file does not yet.
    fn bind_to_token(&mut self, prop: &'static str, path: String, cx: &mut Context<Self>) {
        let Some(ids) = self.fields.as_ref().map(|f| f.ids.clone()) else {
            return;
        };
        self.document.update(cx, |doc, cx| {
            let import = !doc.scene().has_import(TOKENS_MODULE);
            let state = doc.active_state();
            let _ = doc.transact(format!("Bind {prop} to {path}"), None, cx, |tx| {
                if import {
                    tx.apply(Op::AddImport {
                        module: TOKENS_MODULE.into(),
                    })?;
                }
                for id in &ids {
                    tx.apply(Op::SetProp {
                        id: *id,
                        state,
                        prop: prop.to_string(),
                        value: Some(PropValue::Binding(scene::Expr::new(path.clone()))),
                    })?;
                }
                Ok(())
            });
        });
        self.sync_fields(cx);
    }

    /// Starts typing a binding for `prop` in place of its value.
    fn begin_binding(&mut self, prop: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let id = fields.id();
        let current = match self.document.read(cx).resolve(id, prop) {
            Some(PropValue::Binding(expr)) => expr.source,
            Some(value) => value.display(),
            None => String::new(),
        };
        let field = cx.new(|cx| {
            let mut field = TextField::new(current, window, cx);
            field.set_placeholder("expression, such as parent.width / 2");
            field
        });
        let subscription = cx.subscribe(&field, move |this, _, event: &TextFieldEvent, cx| {
            let TextFieldEvent::Commit(text) = event;
            let text = text.trim().to_string();
            if let Some(fields) = &mut this.fields {
                fields.binding = None;
            }
            if !text.is_empty() {
                this.set_value(prop, Some(PropValue::Binding(scene::Expr::new(text))), cx);
            }
            cx.notify();
        });
        window.focus(&gpui::Focusable::focus_handle(field.read(cx), cx), cx);
        if let Some(fields) = &mut self.fields {
            fields.binding = Some((prop, field));
            fields._effect_subscriptions.push(subscription);
        }
        cx.notify();
    }

    /// Exports `prop` of the shown item as a property alias on the root, such as
    /// `property alias buttonColor: button.color`.
    fn export_property(&mut self, prop: &'static str, cx: &mut Context<Self>) {
        let Some(id) = self.fields.as_ref().map(Fields::id) else {
            return;
        };
        self.document.update(cx, |doc, cx| {
            let scene = doc.scene();
            let root = scene.root();
            let Some(item) = scene.item(id) else { return };
            let target = if id == root {
                prop.to_string()
            } else {
                format!("{}.{prop}", item.name)
            };
            let mut props = scene.item(root).map_or(Vec::new(), |r| r.custom.clone());
            if props.iter().any(|p| {
                p.type_name == "alias" && p.value.as_ref().is_some_and(|v| v.source == target)
            }) {
                doc.report_error(format!("{target} is already exported"), cx);
                return;
            }
            let mut name = alias_name(&item.name, prop);
            let base = name.clone();
            let mut n = 2;
            while props.iter().any(|p| p.name == name) || scene.find_by_name(&name).is_some() {
                name = format!("{base}{n}");
                n += 1;
            }
            props.push(scene::CustomProperty::new(name, "alias", Some(&target)));
            let _ = doc.transact(format!("Export {target}"), None, cx, |tx| {
                tx.apply(Op::SetCustomProperties {
                    id: root,
                    properties: props,
                })
            });
        });
    }

    /// Menus for property values and actions. `None` for the anchor and layer menus.
    fn value_menu(&self, at: Menu, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let fields = self.fields.as_ref()?;
        let ids = fields.ids.clone();
        let id = ids[0];
        let single = ids.len() == 1;
        let doc = self.document.read(cx);
        let mut menu = div()
            .id("properties-menu")
            .min_w(px(160.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .py_1()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_md()
            .text_xs()
            .text_color(theme::text())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        let item = |ix: usize, label: String, enabled: bool| {
            div()
                .id(("value-menu-item", ix))
                .px_2()
                .py(px(3.))
                .whitespace_nowrap()
                .text_color(if enabled {
                    theme::text()
                } else {
                    theme::text_muted()
                })
                .when(enabled, |el| {
                    el.cursor_pointer().hover(|s| s.bg(theme::selection()))
                })
                .child(label)
        };
        let checked = |on: bool, label: &str| format!("{}{label}", if on { "✓ " } else { "   " });
        match at {
            Menu::Enum(prop) => {
                let names = doc
                    .scene()
                    .type_info(id)
                    .and_then(|info| info.prop(prop))
                    .and_then(|spec| match spec.kind {
                        PropKind::Enum(names) => Some(names),
                        _ => None,
                    })?;
                let current = doc
                    .resolve(id, prop)
                    .and_then(|v| v.as_str().map(str::to_string));
                for (ix, name) in names.iter().enumerate() {
                    let on = current.as_deref() == Some(*name);
                    let label = enum_label(name);
                    menu = menu.child(item(ix, checked(on, &label), true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.menu = None;
                            this.set_value(prop, Some(PropValue::Enum((*name).into())), cx);
                        },
                    )));
                }
            }
            Menu::Effect2D => {
                for (ix, (name, _)) in scene::multi_effect::presets().into_iter().enumerate() {
                    menu = menu.child(item(ix, name.to_string(), true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.menu = None;
                            crate::commands::add_2d_effect(&this.document, id, name, cx);
                        },
                    )));
                }
            }
            Menu::ItemRef(prop) => {
                let current = match doc.resolve(id, prop) {
                    Some(PropValue::ItemRef(target)) => Some(target),
                    _ => None,
                };
                menu = menu.child(item(0, checked(current.is_none(), "null"), true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.set_value(prop, None, cx);
                    }),
                ));
                let targets: Vec<(ItemId, String)> = doc
                    .scene()
                    .flatten()
                    .into_iter()
                    .filter_map(|(target, _)| doc.scene().item(target))
                    .filter(|target| !ids.contains(&target.id))
                    .map(|target| (target.id, target.name.clone()))
                    .collect();
                for (ix, (target, name)) in targets.into_iter().enumerate() {
                    menu = menu.child(
                        item(ix + 1, checked(current == Some(target), &name), true).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.set_value(prop, Some(PropValue::ItemRef(target)), cx);
                            }),
                        ),
                    );
                }
            }
            Menu::Url(prop) => {
                let current = doc.resolve(id, prop).map(|v| v.display());
                let project = self.project_assets(cx);
                let images: Vec<String> = project
                    .as_ref()
                    .map(|(_, assets)| {
                        assets
                            .iter()
                            .filter(|a| a.kind == AssetKind::Image)
                            .map(|a| a.relative.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                if images.is_empty() {
                    menu = menu.child(item(0, "No images in the project folder".into(), false));
                }
                for (ix, path) in images.into_iter().enumerate() {
                    let on = current.as_deref() == Some(path.as_str());
                    menu = menu.child(item(ix + 1, checked(on, &path), true).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.set_value(prop, Some(PropValue::Url(path.clone())), cx);
                        }),
                    ));
                }
                let root = project.map(|(root, _)| root);
                menu =
                    menu.child(div().my_1().h(px(1.)).bg(theme::border()))
                        .child(item(10_000, "Browse...".into(), root.is_some()).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                let Some(root) = root.clone() else { return };
                                let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: Some("Choose".into()),
                                });
                                cx.spawn(async move |this, cx| {
                                    if let Ok(Ok(Some(paths))) = prompt.await {
                                        this.update(cx, |this, cx| {
                                            match assets::import(&root, &paths) {
                                                Ok(imported) => {
                                                    if let Some(asset) = imported.last() {
                                                        let path = asset.relative.clone();
                                                        this.set_value(
                                                            prop,
                                                            Some(PropValue::Url(path)),
                                                            cx,
                                                        );
                                                    }
                                                }
                                                Err(err) => this.document.update(cx, |doc, cx| {
                                                    doc.report_error(
                                                        format!("Could not add the file: {err}"),
                                                        cx,
                                                    )
                                                }),
                                            }
                                        })
                                        .ok();
                                    }
                                })
                                .detach();
                            }),
                        ));
            }
            Menu::Font(prop) => {
                let current = doc.resolve(id, prop).map(|v| v.display());
                let mut families: Vec<String> = self
                    .project_assets(cx)
                    .map(|(_, assets)| assets.into_iter().filter_map(|a| a.family).collect())
                    .unwrap_or_default();
                let project_count = families.len();
                let mut system = cx.text_system().all_font_names();
                system.sort();
                system.dedup();
                families.extend(system.into_iter().filter(|f| !f.starts_with('.')));
                for (ix, family) in families.into_iter().enumerate() {
                    if ix == project_count && project_count > 0 {
                        menu = menu.child(div().my_1().h(px(1.)).bg(theme::border()));
                    }
                    let on = current.as_deref() == Some(family.as_str());
                    menu = menu.child(
                        item(ix, checked(on, &family), true)
                            .font_family(SharedString::from(family.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.set_value(prop, Some(PropValue::String(family.clone())), cx);
                            })),
                    );
                }
            }
            Menu::Actions(prop) => {
                let is_set = ids.iter().any(|id| doc.is_set(*id, prop));
                let bound = matches!(doc.resolve(id, prop), Some(PropValue::Binding(_)));
                menu = menu
                    .child(
                        item(
                            0,
                            if bound {
                                "Edit Binding..."
                            } else {
                                "Set Binding..."
                            }
                            .into(),
                            true,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.menu = None;
                                this.begin_binding(prop, window, cx);
                            },
                        )),
                    )
                    .child(item(1, "Reset".into(), is_set).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.menu = None;
                            if is_set {
                                this.set_value(prop, None, cx);
                            }
                        },
                    )))
                    .child(
                        item(2, "Insert Keyframe".into(), single).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.menu = None;
                                if single {
                                    crate::timeline_commands::insert_keyframe(
                                        &this.document,
                                        id,
                                        prop,
                                        cx,
                                    );
                                }
                            },
                        )),
                    )
                    .child(item(3, "Export Property as Alias".into(), single).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            if single {
                                this.export_property(prop, cx);
                            }
                            cx.notify();
                        }),
                    ))
                    .child(
                        item(4, "Bind to Design Token ▸".into(), true).on_click(cx.listener(
                            move |this, _, _, cx| {
                                if let Some((at, _)) = this.menu {
                                    this.menu = Some((at, Menu::Tokens(prop)));
                                }
                                cx.notify();
                            },
                        )),
                    );
                // A plain string can be marked for translation, and a qsTr string unmarked.
                let translation = match doc.resolve(id, prop) {
                    Some(PropValue::String(text)) => Some((
                        "Mark for Translation",
                        PropValue::Binding(scene::Expr::new(crate::translations::wrap(&text))),
                    )),
                    Some(PropValue::Binding(expr)) => {
                        match crate::translations::parse_translatable(&expr.source) {
                            Some((key, false)) => {
                                Some(("Unmark for Translation", PropValue::String(key)))
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                };
                if let Some((label, value)) = translation {
                    menu = menu.child(item(5, label.into(), true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.menu = None;
                            this.set_value(prop, Some(value.clone()), cx);
                        },
                    )));
                }
            }
            Menu::Tokens(prop) => {
                let kind = doc
                    .scene()
                    .type_info(id)
                    .and_then(|info| info.prop(prop))
                    .and_then(|spec| TokenKind::for_prop(&spec.kind));
                let current = match doc.resolve(id, prop) {
                    Some(PropValue::Binding(expr)) => Some(expr.source),
                    _ => None,
                };
                let paths: Vec<String> = self
                    .tokens
                    .read(cx)
                    .set()
                    .paths()
                    .into_iter()
                    .filter(|(_, k)| Some(*k) == kind)
                    .map(|(p, _)| p)
                    .collect();
                if paths.is_empty() {
                    menu = menu.child(item(
                        0,
                        "No matching tokens: add them in the Design Tokens view".into(),
                        false,
                    ));
                }
                for (ix, path) in paths.into_iter().enumerate() {
                    let on = current.as_deref() == Some(path.as_str());
                    menu = menu.child(item(ix, checked(on, &path), true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.menu = None;
                            this.bind_to_token(prop, path.clone(), cx);
                        },
                    )));
                }
            }
            _ => return None,
        }
        Some(menu)
    }

    fn menu(&self, at: Menu, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(menu) = self.value_menu(at, cx) {
            return menu;
        }
        let Some(id) = self.fields.as_ref().map(Fields::id) else {
            return div().id("properties-menu");
        };
        let scene = self.document.read(cx).scene();
        let targets = layout::targets(scene, id);
        let anchors = Anchors::read(scene, id);
        let mut menu = div()
            .id("properties-menu")
            .min_w(px(140.))
            .py_1()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_md()
            .text_xs()
            .text_color(theme::text())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        for (ix, target) in targets.into_iter().enumerate() {
            let checked_none = at == Menu::BackgroundLayer
                && target == "parent"
                && scene
                    .item(id)
                    .and_then(|item| item.effect.as_ref())
                    .is_some_and(|e| e.background_layer.is_none());
            let current = match at {
                Menu::SideTarget(side) => anchors.side(side).map(|a| a.target.clone()),
                Menu::DefaultTarget => Some(self.default_target.clone()),
                Menu::BackgroundLayer => scene
                    .item(id)
                    .and_then(|item| item.effect.as_ref())
                    .and_then(|e| e.background_layer.clone()),
                _ => None,
            };
            let checked = checked_none || current.as_deref() == Some(target.as_str());
            // A new target starts at its default line; the same kind of target keeps the
            // line chosen before.
            let anchor_line = match at {
                Menu::SideTarget(side) => anchors
                    .side(side)
                    .filter(|a| (a.target == "parent") == (target == "parent"))
                    .map_or(side.default_line(&target), |a| a.line),
                _ => Side::Left,
            };
            menu = menu.child(
                div()
                    .id(("anchor-target-item", ix))
                    .px_2()
                    .py(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::selection()))
                    .child(format!(
                        "{}{}",
                        if checked { "✓ " } else { "   " },
                        if at == Menu::BackgroundLayer && target == "parent" {
                            "none"
                        } else {
                            target.as_str()
                        }
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        match at {
                            Menu::DefaultTarget => this.default_target = target.clone(),
                            Menu::BackgroundLayer => {
                                let layer = (target != "parent").then(|| target.clone());
                                this.edit_effect(id, "Set background layer", cx, |e| {
                                    e.background_layer = layer
                                });
                            }
                            Menu::SideTarget(side) => {
                                let anchor = Anchor::new(target.clone(), anchor_line);
                                layout::apply(
                                    &this.document,
                                    format!("Anchor {} to {target}", side.label()),
                                    |d| layout::anchor_ops(d, id, side, Some(anchor)),
                                    cx,
                                );
                            }
                            _ => {}
                        }
                        cx.notify();
                    })),
            );
        }
        menu
    }
}

/// The keys of the text fields an effect has.
fn effect_keys(effect: &DesignEffect) -> Vec<String> {
    let mut keys = vec!["layerBlur".to_string(), "backgroundBlur".to_string()];
    for i in 0..effect.shadows.len() {
        for name in ["blur", "spread", "offsetX", "offsetY", "color"] {
            keys.push(format!("s{i}.{name}"));
        }
    }
    keys
}

fn number_text(n: f64) -> String {
    PropValue::Number(n).display()
}

/// The text shown for an effect value.
fn effect_value(effect: &DesignEffect, key: &str) -> Option<String> {
    match key {
        "layerBlur" => return Some(number_text(effect.layer_blur)),
        "backgroundBlur" => return Some(number_text(effect.background_blur)),
        _ => {}
    }
    let (index, name) = key.strip_prefix('s')?.split_once('.')?;
    let shadow = effect.shadows.get(index.parse::<usize>().ok()?)?;
    Some(match name {
        "blur" => number_text(shadow.blur),
        "spread" => number_text(shadow.spread),
        "offsetX" => number_text(shadow.offset_x),
        "offsetY" => number_text(shadow.offset_y),
        "color" => shadow.color.to_hex(),
        _ => return None,
    })
}

/// Sets an effect value from typed text. `None` if the text is not valid there.
fn set_effect_value(effect: &mut DesignEffect, key: &str, text: &str) -> Option<()> {
    let text = text.trim();
    let number = || text.parse::<f64>().ok().filter(|n| n.is_finite());
    match key {
        "layerBlur" => effect.layer_blur = number().filter(|n| *n >= 0.)?,
        "backgroundBlur" => effect.background_blur = number().filter(|n| *n >= 0.)?,
        _ => {
            let (index, name) = key.strip_prefix('s')?.split_once('.')?;
            let shadow = effect.shadows.get_mut(index.parse::<usize>().ok()?)?;
            match name {
                "blur" => shadow.blur = number().filter(|n| *n >= 0.)?,
                "spread" => shadow.spread = number()?,
                "offsetX" => shadow.offset_x = number()?,
                "offsetY" => shadow.offset_y = number()?,
                "color" => shadow.color = PropKind::Color.parse(text)?.as_color()?,
                _ => return None,
            }
        }
    }
    Some(())
}

fn swatch(color: Rgba) -> gpui::Div {
    div()
        .size(px(14.))
        .flex_none()
        .rounded_sm()
        .border_1()
        .border_color(theme::border())
        .bg(gpui::Hsla::from(gpui::Rgba {
            r: color.r,
            g: color.g,
            b: color.b,
            a: color.a,
        }))
}

/// The alias name for exporting `prop` of `item`: `button` and `font.family` give
/// `buttonFontFamily`.
fn alias_name(item: &str, prop: &str) -> String {
    let mut out = item.to_string();
    for part in prop.split('.') {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

/// The Fill or Center target when one is set, else the default target.
fn fill_or(anchors: &Anchors, target: &str) -> String {
    anchors
        .fill
        .clone()
        .or_else(|| anchors.center_in.clone())
        .unwrap_or_else(|| target.to_string())
}

fn section(title: &'static str, rows: Vec<gpui::AnyElement>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .pb_1()
        .child(
            div()
                .h(theme::ROW_HEIGHT)
                .px_2()
                .flex()
                .items_center()
                .bg(theme::header_bg())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(title),
        )
        .children(rows)
}

fn note(text: &'static str) -> gpui::Div {
    div()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(theme::text_muted())
        .child(text)
}

/// A button that shows whether it is on.
fn toggle(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_1()
        .h(px(18.))
        .flex()
        .items_center()
        .rounded_sm()
        .border_1()
        .border_color(if on { theme::accent() } else { theme::border() })
        .bg(if on {
            theme::selection()
        } else {
            theme::field_bg()
        })
        .text_color(if on {
            theme::text()
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .hover(|style| style.text_color(theme::text()))
        .child(label.into())
}

/// A value that opens a menu or cycles when clicked.
fn picker(
    id: impl Into<gpui::ElementId>,
    text: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_1()
        .h(px(18.))
        .min_w(px(54.))
        .flex()
        .items_center()
        .bg(theme::field_bg())
        .border_1()
        .border_color(theme::border())
        .rounded_sm()
        .text_color(theme::text())
        .cursor_pointer()
        .child(text.into())
}

fn clickable_value(prop: &'static str, text: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(format!("prop-value-{prop}")))
        .flex_1()
        .h(px(18.))
        .px_1()
        .flex()
        .items_center()
        .bg(theme::field_bg())
        .border_1()
        .border_color(theme::border())
        .rounded_sm()
        .text_color(theme::text())
        .cursor_pointer()
        .child(text.into())
}

impl Render for Properties {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown(cx);
        if Some(&shown) != self.fields.as_ref().map(|fields| &fields.ids) {
            if shown.is_empty() {
                self.fields = None;
            } else {
                self.build_fields(shown.clone(), window, cx);
            }
        }

        let root = div().flex().flex_col().size_full().bg(theme::panel_bg());
        let Some(fields) = self.fields.as_ref() else {
            return root.child(note("Nothing selected"));
        };
        let ids = fields.ids.clone();
        let single = fields.single();
        let doc = self.document.read(cx);
        let Some(info) = doc.scene().type_info(ids[0]).cloned() else {
            return root;
        };
        let context = match doc
            .active_state()
            .and_then(|state| doc.scene().state(state))
        {
            Some(state) => format!("Editing state \"{}\"", state.name),
            None => "Editing base state".to_string(),
        };
        let title = if single {
            info.name.to_string()
        } else {
            let mut types: Vec<&str> = ids
                .iter()
                .filter_map(|id| doc.scene().item(*id))
                .map(|item| item.type_name.as_str())
                .collect();
            types.sort_unstable();
            types.dedup();
            format!("{} items: {}", ids.len(), types.join(", "))
        };

        let summary = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .child(
                div()
                    .text_color(theme::text())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when(single, |summary| {
                summary.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(90.))
                                .flex_none()
                                .text_color(theme::text_muted())
                                .child("id"),
                        )
                        .child(div().flex_1().h(px(18.)).child(fields.name.clone())),
                )
            })
            .child(div().text_color(theme::text_muted()).child(context))
            .when(single, |summary| {
                let annotation = doc
                    .scene()
                    .item(ids[0])
                    .and_then(|item| item.annotation.clone());
                let label = match &annotation {
                    Some(a) => {
                        let count = a.comments.len();
                        format!(
                            "Edit Annotation ({count} comment{})",
                            if count == 1 { "" } else { "s" }
                        )
                    }
                    None => "Add Annotation".to_string(),
                };
                summary.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(small_button("properties-annotation", label, true).on_click(
                            cx.listener(|_, _, window, cx| {
                                window.dispatch_action(Box::new(crate::actions::EditAnnotation), cx)
                            }),
                        ))
                        .children(
                            annotation
                                .filter(|a| !a.name.is_empty())
                                .map(|a| div().text_color(theme::text_muted()).child(a.name)),
                        ),
                )
            });

        let specs = common_specs(doc.scene(), &ids);
        let mut groups: Vec<&'static str> = Vec::new();
        for spec in &specs {
            if !groups.contains(&spec.group) {
                groups.push(spec.group);
            }
        }
        let mut sections: Vec<gpui::AnyElement> = Vec::new();
        if !single {
            sections.push(self.arrange_section(cx));
        }
        for group in groups {
            let rows: Vec<_> = specs
                .iter()
                .filter(|spec| spec.group == group)
                .map(|spec| self.property_row(&ids, spec, cx).into_any_element())
                .collect();
            sections.push(section(group, rows).into_any_element());
        }
        let has_fill = info.name == "Rectangle"
            || (scene::studio_shapes::is_shape(info.name) && info.name != "BorderItem");
        if single && has_fill {
            let id = ids[0];
            self.gradient_editor.update(cx, |editor, _| editor.show(id));
            sections.push(
                section(
                    "Gradient",
                    vec![self.gradient_editor.clone().into_any_element()],
                )
                .into_any_element(),
            );
        }
        // A list model, or a view whose model the List Model editor can show.
        if single
            && crate::list_model_editor::model_target(self.document.read(cx).scene(), ids[0])
                .is_some()
        {
            let doc = self.document.read(cx);
            let count = crate::list_model_editor::model_target(doc.scene(), ids[0])
                .and_then(|t| doc.scene().list_elements(t))
                .map(|e| e.len());
            let summary = match count {
                Some(n) => format!("{n} element{}", if n == 1 { "" } else { "s" }),
                None => "No list model yet".into(),
            };
            sections.push(
                section(
                    "List Model",
                    vec![div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .h(theme::ROW_HEIGHT)
                        .text_xs()
                        .child(
                            small_button("properties-list-model", "Edit List Model...", true)
                                .on_click(cx.listener(|_, _, window, cx| {
                                    window.dispatch_action(
                                        Box::new(crate::actions::EditListModel),
                                        cx,
                                    )
                                })),
                        )
                        .child(div().text_color(theme::text_muted()).child(summary))
                        .into_any_element()],
                )
                .into_any_element(),
            );
        }
        // A logic helper shows what it computes, read-only.
        let outputs = scene::logic_helper::outputs(info.name);
        if single && !outputs.is_empty() {
            let doc = self.document.read(cx);
            let eval = scene::Evaluator::new(doc.scene(), doc.active_state());
            let rows = outputs
                .iter()
                .map(|prop| {
                    let value = eval.value(ids[0], prop);
                    let text = match value.as_number() {
                        Some(n) if !matches!(value, scene::Value::Bool(_)) => {
                            format!("{}", (n * 1000.).round() / 1000.)
                        }
                        _ => value.to_text(),
                    };
                    div()
                        .flex()
                        .items_center()
                        .px_2()
                        .h(theme::ROW_HEIGHT)
                        .text_xs()
                        .child(
                            div()
                                .w(px(90.))
                                .flex_none()
                                .text_color(theme::text_muted())
                                .child(*prop),
                        )
                        .child(div().text_color(theme::accent()).child(text))
                        .into_any_element()
                })
                .collect();
            sections.push(section("Output", rows).into_any_element());
        }
        if single && info.name == scene::multi_effect::MULTI_EFFECT {
            let id = ids[0];
            let row = div()
                .flex()
                .items_center()
                .px_2()
                .h(theme::ROW_HEIGHT)
                .text_xs()
                .child(
                    small_button("effect2d-remove", "Remove Effect", true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            crate::commands::remove_2d_effect(&this.document, id, cx)
                        },
                    )),
                )
                .child(
                    div()
                        .pl_2()
                        .text_color(theme::text_muted())
                        .child("Blur and masks show in Live Preview only."),
                );
            sections.insert(
                0,
                section("2D Effect", vec![row.into_any_element()]).into_any_element(),
            );
        } else if single && info.visual {
            let row = div()
                .flex()
                .items_center()
                .px_2()
                .h(theme::ROW_HEIGHT)
                .text_xs()
                .child(
                    small_button("effect2d-add", "Add 2D Effect  ▾", true).on_click(cx.listener(
                        |this, event: &gpui::ClickEvent, _, cx| {
                            this.menu = Some((event.position(), Menu::Effect2D));
                            cx.notify();
                        },
                    )),
                );
            sections.push(section("2D Effects", vec![row.into_any_element()]).into_any_element());
        }
        if single && info.visual {
            self.ensure_effect_fields(window, cx);
            sections.push(self.effects_section(ids[0], cx));
            sections.push(self.anchors_section(ids[0], cx));
        }
        let menu = self.menu.map(|(at, kind)| {
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window()
                    .child(self.menu(kind, cx)),
            )
            .with_priority(2)
        });

        root.child(summary)
            .child(
                div()
                    .id("properties-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(sections),
            )
            .children(menu)
            .when(self.color_picker.read(cx).is_open(), |el| {
                el.child(
                    deferred(
                        anchored()
                            .position(self.color_picker_at)
                            .snap_to_window()
                            .child(self.color_picker.clone()),
                    )
                    .with_priority(2),
                )
            })
            .when(self.scrub.is_some(), |el| {
                el.child(track_drag(
                    cx.entity(),
                    Self::on_scrub_move,
                    Self::on_scrub_end,
                ))
            })
    }
}

/// An enum value as listed: without a `Qt.`, `Drag.` or `Easing.` qualifier, so
/// `Qt.LeftButton | Qt.RightButton` reads `LeftButton | RightButton`.
fn enum_label(value: &str) -> String {
    value
        .replace("Qt.", "")
        .replace("Drag.", "")
        .replace("Easing.", "")
}

/// The value typed `text` sets on a property whose values are now `current`, one per
/// item. A bound property keeps taking expressions: text that is not a plain value becomes
/// its new binding. Text shown to people is saved as `qsTr("...")` when `wrap_qstr` asks
/// for it or the text is already marked for translation.
fn parse_entry(
    spec: &PropSpec,
    text: &str,
    current: &[Option<PropValue>],
    wrap_qstr: bool,
) -> Option<PropValue> {
    let is_string = spec.kind == scene::PropKind::String;
    let typed_qstr = text.trim_start().starts_with("qsTr");
    let marked = !current.is_empty()
        && current
            .iter()
            .all(|value| value.as_ref().and_then(translated_key).is_some());
    if is_string && typed_qstr {
        return Some(PropValue::Binding(scene::Expr::new(text.trim())));
    }
    if is_string
        && crate::translations::is_display_text(spec.name)
        && !text.is_empty()
        && (wrap_qstr || marked)
    {
        return Some(PropValue::Binding(scene::Expr::new(
            crate::translations::wrap(text),
        )));
    }
    let bound = current
        .iter()
        .all(|value| matches!(value, Some(PropValue::Binding(_))));
    spec.kind.parse(text).or_else(|| {
        (bound && !text.trim().is_empty())
            .then(|| PropValue::Binding(scene::Expr::new(text.trim())))
    })
}

/// The text of a value marked for translation with `qsTr("...")`.
fn translated_key(value: &PropValue) -> Option<String> {
    match value {
        PropValue::Binding(expr) => match crate::translations::parse_translatable(&expr.source) {
            Some((key, false)) => Some(key),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn alias_names_join_item_and_property() {
        assert_eq!(super::alias_name("button", "width"), "buttonWidth");
        assert_eq!(super::alias_name("label", "font.family"), "labelFontFamily");
    }

    use super::*;

    #[test]
    fn typed_text_is_marked_for_translation() {
        let registry = scene::TypeRegistry::builtin();
        let text = registry.get("Text").unwrap().prop("text").unwrap();
        let width = registry.get("Text").unwrap().prop("width").unwrap();
        let plain = [Some(PropValue::String("Old".into()))];
        let qstr = |s: &str| PropValue::Binding(scene::Expr::new(s));
        // With the preference on, typed text is wrapped.
        assert_eq!(
            parse_entry(text, "Say \"hi\"", &plain, true),
            Some(qstr(r#"qsTr("Say \"hi\"")"#))
        );
        // Off, it stays plain, unless the text was already marked.
        assert_eq!(
            parse_entry(text, "Hi", &plain, false),
            Some(PropValue::String("Hi".into()))
        );
        let marked = [Some(qstr(r#"qsTr("Old")"#))];
        assert_eq!(
            parse_entry(text, "New", &marked, false),
            Some(qstr(r#"qsTr("New")"#))
        );
        // Typed qsTr() is kept as written; empty text is cleared to a plain string.
        assert_eq!(
            parse_entry(text, "qsTrId(\"greeting\")", &plain, false),
            Some(qstr(r#"qsTrId("greeting")"#))
        );
        assert_eq!(
            parse_entry(text, "", &marked, true),
            Some(PropValue::String(String::new()))
        );
        // Numbers are never wrapped, and the field shows a marked text as the text.
        assert_eq!(
            parse_entry(width, "12", &[None], true),
            Some(PropValue::Number(12.))
        );
        assert_eq!(
            translated_key(&marked[0].clone().unwrap()).as_deref(),
            Some("Old")
        );
        assert_eq!(translated_key(&qstr(r#"qsTrId("x")"#)), None);
    }

    #[test]
    fn effect_values_parse_and_show() {
        let mut effect = DesignEffect::with_drop_shadow();
        assert_eq!(effect_keys(&effect).len(), 7);
        assert_eq!(effect_value(&effect, "s0.offsetY").as_deref(), Some("4"));
        assert!(set_effect_value(&mut effect, "s0.blur", "12.5").is_some());
        assert!(set_effect_value(&mut effect, "s0.color", "#80ff0000").is_some());
        assert!(set_effect_value(&mut effect, "layerBlur", "-1").is_none());
        assert!(set_effect_value(&mut effect, "s1.blur", "3").is_none());
        assert!(set_effect_value(&mut effect, "s0.spread", "wide").is_none());
        assert_eq!(effect.shadows[0].blur, 12.5);
        assert_eq!(
            effect_value(&effect, "s0.color").as_deref(),
            Some("#80ff0000")
        );
    }
}

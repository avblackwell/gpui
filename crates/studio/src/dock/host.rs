//! The dock: lays the views out by the current workspace's [`Layout`], with tab strips,
//! drag and drop docking, splitters, floating views, and the workspace controls and
//! manager.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    deferred, div, prelude::*, px, relative, AnyView, App, Bounds, Context, CursorStyle, Div,
    Entity, EventEmitter, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Subscription,
    Window,
};

use super::layout::{Area, Floating, Group, Layout, Target, ViewId};
use super::workspaces::Workspaces;
use crate::graph::capture_bounds;
use crate::panels::{small_button, track_drag};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

/// The payload of a view being dragged by its tab.
#[derive(Clone)]
pub struct DragView(pub ViewId);

pub struct DragViewPreview(SharedString);

impl Render for DragViewPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_sm()
            .bg(theme::selection())
            .border_1()
            .border_color(theme::accent())
            .text_xs()
            .text_color(theme::text())
            .child(self.0.clone())
    }
}

pub enum DockEvent {
    /// Views moved, opened, closed or switched tabs.
    LayoutChanged,
}

impl EventEmitter<DockEvent> for DockHost {}

/// What a mouse drag on the dock is doing.
#[derive(Clone, Copy)]
enum Drag {
    /// The width of a side area or the height of the bottom one.
    Area { area: Area, start: f32, value: f32 },
    /// The split between groups `index` and `index + 1`.
    Split {
        area: Area,
        index: usize,
        start: f32,
        last: f32,
    },
    MoveFloating {
        index: usize,
        start: Point<Pixels>,
        x: f32,
        y: f32,
    },
    ResizeFloating {
        index: usize,
        start: Point<Pixels>,
        width: f32,
        height: f32,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Workspaces,
    Views,
}

pub type TitleFn = Box<dyn Fn(ViewId, &App) -> SharedString>;

pub struct DockHost {
    workspaces: Workspaces,
    views: HashMap<ViewId, AnyView>,
    title: TitleFn,
    drag: Option<Drag>,
    menu: Option<Menu>,
    /// The Workspace Manager, with the row picked and the name field.
    manager: Option<(usize, Entity<TextField>, Option<String>)>,
    area_bounds: HashMap<Area, Rc<Cell<Bounds<Pixels>>>>,
    /// Where each docked view's group was last drawn, for the UI tour to point at.
    view_bounds: Rc<std::cell::RefCell<HashMap<ViewId, Bounds<Pixels>>>>,
    _subscriptions: Vec<Subscription>,
}

impl DockHost {
    pub fn new(workspaces: Workspaces, views: HashMap<ViewId, AnyView>, title: TitleFn) -> Self {
        Self {
            workspaces,
            views,
            title,
            drag: None,
            menu: None,
            manager: None,
            area_bounds: Area::ALL.iter().map(|a| (*a, Rc::default())).collect(),
            view_bounds: Rc::default(),
            _subscriptions: Vec::new(),
        }
    }

    /// Where `view` was last drawn, if it is docked and shown.
    pub fn view_bounds(&self, view: ViewId) -> Option<Bounds<Pixels>> {
        self.layout()
            .is_shown(view)
            .then(|| self.view_bounds.borrow().get(&view).copied())
            .flatten()
    }

    pub fn layout(&self) -> &Layout {
        self.workspaces.layout()
    }

    pub fn locked(&self) -> bool {
        self.workspaces.locked
    }

    /// Changes the layout, saves it into the current workspace and tells listeners.
    pub fn update_layout(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Layout)) {
        let before = self.workspaces.layout().clone();
        f(self.workspaces.layout_mut());
        if *self.workspaces.layout() != before {
            self.changed(cx);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = self.workspaces.save() {
            eprintln!("could not save workspaces: {err}");
        }
        cx.emit(DockEvent::LayoutChanged);
        cx.notify();
    }

    /// Shows `view`, opening it if it is closed.
    pub fn activate(&mut self, view: ViewId, cx: &mut Context<Self>) {
        self.update_layout(cx, |l| l.activate(view));
    }

    pub fn toggle_view(&mut self, view: ViewId, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        self.update_layout(cx, |l| {
            if l.is_open(view) {
                l.close(view)
            } else {
                l.open(view)
            }
        });
    }

    pub fn switch_workspace(&mut self, index: usize, cx: &mut Context<Self>) {
        self.workspaces.switch(index);
        self.menu = None;
        self.changed(cx);
    }

    pub fn set_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.workspaces.locked = locked;
        self.changed(cx);
    }

    fn drop_view(&mut self, view: ViewId, target: Target, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        self.update_layout(cx, |l| l.move_view(view, target));
    }

    fn float(&mut self, view: ViewId, cx: &mut Context<Self>) {
        let offset = 40. + 24. * self.layout().floating.len() as f32;
        self.drop_view(
            view,
            Target::Float {
                x: 200. + offset,
                y: 60. + offset,
                width: 420.,
                height: 320.,
            },
            cx,
        );
    }

    // Mouse drags.

    fn start_drag(&mut self, drag: Drag, cx: &mut Context<Self>) {
        if !self.locked() {
            self.drag = Some(drag);
            cx.notify();
        }
    }

    fn drag_moved(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else {
            return;
        };
        let area_len = |this: &Self, area: Area| {
            let b = this.area_bounds[&area].get();
            f32::from(if area.vertical() {
                b.size.height
            } else {
                b.size.width
            })
        };
        match drag {
            Drag::Area { area, start, value } => {
                let now = match area {
                    Area::Bottom => f32::from(position.y),
                    _ => f32::from(position.x),
                };
                // Left grows to the right; right and bottom grow towards the start.
                let delta = if area == Area::Left {
                    now - start
                } else {
                    start - now
                };
                self.workspaces
                    .layout_mut()
                    .resize_area(area, value + delta);
            }
            Drag::Split {
                area,
                index,
                start,
                last,
            } => {
                let now = f32::from(if area.vertical() {
                    position.y
                } else {
                    position.x
                });
                let groups = self.layout().groups(area);
                let total: f32 = groups.iter().map(|g| g.weight).sum();
                let pair = groups.get(index).map_or(0., |g| g.weight)
                    + groups.get(index + 1).map_or(0., |g| g.weight);
                let pair_px = area_len(self, area) * pair / total.max(f32::EPSILON);
                if pair_px > 1. {
                    let fraction = (now - last) / pair_px;
                    self.workspaces
                        .layout_mut()
                        .resize_split(area, index, fraction);
                }
                self.drag = Some(Drag::Split {
                    area,
                    index,
                    start,
                    last: now,
                });
            }
            Drag::MoveFloating { index, start, x, y } => {
                if let Some(f) = self.workspaces.layout_mut().floating.get_mut(index) {
                    f.x = (x + f32::from(position.x - start.x)).max(0.);
                    f.y = (y + f32::from(position.y - start.y)).max(0.);
                }
            }
            Drag::ResizeFloating {
                index,
                start,
                width,
                height,
            } => {
                if let Some(f) = self.workspaces.layout_mut().floating.get_mut(index) {
                    f.width = (width + f32::from(position.x - start.x)).max(200.);
                    f.height = (height + f32::from(position.y - start.y)).max(120.);
                }
            }
        }
        cx.notify();
    }

    fn drag_ended(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.changed(cx);
        }
    }

    // Rendering.

    fn splitter(
        &self,
        id: SharedString,
        vertical_line: bool,
        on_down: impl Fn(&mut Self, &MouseDownEvent, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locked = self.locked();
        div()
            .id(id)
            .flex_none()
            .map(|d| {
                if vertical_line {
                    d.w(px(4.)).h_full()
                } else {
                    d.h(px(4.)).w_full()
                }
            })
            .bg(theme::border())
            .when(!locked, |d| {
                d.cursor(if vertical_line {
                    CursorStyle::ResizeLeftRight
                } else {
                    CursorStyle::ResizeUpDown
                })
                .hover(|s| s.bg(theme::accent()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        on_down(this, event, cx)
                    }),
                )
            })
    }

    fn tab(
        &self,
        view: ViewId,
        active: bool,
        place: Option<(Area, usize, usize)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locked = self.locked();
        let title = (self.title)(view, cx);
        let id = SharedString::from(format!("dock-tab-{view:?}"));
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h_full()
            .px_3()
            .cursor_pointer()
            .text_color(if active {
                theme::text()
            } else {
                theme::text_muted()
            })
            .when(active, |t| t.bg(theme::panel_bg()))
            .hover(|s| s.text_color(theme::text()))
            .child(div().whitespace_nowrap().child(title.clone()))
            .when(active && !locked, |t| {
                t.child(
                    div()
                        .id(SharedString::from(format!("dock-close-{view:?}")))
                        .px_1()
                        .rounded_sm()
                        .text_color(theme::text_muted())
                        .hover(|s| s.bg(theme::selection()).text_color(theme::text()))
                        .child("✕")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.update_layout(cx, |l| l.close(view));
                        })),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.activate(view, cx)))
            .when(!locked, |t| {
                t.on_drag(DragView(view), move |_, _, _, cx| {
                    let title = title.clone();
                    cx.new(|_| DragViewPreview(title))
                })
            })
            .when_some(place.filter(|_| !locked), |t, (area, group, tab)| {
                // Dropping on a tab puts the view before it.
                t.drag_over::<DragView>(|s, _, _, _| s.bg(theme::selection()))
                    .on_drop(cx.listener(move |this, drag: &DragView, _, cx| {
                        this.drop_view(
                            drag.0,
                            Target::Tab {
                                area,
                                group,
                                tab: Some(tab),
                            },
                            cx,
                        )
                    }))
            })
    }

    fn group(
        &self,
        area: Area,
        index: usize,
        group: &Group,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locked = self.locked();
        let tabs: Vec<_> = group
            .views
            .iter()
            .enumerate()
            .map(|(i, v)| {
                self.tab(*v, i == group.active, Some((area, index, i)), cx)
                    .into_any_element()
            })
            .collect();
        let active = group.active_view();
        let strip = div()
            .id(SharedString::from(format!("dock-strip-{area:?}-{index}")))
            .flex()
            .flex_none()
            .items_center()
            .h(theme::PANEL_HEADER_HEIGHT)
            .bg(theme::header_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .overflow_x_hidden()
            .children(tabs)
            .child(div().flex_1().h_full())
            .when_some(active.filter(|_| !locked), |s, view| {
                s.child(
                    div()
                        .id(SharedString::from(format!("dock-float-{area:?}-{index}")))
                        .px_2()
                        .cursor_pointer()
                        .text_color(theme::text_muted())
                        .hover(|s| s.text_color(theme::text()))
                        .child("↗")
                        .on_click(cx.listener(move |this, _, _, cx| this.float(view, cx))),
                )
            })
            .when(!locked, |s| {
                s.drag_over::<DragView>(|s, _, _, _| s.bg(theme::selection()))
                    .on_drop(cx.listener(move |this, drag: &DragView, _, cx| {
                        this.drop_view(
                            drag.0,
                            Target::Tab {
                                area,
                                group: index,
                                tab: None,
                            },
                            cx,
                        )
                    }))
            });
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(theme::panel_bg())
            .children(active.and_then(|v| self.views.get(&v).cloned()))
            .when(cx.has_active_drag() && !locked, |b| {
                b.child(self.drop_zones(area, index, cx))
            });
        let mut el = div()
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .overflow_hidden();
        let style = el.style();
        style.flex_grow = Some(group.weight);
        style.flex_shrink = Some(1.);
        style.flex_basis = Some(relative(0.).into());
        let record = active.map(|view| {
            let bounds = self.view_bounds.clone();
            gpui::canvas(
                move |b, _, _| {
                    bounds.borrow_mut().insert(view, b);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        });
        el.child(strip).child(body).children(record)
    }

    /// While a view is dragged, the parts of a group's body that dock it beside the
    /// group (the edges along the area) or as a tab (the middle).
    fn drop_zones(&self, area: Area, index: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let zone = |id: &str, target: Target, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!(
                    "dock-zone-{area:?}-{index}-{id}"
                )))
                .drag_over::<DragView>(|s, _, _, _| s.bg(gpui::hsla(0.58, 0.7, 0.5, 0.35)))
                .on_drop(cx.listener(move |this, drag: &DragView, _, cx| {
                    this.drop_view(drag.0, target, cx)
                }))
        };
        let before = zone("before", Target::NewGroup { area, index }, cx);
        let middle = zone(
            "tab",
            Target::Tab {
                area,
                group: index,
                tab: None,
            },
            cx,
        );
        let after = zone(
            "after",
            Target::NewGroup {
                area,
                index: index + 1,
            },
            cx,
        );
        let size = |d: gpui::Stateful<Div>, share: f32| {
            if area.vertical() {
                d.w_full().h(relative(share))
            } else {
                d.h_full().w(relative(share))
            }
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .when(area.vertical(), |d| d.flex_col())
            .child(size(before, 0.25))
            .child(size(middle, 0.5))
            .child(size(after, 0.25))
    }

    fn area(&self, area: Area, cx: &mut Context<Self>) -> Div {
        let groups = self.layout().groups(area).clone();
        let mut el = div()
            .relative()
            .flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .when(area.vertical(), |d| d.flex_col())
            .child(capture_bounds(self.area_bounds[&area].clone()));
        for (i, group) in groups.iter().enumerate() {
            if i > 0 {
                let split = i - 1;
                el = el.child(self.splitter(
                    SharedString::from(format!("dock-split-{area:?}-{split}")),
                    !area.vertical(),
                    move |this, event, cx| {
                        let now = f32::from(if area.vertical() {
                            event.position.y
                        } else {
                            event.position.x
                        });
                        this.start_drag(
                            Drag::Split {
                                area,
                                index: split,
                                start: now,
                                last: now,
                            },
                            cx,
                        )
                    },
                    cx,
                ));
            }
            el = el.child(self.group(area, i, group, cx));
        }
        el
    }

    /// While a view is dragged, a strip that docks it in an empty area.
    fn empty_area_target(&self, area: Area, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !cx.has_active_drag() || self.locked() || !self.layout().groups(area).is_empty() {
            return None;
        }
        let label = match area {
            Area::Left => "Dock left",
            Area::Right => "Dock right",
            Area::Bottom => "Dock below",
            Area::Center => "Dock here",
        };
        Some(
            div()
                .id(SharedString::from(format!("dock-empty-{area:?}")))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .map(|d| {
                    if area == Area::Bottom {
                        d.h(px(36.)).w_full()
                    } else {
                        d.w(px(36.)).h_full()
                    }
                })
                .bg(theme::header_bg())
                .border_1()
                .border_color(theme::accent())
                .text_xs()
                .text_color(theme::text_muted())
                .child(label)
                .drag_over::<DragView>(|s, _, _, _| s.bg(theme::selection()))
                .on_drop(cx.listener(move |this, drag: &DragView, _, cx| {
                    this.drop_view(drag.0, Target::NewGroup { area, index: 0 }, cx)
                })),
        )
    }

    fn floating(&self, index: usize, f: &Floating, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = self.locked();
        let view = f.view;
        let (x, y, width, height) = (f.x, f.y, f.width, f.height);
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .h(theme::PANEL_HEADER_HEIGHT)
            .bg(theme::header_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(self.tab(view, true, None, cx))
            .child(
                div()
                    .id(SharedString::from(format!("dock-move-{view:?}")))
                    .flex_1()
                    .h_full()
                    .when(!locked, |d| {
                        d.cursor(CursorStyle::OpenHand).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.update_layout(cx, |l| l.activate(view));
                                let index = this.layout().floating.len().saturating_sub(1);
                                this.start_drag(
                                    Drag::MoveFloating {
                                        index,
                                        start: event.position,
                                        x,
                                        y,
                                    },
                                    cx,
                                )
                            }),
                        )
                    }),
            )
            .when(!locked, |b| {
                b.child(
                    div()
                        .id(SharedString::from(format!("dock-redock-{view:?}")))
                        .px_2()
                        .cursor_pointer()
                        .text_color(theme::text_muted())
                        .hover(|s| s.text_color(theme::text()))
                        .child("Dock")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_layout(cx, |l| {
                                l.close(view);
                                l.open(view);
                            })
                        })),
                )
            });
        let grip = div()
            .id(SharedString::from(format!("dock-grip-{view:?}")))
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(12.))
            .when(!locked, |d| {
                d.cursor(CursorStyle::ResizeUpLeftDownRight).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.start_drag(
                            Drag::ResizeFloating {
                                index,
                                start: event.position,
                                width,
                                height,
                            },
                            cx,
                        )
                    }),
                )
            });
        deferred(
            div()
                .id(SharedString::from(format!("dock-floating-{view:?}")))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(width))
                .h(px(height))
                .flex()
                .flex_col()
                .bg(theme::panel_bg())
                .border_1()
                .border_color(theme::accent())
                .shadow_lg()
                .occlude()
                .child(bar)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .children(self.views.get(&view).cloned()),
                )
                .child(grip),
        )
        .with_priority(1 + index)
    }

    // Toolbar controls, menus and the manager.

    /// The workspace picker, Views menu and lock, for the toolbar.
    pub fn controls(this: &Entity<Self>, cx: &App) -> impl IntoElement {
        let host = this.read(cx);
        let locked = host.locked();
        let name = host.workspaces.current().name.clone();
        let menu = host.menu;
        let entity = this.clone();
        let toggle_menu = move |which: Menu| {
            let entity = entity.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                entity.update(cx, |this, cx| {
                    this.menu = if this.menu == Some(which) {
                        None
                    } else {
                        Some(which)
                    };
                    cx.notify();
                })
            }
        };
        let lock_entity = this.clone();
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .relative()
                    .child(
                        small_button("workspace-picker", format!("Workspace: {name} ▾"), true)
                            .when(menu == Some(Menu::Workspaces), |b| b.bg(theme::selection()))
                            .on_click(toggle_menu(Menu::Workspaces)),
                    )
                    .when(menu == Some(Menu::Workspaces), |d| {
                        d.child(deferred(Self::workspace_menu(this, cx)).with_priority(3))
                    }),
            )
            .child(
                div()
                    .relative()
                    .child(
                        small_button("views-menu", "Views ▾", true)
                            .when(menu == Some(Menu::Views), |b| b.bg(theme::selection()))
                            .on_click(toggle_menu(Menu::Views)),
                    )
                    .when(menu == Some(Menu::Views), |d| {
                        d.child(deferred(Self::views_menu(this, cx)).with_priority(3))
                    }),
            )
            .child(
                small_button(
                    "workspace-lock",
                    if locked { "✓ Locked" } else { "Lock" },
                    true,
                )
                .when(locked, |b| b.bg(theme::selection()))
                .on_click(move |_, _, cx| {
                    lock_entity.update(cx, |this, cx| {
                        let locked = !this.locked();
                        this.set_locked(locked, cx)
                    })
                }),
            )
    }

    fn menu_box() -> Div {
        div()
            .absolute()
            .top(px(24.))
            .right_0()
            .min_w(px(200.))
            .py_1()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_md()
            .text_xs()
            .text_color(theme::text())
    }

    fn menu_row(
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        checked: bool,
        enabled: bool,
    ) -> gpui::Stateful<Div> {
        div()
            .id(id)
            .flex()
            .gap_2()
            .px_2()
            .h(px(22.))
            .items_center()
            .when(enabled, |r| {
                r.cursor_pointer().hover(|s| s.bg(theme::selection()))
            })
            .when(!enabled, |r| r.text_color(theme::text_muted()))
            .child(div().w(px(12.)).child(if checked { "✓" } else { "" }))
            .child(div().whitespace_nowrap().child(label.into()))
    }

    fn workspace_menu(this: &Entity<Self>, cx: &App) -> impl IntoElement {
        let host = this.read(cx);
        let current = host.workspaces.current_index();
        let rows: Vec<_> = host
            .workspaces
            .list()
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let entity = this.clone();
                Self::menu_row(("workspace", i), w.name.clone(), i == current, true).on_click(
                    move |_, _, cx| entity.update(cx, |this, cx| this.switch_workspace(i, cx)),
                )
            })
            .collect();
        let reset = this.clone();
        let manage = this.clone();
        Self::menu_box()
            .id("workspace-menu")
            .occlude()
            .on_mouse_down_out({
                let entity = this.clone();
                move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.menu = None;
                        cx.notify()
                    })
                }
            })
            .children(rows)
            .child(div().my_1().h(px(1.)).bg(theme::border()))
            .child(
                Self::menu_row(
                    "workspace-reset",
                    "Reset current workspace",
                    false,
                    !host.locked(),
                )
                .on_click(move |_, _, cx| {
                    reset.update(cx, |this, cx| {
                        if this.locked() {
                            return;
                        }
                        let i = this.workspaces.current_index();
                        this.workspaces.reset(i);
                        this.menu = None;
                        this.changed(cx);
                    })
                }),
            )
            .child(
                Self::menu_row("workspace-manage", "Manage…", false, true).on_click(
                    move |_, window, cx| {
                        manage.update(cx, |this, cx| this.open_manager(window, cx))
                    },
                ),
            )
    }

    fn views_menu(this: &Entity<Self>, cx: &App) -> impl IntoElement {
        let host = this.read(cx);
        let locked = host.locked();
        let rows: Vec<_> = ViewId::ALL
            .iter()
            .map(|v| {
                let view = *v;
                let entity = this.clone();
                let open = host.layout().is_open(view);
                Self::menu_row(
                    SharedString::from(format!("view-{view:?}")),
                    view.title(),
                    open,
                    !locked,
                )
                .on_click(move |_, _, cx| entity.update(cx, |this, cx| this.toggle_view(view, cx)))
            })
            .collect();
        Self::menu_box()
            .id("views-menu")
            .occlude()
            .on_mouse_down_out({
                let entity = this.clone();
                move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.menu = None;
                        cx.notify()
                    })
                }
            })
            .children(rows)
    }

    pub fn open_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let current = self.workspaces.current_index();
        let name = self.workspaces.current().name.clone();
        let field = cx.new(|cx| TextField::new(name, window, cx));
        let sub = cx.subscribe(&field, |this, _, event: &TextFieldEvent, cx| {
            let TextFieldEvent::Commit(_) = event;
            this.rename_selected(cx);
        });
        self._subscriptions.push(sub);
        self.manager = Some((current, field, None));
        cx.notify();
    }

    fn manager_select(&mut self, index: usize, cx: &mut Context<Self>) {
        let name = self.workspaces.list()[index].name.clone();
        if let Some((selected, field, message)) = &mut self.manager {
            *selected = index;
            *message = None;
            field.update(cx, |f, cx| f.set_text(name, cx));
        }
        cx.notify();
    }

    fn manager_message(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        if let Some((_, _, m)) = &mut self.manager {
            *m = Some(message.into());
        }
        cx.notify();
    }

    fn selected(&self) -> usize {
        self.manager.as_ref().map_or(0, |(i, _, _)| *i)
    }

    fn field_text(&self, cx: &App) -> String {
        self.manager
            .as_ref()
            .map(|(_, f, _)| f.read(cx).text().to_string())
            .unwrap_or_default()
    }

    fn rename_selected(&mut self, cx: &mut Context<Self>) {
        let i = self.selected();
        let name = self.field_text(cx);
        if self.workspaces.rename(i, &name) {
            self.changed(cx);
            self.manager_select(i, cx);
        } else if self.workspaces.list()[i].name != name.trim() {
            let why = if self.workspaces.list()[i].builtin {
                "Built-in workspaces keep their names."
            } else {
                "That name is empty or already used."
            };
            self.manager_message(why, cx);
        }
    }

    fn manager_action(
        &mut self,
        action: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let i = self.selected();
        match action {
            "new" => {
                let name = self.workspaces.unique_name("Workspace");
                let i = self.workspaces.create(&name);
                self.changed(cx);
                self.manager_select(i, cx);
            }
            "clone" => {
                let name = format!("{} copy", self.workspaces.list()[i].name);
                let i = self.workspaces.clone_workspace(i, &name);
                self.changed(cx);
                self.manager_select(i, cx);
            }
            "rename" => self.rename_selected(cx),
            "delete" => {
                if self.workspaces.delete(i) {
                    self.changed(cx);
                    self.manager_select(self.workspaces.current_index(), cx);
                } else {
                    self.manager_message("Built-in workspaces cannot be deleted.", cx);
                }
            }
            "reset" => {
                self.workspaces.reset(i);
                self.changed(cx);
            }
            "switch" => self.switch_workspace(i, cx),
            "export" => {
                let name = format!("{}.json", self.workspaces.list()[i].name);
                let dir = std::env::current_dir().unwrap_or_default();
                let prompt = cx.prompt_for_new_path(&dir, Some(&name));
                cx.spawn_in(window, async move |this, cx| {
                    if let Ok(Ok(Some(path))) = prompt.await {
                        this.update(cx, |this, cx| {
                            let message = match this.workspaces.export(i, &path) {
                                Ok(()) => format!("Exported to {}", path.display()),
                                Err(err) => format!("Could not export: {err}"),
                            };
                            this.manager_message(message, cx);
                        })
                        .ok();
                    }
                })
                .detach();
            }
            "import" => {
                let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Import".into()),
                });
                cx.spawn_in(window, async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = prompt.await {
                        let Some(path) = paths.into_iter().next() else {
                            return;
                        };
                        this.update(cx, |this, cx| match this.workspaces.import(&path) {
                            Ok(i) => {
                                this.changed(cx);
                                this.manager_select(i, cx);
                            }
                            Err(err) => this.manager_message(err, cx),
                        })
                        .ok();
                    }
                })
                .detach();
            }
            _ => {}
        }
    }

    fn manager(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (selected, field, message) = self.manager.as_ref()?;
        let selected = *selected;
        let current = self.workspaces.current_index();
        let rows: Vec<_> = self
            .workspaces
            .list()
            .iter()
            .enumerate()
            .map(|(i, w)| {
                div()
                    .id(("manager-row", i))
                    .flex()
                    .justify_between()
                    .px_2()
                    .h(px(24.))
                    .items_center()
                    .cursor_pointer()
                    .when(i == selected, |r| r.bg(theme::selection()))
                    .hover(|r| r.bg(theme::header_bg()))
                    .child(format!(
                        "{}{}",
                        w.name,
                        if i == current { "  (current)" } else { "" }
                    ))
                    .child(div().text_color(theme::text_muted()).child(if w.builtin {
                        "built-in"
                    } else {
                        ""
                    }))
                    .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                        this.manager_select(i, cx);
                        if e.click_count() >= 2 {
                            this.switch_workspace(i, cx);
                        }
                    }))
            })
            .collect();
        let button = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            small_button(id, label, true).on_click(
                cx.listener(move |this, _, window, cx| this.manager_action(id, window, cx)),
            )
        };
        Some(
            deferred(
                div()
                    .id("workspace-manager-backdrop")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::hsla(0., 0., 0., 0.4))
                    .occlude()
                    .child(
                        div()
                            .w(px(460.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .p_3()
                            .bg(theme::panel_bg())
                            .border_1()
                            .border_color(theme::border())
                            .rounded_md()
                            .shadow_lg()
                            .text_xs()
                            .text_color(theme::text())
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Workspace Manager"),
                            )
                            .child(
                                div()
                                    .id("manager-list")
                                    .h(px(170.))
                                    .overflow_y_scroll()
                                    .border_1()
                                    .border_color(theme::border())
                                    .children(rows),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child("Name")
                                    .child(div().flex_1().h(px(22.)).child(field.clone()))
                                    .child(button("rename", "Rename", cx)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(button("new", "New", cx))
                                    .child(button("clone", "Clone", cx))
                                    .child(button("delete", "Delete", cx))
                                    .child(button("reset", "Reset", cx))
                                    .child(button("import", "Import…", cx))
                                    .child(button("export", "Export…", cx))
                                    .child(div().flex_1())
                                    .child(button("switch", "Switch to", cx))
                                    .child(small_button("manager-close", "Close", true).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.manager = None;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .when_some(message.clone(), |d, m| {
                                d.child(div().text_color(theme::text_muted()).child(m))
                            }),
                    ),
            )
            .with_priority(5),
        )
    }
}

impl Render for DockHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = self.layout().clone();
        let left = !layout.left.is_empty();
        let right = !layout.right.is_empty();
        let bottom = !layout.bottom.is_empty();
        let (left_w, right_w, bottom_h) =
            (layout.left_width, layout.right_width, layout.bottom_height);

        let center = if layout.center.is_empty() {
            div()
                .id("dock-center-empty")
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme::app_bg())
                .text_xs()
                .text_color(theme::text_muted())
                .child("Drag a view here, or open one from Views")
                .drag_over::<DragView>(|s, _, _, _| s.bg(theme::selection()))
                .on_drop(cx.listener(|this, drag: &DragView, _, cx| {
                    this.drop_view(
                        drag.0,
                        Target::NewGroup {
                            area: Area::Center,
                            index: 0,
                        },
                        cx,
                    )
                }))
                .into_any_element()
        } else {
            self.area(Area::Center, cx).into_any_element()
        };

        let middle = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(div().flex_1().min_h_0().child(center))
            .when(bottom, |m| {
                m.child(self.splitter(
                    "dock-resize-bottom".into(),
                    false,
                    move |this, e, cx| {
                        this.start_drag(
                            Drag::Area {
                                area: Area::Bottom,
                                start: f32::from(e.position.y),
                                value: bottom_h,
                            },
                            cx,
                        )
                    },
                    cx,
                ))
                .child(
                    div()
                        .h(px(bottom_h))
                        .flex_none()
                        .child(self.area(Area::Bottom, cx)),
                )
            })
            .children(self.empty_area_target(Area::Bottom, cx));

        let floating: Vec<_> = layout
            .floating
            .iter()
            .enumerate()
            .map(|(i, f)| self.floating(i, f, cx).into_any_element())
            .collect();

        div()
            .id("dock")
            .relative()
            .flex()
            .size_full()
            .children(self.empty_area_target(Area::Left, cx))
            .when(left, |d| {
                d.child(
                    div()
                        .w(px(left_w))
                        .flex_none()
                        .child(self.area(Area::Left, cx)),
                )
                .child(self.splitter(
                    "dock-resize-left".into(),
                    true,
                    move |this, e, cx| {
                        this.start_drag(
                            Drag::Area {
                                area: Area::Left,
                                start: f32::from(e.position.x),
                                value: left_w,
                            },
                            cx,
                        )
                    },
                    cx,
                ))
            })
            .child(middle)
            .when(right, |d| {
                d.child(self.splitter(
                    "dock-resize-right".into(),
                    true,
                    move |this, e, cx| {
                        this.start_drag(
                            Drag::Area {
                                area: Area::Right,
                                start: f32::from(e.position.x),
                                value: right_w,
                            },
                            cx,
                        )
                    },
                    cx,
                ))
                .child(
                    div()
                        .w(px(right_w))
                        .flex_none()
                        .child(self.area(Area::Right, cx)),
                )
            })
            .children(self.empty_area_target(Area::Right, cx))
            .children(floating)
            .when(self.drag.is_some(), |d| {
                d.child(track_drag(cx.entity(), Self::drag_moved, Self::drag_ended))
            })
            .children(self.manager(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    struct Blank;
    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn moves_views_and_respects_the_lock(cx: &mut TestAppContext) {
        let (dock, cx) = cx.add_window_view(|_, cx| {
            let views = ViewId::ALL
                .iter()
                .map(|v| (*v, AnyView::from(cx.new(|_| Blank))))
                .collect();
            DockHost::new(
                Workspaces::builtin(),
                views,
                Box::new(|v, _| v.title().into()),
            )
        });
        cx.run_until_parked();
        dock.update_in(cx, |dock, _, cx| {
            assert!(!dock.layout().is_shown(ViewId::Code));
            dock.activate(ViewId::Code, cx);
            assert!(dock.layout().is_shown(ViewId::Code));
            dock.drop_view(
                ViewId::Code,
                Target::NewGroup {
                    area: Area::Center,
                    index: 1,
                },
                cx,
            );
            assert_eq!(dock.layout().center.len(), 2);
            dock.float(ViewId::Navigator, cx);
            assert_eq!(dock.layout().floating.len(), 1);

            dock.set_locked(true, cx);
            dock.toggle_view(ViewId::Properties, cx);
            dock.drop_view(
                ViewId::Code,
                Target::NewGroup {
                    area: Area::Left,
                    index: 0,
                },
                cx,
            );
            assert!(dock.layout().is_open(ViewId::Properties));
            assert_eq!(dock.layout().center.len(), 2);

            dock.set_locked(false, cx);
            dock.switch_workspace(3, cx);
            assert_eq!(dock.workspaces.current().name, "Basic");
            assert!(!dock.layout().is_open(ViewId::Code));
        });
        cx.run_until_parked();
    }
}

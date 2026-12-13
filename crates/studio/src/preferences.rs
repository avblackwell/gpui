//! The Preferences dialog: theme, interface scale, snapping gaps and what shows at
//! startup. Every change applies at once and is saved.

use std::path::PathBuf;

use gpui::{div, prelude::*, px, Context, IntoElement, Render, SharedString, Window};

use crate::panels::small_button;
use crate::settings::{Settings, Theme, SCALES};
use crate::theme;

/// How much one press of − or + moves a snapping gap.
const GAP_STEP: f64 = 2.;

pub struct Preferences {
    settings: Settings,
    path: Option<PathBuf>,
    open: bool,
    /// The last save error, shown in the dialog.
    error: Option<String>,
}

impl Preferences {
    /// Loads the saved settings from `path` and applies them.
    pub fn new(path: Option<PathBuf>) -> Self {
        let settings = Settings::load(path.as_deref());
        settings.apply_globally();
        Self {
            settings,
            path,
            open: false,
            error: None,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    /// Changes the settings, applies and saves them, and redraws every window so the
    /// theme reaches each panel.
    pub fn update(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.settings.clone();
        change(&mut settings);
        let settings = settings.clamped();
        if settings == self.settings {
            return;
        }
        self.settings = settings;
        self.settings.apply_globally();
        self.error = self.settings.save(self.path.as_deref()).err();
        cx.notify();
        cx.refresh_windows();
    }

    fn section(title: &'static str) -> gpui::Div {
        div()
            .pt_2()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(title)
    }

    fn row(label: &'static str) -> gpui::Div {
        div().flex().items_center().gap_2().child(
            div()
                .w(gpui::rems(9.))
                .flex_none()
                .whitespace_nowrap()
                .text_color(theme::text_muted())
                .child(label),
        )
    }

    fn chip(id: SharedString, label: String, on: bool) -> gpui::Stateful<gpui::Div> {
        small_button(id, label, true).when(on, |b| b.bg(theme::accent()).text_color(gpui::white()))
    }

    fn check(&self, id: &'static str, label: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .child(
                div()
                    .size(px(12.))
                    .rounded_sm()
                    .border_1()
                    .border_color(theme::border())
                    .bg(if on {
                        theme::accent()
                    } else {
                        theme::field_bg()
                    }),
            )
            .child(label)
    }

    fn gap_row(
        &self,
        label: &'static str,
        id: &'static str,
        value: f64,
        set: fn(&mut Settings, f64),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        Self::row(label)
            .child(
                small_button(SharedString::from(format!("{id}-less")), "−", value > 0.).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.update(cx, |s| set(s, (value - GAP_STEP).max(0.)))
                    }),
                ),
            )
            .child(
                div()
                    .w(gpui::rems(3.))
                    .whitespace_nowrap()
                    .text_center()
                    .child(format!("{value} px")),
            )
            .child(
                small_button(SharedString::from(format!("{id}-more")), "+", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.update(cx, |s| set(s, value + GAP_STEP))
                    }),
                ),
            )
    }
}

impl Render for Preferences {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.settings.clone();
        let mut themes = Self::row("Theme");
        for (name, value) in [("Dark", Theme::Dark), ("Light", Theme::Light)] {
            themes = themes.child(
                Self::chip(
                    format!("theme-{name}").into(),
                    name.into(),
                    s.theme == value,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.update(cx, |s| s.theme = value))),
            );
        }
        let mut scales = Self::row("Interface scale");
        for scale in SCALES {
            scales = scales.child(
                Self::chip(
                    format!("scale-{scale}").into(),
                    format!("{}%", (scale * 100.).round()),
                    (s.ui_scale - scale).abs() < 0.001,
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.update(cx, |s| s.ui_scale = scale)),
                ),
            );
        }
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .w(gpui::rems(29.))
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Preferences"),
            )
            .child(Self::section("Appearance"))
            .child(themes)
            .child(scales)
            .child(Self::section("Snapping"))
            .child(self.gap_row(
                "Parent padding",
                "padding",
                s.snap_padding,
                |s, v| s.snap_padding = v,
                cx,
            ))
            .child(self.gap_row(
                "Sibling spacing",
                "spacing",
                s.snap_spacing,
                |s, v| s.snap_spacing = v,
                cx,
            ))
            .child(Self::section("Text"))
            .child(
                self.check(
                    "pref-qstr",
                    "Wrap new text in qsTr() for translation",
                    s.wrap_qstr,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.update(cx, |s| s.wrap_qstr = !s.wrap_qstr)),
                ),
            )
            .child(Self::section("Startup"))
            .child(
                self.check("pref-menu-bar", "Show the menu bar", s.show_menu_bar)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.update(cx, |s| s.show_menu_bar = !s.show_menu_bar)
                    })),
            )
            .child(
                self.check(
                    "pref-welcome",
                    "Show the Welcome page when no file is opened",
                    s.show_welcome,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update(cx, |s| s.show_welcome = !s.show_welcome)
                })),
            )
            .children(self.error.clone().map(|e| {
                div()
                    .text_color(gpui::red())
                    .child(format!("Could not save: {e}"))
            }));
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.4))
            .child(
                div()
                    .id("preferences")
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .bg(theme::panel_bg())
                    .border_1()
                    .border_color(theme::border())
                    .rounded_md()
                    .shadow_lg()
                    .text_xs()
                    .text_color(theme::text())
                    .child(body)
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(
                                small_button("pref-reset", "Restore Defaults", true).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.update(cx, |s| *s = Settings::default())
                                    }),
                                ),
                            )
                            .child(
                                small_button("pref-close", "Close", true)
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                            ),
                    ),
            )
    }
}

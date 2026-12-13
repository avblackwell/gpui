//! The Debugger view: starts the open file in the QML runtime with the JavaScript
//! debugger, and while it is stopped shows the call stack, the selected frame's local
//! variables, the breakpoints and expressions evaluated in that frame. Breakpoints are set
//! by clicking the Code view's gutter or with F9.

use gpui::{div, prelude::*, px, Context, Entity, IntoElement, Render, SharedString, Window};

use super::small_button;
use crate::actions::{
    ContinueDebugging, PauseDebugging, StartDebugging, StepInto, StepOut, StepOver, StopDebugging,
};
use crate::debugger::{Debugger, RunState};
use crate::document::Document;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

pub struct DebuggerView {
    debugger: Entity<Debugger>,
    document: Entity<Document>,
    expression: Entity<TextField>,
}

impl DebuggerView {
    pub fn new(
        debugger: Entity<Debugger>,
        document: Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let expression = cx.new(|cx| {
            let mut field = TextField::new("", window, cx);
            field.set_placeholder("Expression to evaluate, then Enter");
            field
        });
        cx.subscribe(&expression, |this, field, event: &TextFieldEvent, cx| {
            let TextFieldEvent::Commit(text) = event;
            if text.trim().is_empty() {
                return;
            }
            let text = text.clone();
            this.debugger.update(cx, |d, cx| d.evaluate(text, cx));
            field.update(cx, |field, cx| field.set_text("", cx));
        })
        .detach();
        cx.observe(&debugger, |_, _, cx| cx.notify()).detach();
        cx.observe(&document, |_, _, cx| cx.notify()).detach();
        Self {
            debugger,
            document,
            expression,
        }
    }
}

fn section(title: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .border_r_1()
        .border_color(theme::border())
        .child(
            div()
                .px_2()
                .h(theme::ROW_HEIGHT)
                .flex()
                .items_center()
                .text_size(px(10.))
                .text_color(theme::text_muted())
                .child(title),
        )
}

fn row(id: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .h(px(20.))
        .text_xs()
        .whitespace_nowrap()
        .overflow_hidden()
}

fn empty(text: &'static str) -> impl IntoElement {
    div()
        .px_2()
        .text_xs()
        .text_color(theme::text_muted())
        .child(text)
}

impl Render for DebuggerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let debugger = self.debugger.read(cx);
        let state = debugger.state().clone();
        let paused = matches!(state, RunState::Paused { .. });
        let active = debugger.is_active();
        let path = self.document.read(cx).path().map(|p| p.to_path_buf());
        let breakpoints = debugger.breakpoints(path.as_deref());
        let has_breakpoints = !breakpoints.is_empty();
        let status = match &state {
            RunState::Idle => {
                "Not running. Set breakpoints in the Code view's gutter, then Debug.".to_string()
            }
            RunState::Starting => "Starting…".into(),
            RunState::Running => "Running".into(),
            RunState::Paused { line, function } => {
                if function.is_empty() {
                    format!("Paused at line {}", line + 1)
                } else {
                    format!("Paused at line {} in {function}", line + 1)
                }
            }
        };

        let button =
            |id: &'static str, label: &'static str, enabled: bool| small_button(id, label, enabled);
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .h(theme::ROW_HEIGHT)
            .border_b_1()
            .border_color(theme::border())
            .child(if paused {
                button("debug-continue", "▶ Continue  F5", true)
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(ContinueDebugging), cx))
            } else {
                button("debug-start", "▶ Debug  F5", !active)
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(StartDebugging), cx))
            })
            .child(
                button("debug-pause", "Pause", state == RunState::Running)
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(PauseDebugging), cx)),
            )
            .child(
                button("debug-stop", "■ Stop", active)
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(StopDebugging), cx)),
            )
            .child(
                button("debug-step-over", "Step Over  F10", paused)
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(StepOver), cx)),
            )
            .child(
                button("debug-step-into", "Step Into  F11", paused)
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(StepInto), cx)),
            )
            .child(
                button("debug-step-out", "Step Out", paused)
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(StepOut), cx)),
            )
            .child({
                let path = path.clone();
                button(
                    "debug-clear-breakpoints",
                    "Clear Breakpoints",
                    has_breakpoints,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let path = path.clone();
                    this.debugger
                        .update(cx, |d, cx| d.clear_breakpoints(path.as_deref(), cx));
                }))
            })
            .child(
                div()
                    .ml_2()
                    .text_xs()
                    .text_color(if paused {
                        theme::accent()
                    } else {
                        theme::text_muted()
                    })
                    .child(status),
            );

        let selected = debugger.selected_frame();
        let mut stack = section("Call Stack");
        if debugger.frames().is_empty() {
            stack = stack.child(empty("Shown while paused."));
        }
        for (index, frame) in debugger.frames().iter().enumerate() {
            let name = if frame.function.is_empty() {
                "(anonymous)".to_string()
            } else {
                frame.function.clone()
            };
            let file = frame
                .script
                .rsplit('/')
                .next()
                .unwrap_or("")
                .trim_start_matches('.')
                .trim_end_matches(".debug.qml")
                .to_string();
            stack = stack.child(
                row(format!("debug-frame-{index}"))
                    .when(index == selected, |r| r.bg(theme::selection()))
                    .cursor_pointer()
                    .hover(|r| r.bg(theme::header_bg()))
                    .child(div().text_color(theme::text()).child(name))
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .child(format!("{file}:{}", frame.line + 1)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.debugger.update(cx, |d, cx| d.select_frame(index, cx));
                    })),
            );
        }

        let mut locals = section("Locals");
        if debugger.locals().is_empty() {
            locals = locals.child(empty(if paused {
                "No local variables."
            } else {
                "Shown while paused."
            }));
        }
        for (index, variable) in debugger.locals().iter().enumerate() {
            locals = locals.child(
                row(format!("debug-local-{index}"))
                    .child(div().text_color(theme::text()).child(variable.name.clone()))
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .child(variable.value.clone()),
                    ),
            );
        }

        let mut breaks = section("Breakpoints");
        if breakpoints.is_empty() {
            breaks = breaks.child(empty("Click a line number in Code, or press F9 there."));
        }
        for line in breakpoints {
            let path = path.clone();
            breaks = breaks.child(
                row(format!("debug-breakpoint-{line}"))
                    .child(div().size(px(8.)).rounded_full().bg(gpui::red()))
                    .child(
                        div()
                            .text_color(theme::text())
                            .child(format!("Line {}", line + 1)),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id(gpui::ElementId::Name(format!("debug-remove-{line}").into()))
                            .text_color(theme::text_muted())
                            .cursor_pointer()
                            .hover(|b| b.text_color(theme::text()))
                            .child("✕")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let path = path.clone();
                                this.debugger.update(cx, |d, cx| {
                                    d.toggle_breakpoint(path.as_deref(), line, cx)
                                });
                            })),
                    ),
            );
        }

        let mut evaluations = div()
            .id("debug-evaluations")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h(theme::ROW_HEIGHT)
                    .child(
                        div()
                            .flex_1()
                            .h(px(20.))
                            .rounded_sm()
                            .bg(theme::field_bg())
                            .text_xs()
                            .text_color(theme::text())
                            .child(self.expression.clone()),
                    )
                    .child(
                        small_button("debug-clear-evaluations", "Clear", true).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.debugger.update(cx, |d, cx| d.clear_evaluations(cx))
                            }),
                        ),
                    ),
            );
        for (index, evaluation) in debugger.evaluations().iter().enumerate().rev() {
            let (text, error) = match &evaluation.result {
                None => ("…".to_string(), false),
                Some(Ok(value)) => (value.clone(), false),
                Some(Err(message)) => (message.clone(), true),
            };
            evaluations = evaluations.child(
                row(format!("debug-evaluation-{index}"))
                    .child(
                        div()
                            .text_color(theme::text())
                            .font_family("monospace")
                            .child(evaluation.expression.clone()),
                    )
                    .child(
                        div()
                            .text_color(if error {
                                gpui::red()
                            } else {
                                theme::text_muted()
                            })
                            .child(format!("= {text}")),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(stack)
                    .child(locals)
                    .child(breaks)
                    .child(evaluations),
            )
    }
}

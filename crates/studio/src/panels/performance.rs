//! The Performance view: Qt Design Studio's QML performance monitor. Record runs the live
//! preview with frame timing on; the view shows frames a second, average and worst frame
//! times, how many frames missed the 60 fps budget, and a chart of the latest frames split
//! into polish, sync, render and swap time.

use gpui::{div, prelude::*, px, Context, Entity, Hsla, IntoElement, Render, Window};

use super::small_button;
use crate::actions::ToggleRecording;
use crate::output::OutputLog;
use crate::profiler::{self, BUDGET_MS};
use crate::theme;

/// Frames in the chart.
const CHART_FRAMES: usize = 120;
/// The chart's height in pixels, and the frame time it reaches, in milliseconds.
const CHART_HEIGHT: f32 = 120.;
const CHART_MS: f64 = 50.;

pub struct PerformanceView {
    log: Entity<OutputLog>,
}

impl PerformanceView {
    pub fn new(log: Entity<OutputLog>, cx: &mut Context<Self>) -> Self {
        cx.observe(&log, |_, _, cx| cx.notify()).detach();
        Self { log }
    }
}

fn colors() -> [(&'static str, Hsla); 4] {
    [
        ("Polish", gpui::hsla(0.75, 0.5, 0.6, 1.)),
        ("Sync", gpui::hsla(0.12, 0.8, 0.55, 1.)),
        ("Render", gpui::hsla(0.55, 0.7, 0.5, 1.)),
        ("Swap", gpui::hsla(0.35, 0.5, 0.45, 1.)),
    ]
}

fn stat(label: &'static str, value: String, warn: bool) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .min_w(px(84.))
        .child(
            div()
                .text_size(px(10.))
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(
            div()
                .text_sm()
                .text_color(if warn { gpui::red() } else { theme::text() })
                .child(value),
        )
}

impl Render for PerformanceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let recording = profiler::recording();
        let log = self.log.read(cx);
        let samples: Vec<profiler::Sample> = log.frames().iter().copied().collect();
        let stats = profiler::stats(&samples);

        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .h(theme::ROW_HEIGHT)
            .border_b_1()
            .border_color(theme::border())
            .child(
                small_button(
                    "performance-record",
                    if recording { "■ Stop" } else { "● Record" },
                    true,
                )
                .when(recording, |b| b.bg(theme::selection()))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleRecording), cx)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(if recording {
                        "Recording frames from the live preview"
                    } else {
                        "Record runs the live preview with frame timing"
                    }),
            )
            .child(div().flex_1())
            .child(small_button("performance-clear", "Clear", true).on_click(
                cx.listener(|this, _, _, cx| this.log.update(cx, |log, cx| log.clear_frames(cx))),
            ));

        let summary = div()
            .flex()
            .flex_none()
            .gap_3()
            .px_2()
            .py_1()
            .child(stat("Frames", stats.frames.to_string(), false))
            .child(stat(
                "FPS",
                stats.fps.to_string(),
                stats.frames > 0 && stats.fps < 30,
            ))
            .child(stat(
                "Average",
                format!("{:.1} ms", stats.average_ms),
                stats.average_ms > BUDGET_MS,
            ))
            .child(stat(
                "Worst",
                format!("{:.1} ms", stats.worst_ms),
                stats.worst_ms > BUDGET_MS,
            ))
            .child(stat(
                "Over 16.7 ms",
                stats.over_budget.to_string(),
                stats.over_budget > 0,
            ));

        let scale = |ms: f64| px((ms.min(CHART_MS) / CHART_MS) as f32 * CHART_HEIGHT);
        let bars = samples
            .iter()
            .rev()
            .take(CHART_FRAMES)
            .rev()
            .map(|sample| {
                let f = sample.frame;
                let parts = [f.polish, f.sync, f.render, f.swap];
                let known: f64 = parts.iter().sum();
                let mut bar = div()
                    .flex()
                    .flex_col_reverse()
                    .w(px(4.))
                    .flex_none()
                    .h(scale(f.total.max(known)));
                for ((_, color), ms) in colors().into_iter().zip(parts) {
                    if ms > 0. {
                        bar = bar.child(div().w_full().h(scale(ms)).bg(color));
                    }
                }
                // Time the parts do not cover.
                if f.total > known {
                    bar = bar.child(
                        div()
                            .w_full()
                            .h(scale(f.total - known))
                            .bg(theme::text_muted()),
                    );
                }
                bar.into_any_element()
            })
            .collect::<Vec<_>>();
        let empty = bars.is_empty();
        let chart = div()
            .relative()
            .flex()
            .items_end()
            .gap(px(1.))
            .h(px(CHART_HEIGHT))
            .mx_2()
            .border_b_1()
            .border_color(theme::border())
            .children(bars)
            .child(
                // The 60 fps budget.
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(scale(BUDGET_MS))
                    .h(px(1.))
                    .bg(gpui::red().opacity(0.6)),
            )
            .when(empty, |c| {
                c.child(
                    div()
                        .absolute()
                        .top_2()
                        .left_2()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("No frames yet. Record, then interact with the preview window."),
                )
            });
        let legend = div()
            .flex()
            .gap_3()
            .px_2()
            .py_1()
            .text_size(px(10.))
            .text_color(theme::text_muted())
            .children(colors().into_iter().map(|(label, color)| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().size(px(8.)).bg(color))
                    .child(label)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().w(px(10.)).h(px(1.)).bg(gpui::red()))
                    .child("16.7 ms (60 fps)"),
            );

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(toolbar)
            .child(summary)
            .child(chart)
            .child(legend)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use gpui::{AppContext as _, TestAppContext};

    use crate::code::preview::LivePreview;
    use crate::output::OutputLog;

    #[gpui::test]
    fn recording_collects_frames_from_the_preview(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = dir.path().join("fake-qml");
        // Prints frames only when asked for timing, as Qt does.
        std::fs::write(
            &runtime,
            "#!/bin/sh\necho 'qml: started' >&2\nif [ \"$QSG_RENDER_TIMING\" = 1 ]; then\n  echo 'qt.scenegraph.time.renderloop: Frame rendered with '\"'\"'basic'\"'\"' renderloop in 12ms, polish=1, sync=2, render=3, swap=6' >&2\n  echo 'qt.scenegraph.time.renderloop: Frame rendered with '\"'\"'basic'\"'\"' renderloop in 30ms, polish=0, sync=2, render=20, swap=8' >&2\nfi\nsleep 30\n",
        )
        .unwrap();
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();
        let log = cx.new(OutputLog::new);
        let sink = log.read_with(cx, |log, _| log.sink());
        let mut preview = LivePreview::default();
        preview.set_output(sink.clone());
        let doc = dir.path().join("Screen.qml");

        let wait = |count: usize| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while sink.lock().unwrap().len() < count && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };
        crate::profiler::set_recording(true);
        preview
            .show(Some(runtime.clone()), Some(&doc), "Item {}")
            .unwrap();
        wait(4);
        // The same text restarts once recording stops, without timing.
        crate::profiler::set_recording(false);
        preview.show(Some(runtime), Some(&doc), "Item {}").unwrap();
        wait(6);
        preview.stop();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();

        log.read_with(cx, |log, _| {
            let frames: Vec<f64> = log.frames().iter().map(|s| s.frame.total).collect();
            assert_eq!(frames, [12., 30.]);
            assert_eq!(log.frames()[1].frame.render, 20.);
            let texts: Vec<&str> = log.lines().iter().map(|l| l.text.as_str()).collect();
            assert!(texts.iter().all(|t| !t.contains("renderloop")), "{texts:?}");
            assert_eq!(texts.iter().filter(|t| **t == "qml: started").count(), 2);
            let stats = crate::profiler::stats(&log.frames().iter().copied().collect::<Vec<_>>());
            assert_eq!(stats.over_budget, 1);
            assert_eq!(stats.worst_ms, 30.);
        });
    }
}

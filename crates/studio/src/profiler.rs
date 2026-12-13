//! The QML performance monitor's data: while recording, the live preview runs with Qt's
//! scene graph timing log on (`QSG_RENDER_TIMING`), and each frame it reports is parsed
//! into a [`Frame`]. No GPUI dependency, so it is tested directly.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Whether the live preview runs with frame timing on.
static RECORDING: AtomicBool = AtomicBool::new(false);

pub fn recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

pub fn set_recording(on: bool) {
    RECORDING.store(on, Ordering::Relaxed);
}

/// The environment the preview needs for frame timing.
pub const TIMING_ENV: (&str, &str) = ("QSG_RENDER_TIMING", "1");

/// A frame budget at 60 frames a second, in milliseconds.
pub const BUDGET_MS: f64 = 1000. / 60.;

/// One rendered frame, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub total: f64,
    pub polish: f64,
    pub sync: f64,
    pub render: f64,
    pub swap: f64,
}

/// Whether `line` is part of Qt's timing log, which goes to the monitor rather than the
/// Output view.
pub fn is_timing_line(line: &str) -> bool {
    line.starts_with("qt.scenegraph.time") || line.contains("renderloop in ")
}

/// Reads `key=<number>` from `line`.
fn field(line: &str, key: &str) -> Option<f64> {
    let start = line.find(&format!("{key}="))? + key.len() + 1;
    let digits: String = line[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    digits.parse().ok()
}

/// The frame a timing line reports, if it reports one. Qt's threaded render loop writes
/// `... frame rendered in 12ms, sync=1, render=3, swap=8`, the basic loop `Frame rendered
/// with 'basic' renderloop in 12ms, polish=0, sync=1, render=3, swap=8, ...`.
pub fn parse_frame(line: &str) -> Option<Frame> {
    let lower = line.to_ascii_lowercase();
    let at = lower.find("frame rendered")?;
    let rest = &line[at..];
    let start = rest.find(" in ")? + 4;
    let digits: String = rest[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let total: f64 = digits.parse().ok()?;
    let unit = &rest[start + digits.len()..];
    let scale = if unit.starts_with("us") { 0.001 } else { 1. };
    Some(Frame {
        total: total * scale,
        polish: field(rest, "polish").unwrap_or(0.) * scale,
        sync: field(rest, "sync").unwrap_or(0.) * scale,
        render: field(rest, "render").unwrap_or(0.) * scale,
        swap: field(rest, "swap").unwrap_or(0.) * scale,
    })
}

/// A frame and when it arrived.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub at: Instant,
    pub frame: Frame,
}

/// What the monitor shows above its chart.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub frames: usize,
    /// Frames in the last second of the recording.
    pub fps: usize,
    pub average_ms: f64,
    pub worst_ms: f64,
    /// Frames that took longer than [`BUDGET_MS`].
    pub over_budget: usize,
}

pub fn stats(samples: &[Sample]) -> Stats {
    let Some(last) = samples.last() else {
        return Stats::default();
    };
    let total: f64 = samples.iter().map(|s| s.frame.total).sum();
    Stats {
        frames: samples.len(),
        fps: samples
            .iter()
            .filter(|s| last.at.duration_since(s.at).as_secs_f64() < 1.)
            .count(),
        average_ms: total / samples.len() as f64,
        worst_ms: samples.iter().map(|s| s.frame.total).fold(0., f64::max),
        over_budget: samples.iter().filter(|s| s.frame.total > BUDGET_MS).count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn frames_are_read_from_both_render_loops() {
        let threaded = "qt.scenegraph.time.renderloop: [window 0x1][render thread 0x2] syncAndRender: frame rendered in 51ms, sync=1, render=8, swap=42";
        assert!(is_timing_line(threaded));
        assert_eq!(
            parse_frame(threaded),
            Some(Frame {
                total: 51.,
                polish: 0.,
                sync: 1.,
                render: 8.,
                swap: 42.
            })
        );
        let basic = "qt.scenegraph.time.renderloop: Frame rendered with 'basic' renderloop in 16ms, polish=2, sync=0, render=3, swap=11, perWindowFrameDelta=17";
        assert_eq!(parse_frame(basic).unwrap().polish, 2.);
        assert_eq!(parse_frame(basic).unwrap().total, 16.);
        let micro = "qt.scenegraph.time.renderloop: Frame rendered with 'basic' renderloop in 1500us, polish=0, sync=100, render=400, swap=1000";
        assert_eq!(parse_frame(micro).unwrap().total, 1.5);

        let start = "qt.scenegraph.time.renderloop: [window 0x1][gui thread] polishAndSync: start, elapsed since last call: 10 ms";
        assert!(is_timing_line(start));
        assert_eq!(parse_frame(start), None);
        assert!(!is_timing_line("qml: hello"));
        assert_eq!(parse_frame("qml: frame rendered"), None);
    }

    #[test]
    fn stats_cover_the_recording() {
        assert_eq!(stats(&[]), Stats::default());
        let start = Instant::now();
        let sample = |ms: u64, total: f64| Sample {
            at: start + Duration::from_millis(ms),
            frame: Frame {
                total,
                ..Frame::default()
            },
        };
        let samples = [
            sample(0, 10.),
            sample(500, 20.),
            sample(1200, 6.),
            sample(1900, 4.),
        ];
        let stats = stats(&samples);
        assert_eq!(stats.frames, 4);
        assert_eq!(stats.fps, 2, "the last second holds two frames");
        assert_eq!(stats.average_ms, 10.);
        assert_eq!(stats.worst_ms, 20.);
        assert_eq!(stats.over_budget, 1);
    }

    #[test]
    fn recording_is_shared() {
        set_recording(true);
        assert!(recording());
        set_recording(false);
        assert!(!recording());
    }
}

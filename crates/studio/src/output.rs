//! The application output log: what the live preview prints (its `console.log` lines and
//! QML warnings) and the messages the editor shows in its status bar.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{Context, Task};

/// The most lines kept; older ones drop off.
const MAX_LINES: usize = 5000;
/// The most frames kept for the performance monitor.
const MAX_FRAMES: usize = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Preview,
    Editor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub source: Source,
    /// Printed to standard error, or an editor error.
    pub error: bool,
    pub text: String,
}

/// Where the preview's reader threads put lines until the log collects them.
pub type Sink = Arc<Mutex<Vec<Line>>>;

pub struct OutputLog {
    lines: VecDeque<Line>,
    /// Frames the preview reported while the performance monitor records.
    frames: VecDeque<crate::profiler::Sample>,
    sink: Sink,
    _collect: Task<()>,
}

impl OutputLog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let sink = Sink::default();
        let collect = cx.spawn({
            let sink = sink.clone();
            async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let lines = std::mem::take(&mut *sink.lock().unwrap());
                if lines.is_empty() {
                    continue;
                }
                if this
                    .update(cx, |log, cx| {
                        lines.into_iter().for_each(|line| log.push_line(line));
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            lines: VecDeque::new(),
            frames: VecDeque::new(),
            sink,
            _collect: collect,
        }
    }

    /// For other threads to add lines.
    pub fn sink(&self) -> Sink {
        self.sink.clone()
    }

    pub fn lines(&self) -> &VecDeque<Line> {
        &self.lines
    }

    pub fn push(
        &mut self,
        source: Source,
        error: bool,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.push_line(Line {
            source,
            error,
            text: text.into(),
        });
        cx.notify();
    }

    /// The recorded frames, oldest first.
    pub fn frames(&self) -> &VecDeque<crate::profiler::Sample> {
        &self.frames
    }

    pub fn clear_frames(&mut self, cx: &mut Context<Self>) {
        self.frames.clear();
        cx.notify();
    }

    fn push_line(&mut self, line: Line) {
        // Qt's timing log feeds the performance monitor, not the log.
        if line.source == Source::Preview && crate::profiler::is_timing_line(&line.text) {
            if let Some(frame) = crate::profiler::parse_frame(&line.text) {
                if self.frames.len() == MAX_FRAMES {
                    self.frames.pop_front();
                }
                self.frames.push_back(crate::profiler::Sample {
                    at: std::time::Instant::now(),
                    frame,
                });
            }
            return;
        }
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.lines.clear();
        cx.notify();
    }
}

/// Reads `stream` line by line on a thread of its own into `sink`.
pub fn pipe(stream: impl std::io::Read + Send + 'static, error: bool, sink: Sink) {
    std::thread::spawn(move || {
        use std::io::BufRead;
        for text in std::io::BufReader::new(stream).lines() {
            let Ok(text) = text else { break };
            sink.lock().unwrap().push(Line {
                source: Source::Preview,
                error,
                text,
            });
        }
    });
}

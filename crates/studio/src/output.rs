//! The application output log: what the live preview prints (its `console.log` lines and
//! QML warnings) and the messages the editor shows in its status bar.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{Context, Task};

/// The most lines kept; older ones drop off.
const MAX_LINES: usize = 5000;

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

    fn push_line(&mut self, line: Line) {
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

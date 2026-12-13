//! The QML debugger: runs the open file in the QML runtime with its JavaScript debugger,
//! stops at breakpoints set in the Code view's gutter, and shows the call stack, local
//! variables and expressions evaluated while paused.

pub mod protocol;
pub mod session;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Context, EventEmitter, Task};
use serde_json::{json, Value};

use session::{Event, Session};

#[derive(Clone, Debug, PartialEq)]
pub enum RunState {
    Idle,
    /// Started, waiting for the runtime's debug server.
    Starting,
    Running,
    /// Stopped at `line` (from 0).
    Paused {
        line: usize,
        function: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct StackFrame {
    pub function: String,
    /// From 0.
    pub line: usize,
    pub script: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Evaluation {
    pub expression: String,
    /// `None` until the answer comes.
    pub result: Option<Result<String, String>>,
}

/// What a request was for, to read its response.
#[derive(Clone, Debug)]
enum Pending {
    SetBreakpoint(usize),
    Backtrace,
    Scope,
    Evaluate(usize),
    Continue,
}

pub enum DebuggerEvent {
    /// Paused at a line: the Code view shows it.
    Paused(usize),
}

impl EventEmitter<DebuggerEvent> for Debugger {}

pub struct Debugger {
    session: Option<Session>,
    state: RunState,
    /// Breakpoint lines (from 0) by file. Untitled files use `None`.
    breakpoints: BTreeMap<Option<PathBuf>, BTreeSet<usize>>,
    /// The file being debugged, whose breakpoints the run uses.
    debugging: Option<Option<PathBuf>>,
    /// The debug server's id for each breakpoint line of the run.
    ids: HashMap<usize, i64>,
    pending: HashMap<u64, Pending>,
    frames: Vec<StackFrame>,
    selected_frame: usize,
    locals: Vec<Variable>,
    evaluations: Vec<Evaluation>,
    output: Option<crate::output::Sink>,
    _poll: Task<()>,
}

/// The file the debugger runs: hidden, beside the document, or in the temp folder for a
/// document not saved yet.
pub fn debug_file(document: Option<&Path>) -> PathBuf {
    match document {
        Some(path) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "document.qml".into());
            path.with_file_name(format!(".{name}.debug.qml"))
        }
        None => std::env::temp_dir().join(format!("studio-debug-{}.qml", std::process::id())),
    }
}

/// A value as the debugger shows it: strings quoted, objects by type.
fn display(value: &Value) -> String {
    let kind = value["type"].as_str().unwrap_or("");
    match &value["value"] {
        Value::String(s) if kind == "string" => format!("{s:?}"),
        Value::Null if kind == "undefined" => "undefined".into(),
        Value::Null if kind == "null" => "null".into(),
        Value::Null => kind.to_string(),
        Value::Number(n) if kind == "object" || kind == "function" => {
            // Objects carry their property count as their value.
            format!("{kind} ({n} properties)")
        }
        other => other.to_string(),
    }
}

impl Debugger {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            if this.update(cx, |this, cx| this.poll(cx)).is_err() {
                break;
            }
        });
        Self {
            session: None,
            state: RunState::Idle,
            breakpoints: BTreeMap::new(),
            debugging: None,
            ids: HashMap::new(),
            pending: HashMap::new(),
            frames: Vec::new(),
            selected_frame: 0,
            locals: Vec::new(),
            evaluations: Vec::new(),
            output: None,
            _poll: poll,
        }
    }

    pub fn set_output(&mut self, sink: crate::output::Sink) {
        self.output = Some(sink);
    }

    pub fn state(&self) -> &RunState {
        &self.state
    }

    pub fn frames(&self) -> &[StackFrame] {
        &self.frames
    }

    pub fn selected_frame(&self) -> usize {
        self.selected_frame
    }

    pub fn locals(&self) -> &[Variable] {
        &self.locals
    }

    pub fn evaluations(&self) -> &[Evaluation] {
        &self.evaluations
    }

    pub fn breakpoints(&self, file: Option<&Path>) -> BTreeSet<usize> {
        self.breakpoints
            .get(&file.map(Path::to_path_buf))
            .cloned()
            .unwrap_or_default()
    }

    /// The line the run is stopped at, for `file`.
    pub fn paused_line(&self, file: Option<&Path>) -> Option<usize> {
        let debugging = self.debugging.as_ref()?;
        if debugging.as_deref() != file {
            return None;
        }
        match &self.state {
            RunState::Paused { line, .. } => Some(
                self.frames
                    .get(self.selected_frame)
                    .map_or(*line, |frame| frame.line),
            ),
            _ => None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.state != RunState::Idle
    }

    /// Sets or removes the breakpoint on `line` (from 0) of `file`, also in a running
    /// debug session of that file.
    pub fn toggle_breakpoint(&mut self, file: Option<&Path>, line: usize, cx: &mut Context<Self>) {
        let key = file.map(Path::to_path_buf);
        let lines = self.breakpoints.entry(key.clone()).or_default();
        let added = lines.insert(line);
        if !added {
            lines.remove(&line);
        }
        if self.debugging.as_ref() == Some(&key) {
            if let Some(session) = &self.session {
                if added {
                    if let Some(seq) = session.set_breakpoint(line) {
                        self.pending.insert(seq, Pending::SetBreakpoint(line));
                    }
                } else if let Some(id) = self.ids.remove(&line) {
                    session.clear_breakpoint(id);
                }
            }
        }
        cx.notify();
    }

    pub fn clear_breakpoints(&mut self, file: Option<&Path>, cx: &mut Context<Self>) {
        for line in self.breakpoints(file) {
            self.toggle_breakpoint(file, line, cx);
        }
    }

    /// Runs `text`, the document at `document`, in `runtime` with the debugger.
    pub fn start(
        &mut self,
        runtime: Option<PathBuf>,
        document: Option<&Path>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let runtime = runtime.ok_or_else(|| {
            "No QML runtime found. Install Qt 6 and put qml on the PATH, or set QML_RUNTIME."
                .to_string()
        })?;
        self.stop(cx);
        let file = debug_file(document);
        std::fs::write(&file, text)
            .map_err(|e| format!("Could not write {}: {e}", file.display()))?;
        let lines: Vec<usize> = self.breakpoints(document).into_iter().collect();
        if let Some(sink) = &self.output {
            sink.lock().unwrap().push(crate::output::Line {
                source: crate::output::Source::Preview,
                error: false,
                text: format!("Debugging {} {}", runtime.display(), file.display()),
            });
        }
        let session = Session::start(&runtime, &file, &lines, self.output.clone())?;
        // The breakpoints set at the start answer first, in order.
        for (index, line) in lines.iter().enumerate() {
            self.pending
                .insert(index as u64 + 1, Pending::SetBreakpoint(*line));
        }
        self.session = Some(session);
        self.debugging = Some(document.map(Path::to_path_buf));
        self.state = RunState::Starting;
        cx.notify();
        Ok(())
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(mut session) = self.session.take() {
            session.stop();
            std::fs::remove_file(session.file()).ok();
        }
        self.reset();
        cx.notify();
    }

    fn reset(&mut self) {
        self.state = RunState::Idle;
        self.debugging = None;
        self.ids.clear();
        self.pending.clear();
        self.frames.clear();
        self.locals.clear();
        self.selected_frame = 0;
    }

    /// Runs on (`None`) or steps: `"next"` over, `"in"` into, `"out"` of the function.
    pub fn resume(&mut self, step: Option<&str>, cx: &mut Context<Self>) {
        if !matches!(self.state, RunState::Paused { .. }) {
            return;
        }
        if let Some(seq) = self.session.as_ref().and_then(|s| s.resume(step)) {
            self.pending.insert(seq, Pending::Continue);
            self.state = RunState::Running;
            self.frames.clear();
            self.locals.clear();
            cx.notify();
        }
    }

    /// Stops the program wherever it runs.
    pub fn pause(&mut self) {
        if self.state == RunState::Running {
            if let Some(session) = &self.session {
                session.interrupt();
            }
        }
    }

    /// Shows the variables of stack frame `index`.
    pub fn select_frame(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.frames.len() {
            return;
        }
        self.selected_frame = index;
        self.request_scope();
        cx.notify();
    }

    /// Evaluates `expression` in the selected frame, or globally while running.
    pub fn evaluate(&mut self, expression: String, cx: &mut Context<Self>) {
        let expression = expression.trim().to_string();
        if expression.is_empty() {
            return;
        }
        let index = self.evaluations.len();
        let frame = self.selected_frame;
        let seq = self.session.as_ref().and_then(|s| {
            s.request(
                "evaluate",
                Some(json!({"expression": expression, "frame": frame})),
            )
        });
        let result = match seq {
            Some(seq) => {
                self.pending.insert(seq, Pending::Evaluate(index));
                None
            }
            None => Some(Err("Start debugging to evaluate.".to_string())),
        };
        self.evaluations.push(Evaluation { expression, result });
        cx.notify();
    }

    pub fn clear_evaluations(&mut self, cx: &mut Context<Self>) {
        self.evaluations.clear();
        cx.notify();
    }

    fn request_scope(&mut self) {
        let frame = self.selected_frame;
        if let Some(seq) = self
            .session
            .as_ref()
            .and_then(|s| s.request("scope", Some(json!({"frameNumber": frame, "number": 0}))))
        {
            self.pending.insert(seq, Pending::Scope);
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else {
            return;
        };
        let events = session.take_events();
        let exited = !session.is_running();
        if events.is_empty() && !exited {
            return;
        }
        for event in events {
            self.handle(event, cx);
        }
        if exited && self.session.is_some() {
            self.stop(cx);
        }
        cx.notify();
    }

    fn handle(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Connected => {
                if self.state == RunState::Starting {
                    self.state = RunState::Running;
                }
            }
            Event::Paused { line, function, .. } => {
                self.state = RunState::Paused {
                    line,
                    function: function.clone(),
                };
                self.frames = vec![StackFrame {
                    function,
                    line,
                    script: String::new(),
                }];
                self.selected_frame = 0;
                self.locals.clear();
                if let Some(seq) = self.session.as_ref().and_then(|s| {
                    s.request("backtrace", Some(json!({"fromFrame": 0, "toFrame": 20})))
                }) {
                    self.pending.insert(seq, Pending::Backtrace);
                }
                self.request_scope();
                cx.emit(DebuggerEvent::Paused(line));
            }
            Event::Response {
                seq,
                success,
                body,
                message,
                ..
            } => {
                let Some(pending) = self.pending.remove(&seq) else {
                    return;
                };
                match pending {
                    Pending::SetBreakpoint(line) => {
                        if let Some(id) = body["breakpoint"].as_i64() {
                            self.ids.insert(line, id);
                        }
                    }
                    Pending::Backtrace => {
                        if let Some(frames) = body["frames"].as_array() {
                            self.frames = frames
                                .iter()
                                .map(|f| StackFrame {
                                    function: f["func"].as_str().unwrap_or("").to_string(),
                                    line: f["line"].as_u64().unwrap_or(0) as usize,
                                    script: f["script"].as_str().unwrap_or("").to_string(),
                                })
                                .collect();
                        }
                    }
                    Pending::Scope => {
                        self.locals = body["object"]["properties"]
                            .as_array()
                            .map(|props| {
                                props
                                    .iter()
                                    .map(|p| Variable {
                                        name: p["name"].as_str().unwrap_or("").to_string(),
                                        value: display(p),
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                    }
                    Pending::Evaluate(index) => {
                        if let Some(entry) = self.evaluations.get_mut(index) {
                            entry.result = Some(if success {
                                Ok(display(&body))
                            } else {
                                Err(message.unwrap_or_else(|| "Could not evaluate.".into()))
                            });
                        }
                    }
                    Pending::Continue => {}
                }
            }
            Event::Failed(message) => {
                if let Some(sink) = &self.output {
                    sink.lock().unwrap().push(crate::output::Line {
                        source: crate::output::Source::Preview,
                        error: true,
                        text: message,
                    });
                }
            }
            Event::Exited => {
                if let Some(mut session) = self.session.take() {
                    session.stop();
                    std::fs::remove_file(session.file()).ok();
                }
                self.reset();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_display_like_a_debugger() {
        assert_eq!(display(&json!({"type": "number", "value": 2})), "2");
        assert_eq!(display(&json!({"type": "string", "value": "hi"})), "\"hi\"");
        assert_eq!(display(&json!({"type": "undefined"})), "undefined");
        assert_eq!(display(&json!({"type": "boolean", "value": true})), "true");
        assert_eq!(
            display(&json!({"type": "object", "value": 3})),
            "object (3 properties)"
        );
        assert_eq!(display(&json!({"type": "function"})), "function");
        assert_eq!(
            debug_file(Some(Path::new("/p/Screen01.ui.qml"))),
            Path::new("/p/.Screen01.ui.qml.debug.qml")
        );
    }

    /// Plays the QML runtime's debug server: answers the handshake, records requests and
    /// replies the way qv4debugservice.cpp does.
    #[cfg(unix)]
    fn fake_server(args_file: PathBuf, requests: std::sync::mpsc::Sender<Value>) {
        use std::io::{Read, Write};
        let port: u16 = loop {
            if let Ok(text) = std::fs::read_to_string(&args_file) {
                if let Some(port) = text
                    .split("port:")
                    .nth(1)
                    .and_then(|rest| rest.split(',').next())
                    .and_then(|p| p.trim().parse().ok())
                {
                    break port;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        let mut deframer = protocol::Deframer::default();
        let mut buffer = [0u8; 4096];
        let answer = protocol::Writer::default()
            .string(protocol::CLIENT_ID)
            .int(0)
            .int(1)
            .strings(&[protocol::SERVICE])
            .finish();
        let send = |stream: &mut std::net::TcpStream, kind: &str, json: Value| {
            let message = protocol::Writer::default()
                .bytes(b"V8DEBUG")
                .bytes(kind.as_bytes())
                .bytes(json.to_string().as_bytes())
                .finish();
            let packet = protocol::Writer::default()
                .string(protocol::SERVICE)
                .bytes(&message)
                .finish();
            stream.write_all(&protocol::frame(&packet)).unwrap();
        };
        let mut said_hello = false;
        loop {
            let n = match stream.read(&mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            for packet in deframer.push(&buffer[..n]).unwrap() {
                if !said_hello {
                    said_hello = true;
                    stream.write_all(&protocol::frame(&answer)).unwrap();
                    continue;
                }
                for (kind, payload) in protocol::parse_service_packet(&packet).unwrap() {
                    if kind == "connect" {
                        // The program runs into the breakpoint.
                        send(
                            &mut stream,
                            "v8message",
                            json!({"type": "event", "event": "break", "seq": 1,
                            "body": {"sourceLine": 9, "invocationText": "bump",
                                     "script": {"name": "file:///x/.Debug.qml.debug.qml"}}}),
                        );
                        continue;
                    }
                    let request: Value = serde_json::from_slice(&payload).unwrap();
                    let seq = request["seq"].clone();
                    let command = request["command"].as_str().unwrap().to_string();
                    let body = match command.as_str() {
                        "setbreakpoint" => json!({"type": "scriptRegExp", "breakpoint": 7}),
                        "backtrace" => json!({"frames": [
                            {"func": "bump", "line": 9, "script": "file:///x/.Debug.qml.debug.qml"},
                            {"func": "expression for onTriggered", "line": 18, "script": "file:///x/.Debug.qml.debug.qml"}]}),
                        "scope" => json!({"object": {"properties": [
                            {"name": "step", "type": "number", "value": 2},
                            {"name": "next", "type": "undefined"}]}}),
                        "evaluate" => json!({"type": "number", "value": 20}),
                        _ => json!({}),
                    };
                    let success =
                        command != "evaluate" || request["arguments"]["expression"] != "oops";
                    let mut response = json!({"type": "response", "command": command,
                        "request_seq": seq, "success": success, "running": command == "continue",
                        "body": body});
                    if !success {
                        response["message"] = json!("ReferenceError: oops is not defined");
                    }
                    requests.send(request).unwrap();
                    send(&mut stream, "v8message", response);
                }
            }
        }
    }

    #[cfg(unix)]
    #[gpui::test]
    fn a_run_stops_at_breakpoints_and_shows_the_frame(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let args = dir.path().join("args");
        let runtime = dir.path().join("fake-qml");
        std::fs::write(
            &runtime,
            format!("#!/bin/sh\necho \"$1\" > {}\nsleep 30\n", args.display()),
        )
        .unwrap();
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (sender, requests) = std::sync::mpsc::channel();
        std::thread::spawn(move || fake_server(args, sender));

        let doc = dir.path().join("Debug.qml");
        let debugger = cx.new(Debugger::new);
        let mut paused_at = None;
        debugger.update(cx, |d, cx| {
            d.toggle_breakpoint(Some(&doc), 9, cx);
            d.toggle_breakpoint(Some(&doc), 3, cx);
            d.toggle_breakpoint(Some(&doc), 3, cx);
            assert_eq!(
                d.breakpoints(Some(&doc)).into_iter().collect::<Vec<_>>(),
                [9]
            );
            d.start(Some(runtime), Some(&doc), "Item {}\n", cx).unwrap();
            assert_eq!(d.state(), &RunState::Starting);
        });
        assert!(dir.path().join(".Debug.qml.debug.qml").exists());
        let settle = |cx: &mut gpui::TestAppContext, done: &dyn Fn(&Debugger) -> bool| {
            for _ in 0..200 {
                cx.executor().advance_clock(Duration::from_millis(50));
                cx.run_until_parked();
                if debugger.read_with(cx, |d, _| done(d)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the debugger did not get there");
        };
        cx.update(|cx| {
            cx.subscribe(&debugger, |_, event: &DebuggerEvent, _| {
                let DebuggerEvent::Paused(line) = event;
                assert_eq!(*line, 9);
            })
            .detach()
        });
        settle(cx, &|d| d.locals().len() == 2 && d.frames().len() == 2);
        debugger.read_with(cx, |d, _| {
            assert_eq!(
                d.state(),
                &RunState::Paused {
                    line: 9,
                    function: "bump".into()
                }
            );
            paused_at = d.paused_line(Some(&doc));
            assert_eq!(d.frames()[1].function, "expression for onTriggered");
            assert_eq!(
                d.locals(),
                [
                    Variable {
                        name: "step".into(),
                        value: "2".into()
                    },
                    Variable {
                        name: "next".into(),
                        value: "undefined".into()
                    },
                ]
            );
            assert_eq!(d.paused_line(None), None, "another file is not paused");
        });
        assert_eq!(paused_at, Some(9));
        // The breakpoint set before the start came first.
        let first: Value = requests.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(first["command"], "setbreakpoint");
        assert_eq!(first["arguments"]["target"], ".Debug.qml.debug.qml");
        assert_eq!(first["arguments"]["line"], 9);

        debugger.update(cx, |d, cx| {
            d.select_frame(1, cx);
            d.evaluate("next * 10".into(), cx);
            d.evaluate("oops".into(), cx);
        });
        settle(cx, &|d| d.evaluations().iter().all(|e| e.result.is_some()));
        debugger.read_with(cx, |d, _| {
            assert_eq!(d.selected_frame(), 1);
            assert_eq!(d.paused_line(Some(&doc)), Some(18));
            assert_eq!(d.evaluations()[0].result, Some(Ok("20".into())));
            assert_eq!(
                d.evaluations()[1].result,
                Some(Err("ReferenceError: oops is not defined".into()))
            );
        });

        // Removing the breakpoint while running clears it by the server's id; stepping
        // resumes.
        debugger.update(cx, |d, cx| {
            d.toggle_breakpoint(Some(&doc), 9, cx);
            d.resume(Some("next"), cx);
            assert_eq!(d.state(), &RunState::Running);
            assert!(d.frames().is_empty());
        });
        let seen: Vec<Value> = (0..7)
            .filter_map(|_| requests.recv_timeout(Duration::from_secs(5)).ok())
            .collect();
        let clear = seen
            .iter()
            .find(|r| r["command"] == "clearbreakpoint")
            .unwrap();
        assert_eq!(clear["arguments"]["breakpoint"], 7);
        let step = seen.iter().find(|r| r["command"] == "continue").unwrap();
        assert_eq!(step["arguments"]["stepaction"], "next");

        debugger.update(cx, |d, cx| d.stop(cx));
        debugger.read_with(cx, |d, _| assert_eq!(d.state(), &RunState::Idle));
        assert!(!dir.path().join(".Debug.qml.debug.qml").exists());
    }

    #[gpui::test]
    fn the_code_gutter_sets_breakpoints(cx: &mut gpui::TestAppContext) {
        use crate::workspace::Workspace;
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        let code = workspace.read_with(cx, |w, _| w.code().clone());
        let debugger = workspace.read_with(cx, |w, _| w.debugger().clone());
        let editor = code.read_with(cx, |c, _| c.editor().clone());
        editor.update(cx, |_, cx| {
            cx.emit(crate::code::editor::CodeEditorEvent::ToggleBreakpoint(4))
        });
        cx.run_until_parked();
        debugger.read_with(cx, |d, _| {
            assert_eq!(d.breakpoints(None).into_iter().collect::<Vec<_>>(), [4])
        });
        editor.read_with(cx, |e, _| {
            assert_eq!(e.breakpoints.iter().copied().collect::<Vec<_>>(), [4])
        });
        // F9 toggles the cursor's line: the first.
        code.update(cx, |c, cx| c.toggle_breakpoint(c.cursor_line(cx), cx));
        cx.run_until_parked();
        editor.read_with(cx, |e, _| {
            assert_eq!(e.breakpoints.iter().copied().collect::<Vec<_>>(), [0, 4])
        });
        // Without a runtime, starting says what is missing.
        let error = debugger.update(cx, |d, cx| d.start(None, None, "Item {}", cx));
        assert!(error.unwrap_err().contains("No QML runtime"));
    }
}

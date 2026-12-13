//! One debugging run: the QML runtime started with its debug server waiting on a local
//! port, a connection to it, and the requests and events of the `V8Debugger` service. No
//! GPUI dependency: events collect in a list the editor polls.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::protocol;

/// What the debug server reported.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The handshake is done and the program runs.
    Connected,
    /// Stopped at `line` (from 0) of `script`, in `function`.
    Paused {
        line: usize,
        function: String,
        script: String,
    },
    Response {
        seq: u64,
        command: String,
        success: bool,
        running: bool,
        body: Value,
        message: Option<String>,
    },
    /// The program ended or the connection closed.
    Exited,
    Failed(String),
}

pub type Events = Arc<Mutex<Vec<Event>>>;

pub struct Session {
    child: Child,
    stream: Arc<Mutex<Option<TcpStream>>>,
    events: Events,
    seq: Arc<AtomicU64>,
    /// The file the runtime runs, which breakpoints name.
    file: PathBuf,
}

/// A free local port for the debug server.
fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(listener.local_addr().map_err(|e| e.to_string())?.port())
}

fn push(events: &Events, event: Event) {
    events.lock().unwrap_or_else(|e| e.into_inner()).push(event);
}

/// The event a `v8message` payload holds.
pub fn parse_message(payload: &[u8]) -> Option<Event> {
    let value: Value = serde_json::from_slice(payload).ok()?;
    match value["type"].as_str()? {
        "event" if value["event"] == "break" => {
            let body = &value["body"];
            Some(Event::Paused {
                line: body["sourceLine"].as_u64()? as usize,
                function: body["invocationText"].as_str().unwrap_or("").to_string(),
                script: body["script"]["name"].as_str().unwrap_or("").to_string(),
            })
        }
        "response" => Some(Event::Response {
            seq: value["request_seq"].as_u64()?,
            command: value["command"].as_str().unwrap_or("").to_string(),
            success: value["success"].as_bool().unwrap_or(false),
            running: value["running"].as_bool().unwrap_or(false),
            body: value["body"].clone(),
            message: value["message"].as_str().map(str::to_string),
        }),
        _ => None,
    }
}

impl Session {
    /// Runs `file` in `runtime` with the debugger, setting `breakpoints` (lines from 0)
    /// before it starts. What the runtime prints goes to `output`.
    pub fn start(
        runtime: &Path,
        file: &Path,
        breakpoints: &[usize],
        output: Option<crate::output::Sink>,
    ) -> Result<Self, String> {
        let port = free_port()?;
        let piped = || {
            if output.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            }
        };
        let mut child = Command::new(runtime)
            .arg(format!(
                "-qmljsdebugger=port:{port},block,services:{}",
                protocol::SERVICE
            ))
            .arg(file)
            .stdin(Stdio::null())
            .stdout(piped())
            .stderr(piped())
            .spawn()
            .map_err(|e| format!("Could not start {}: {e}", runtime.display()))?;
        if let Some(sink) = &output {
            if let Some(out) = child.stdout.take() {
                crate::output::pipe(out, false, sink.clone());
            }
            if let Some(err) = child.stderr.take() {
                crate::output::pipe(err, true, sink.clone());
            }
        }
        let session = Self {
            child,
            stream: Arc::default(),
            events: Arc::default(),
            seq: Arc::new(AtomicU64::new(0)),
            file: file.to_path_buf(),
        };
        let stream = session.stream.clone();
        let events = session.events.clone();
        let seq = session.seq.clone();
        let target = session.target();
        let breakpoints = breakpoints.to_vec();
        std::thread::spawn(move || {
            if let Err(message) = run(port, &stream, &events, &seq, &target, &breakpoints) {
                push(&events, Event::Failed(message));
            }
            push(&events, Event::Exited);
            stream.lock().unwrap_or_else(|e| e.into_inner()).take();
        });
        Ok(session)
    }

    /// The name breakpoints match the running file by.
    fn target(&self) -> String {
        self.file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Takes the events that arrived since the last call.
    pub fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Whether the runtime still runs.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn send_raw(&self, kind: &str, payload: &[u8]) -> bool {
        let mut stream = self.stream.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stream) = stream.as_mut() else {
            return false;
        };
        let packet = protocol::frame(&protocol::service_message(kind, payload));
        stream.write_all(&packet).is_ok()
    }

    /// Sends a request and returns its sequence number, which its response carries.
    pub fn request(&self, command: &str, arguments: Option<Value>) -> Option<u64> {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.send_raw("v8request", &protocol::request(seq, command, arguments))
            .then_some(seq)
    }

    pub fn set_breakpoint(&self, line: usize) -> Option<u64> {
        self.request("setbreakpoint", Some(breakpoint_args(&self.target(), line)))
    }

    pub fn clear_breakpoint(&self, id: i64) -> Option<u64> {
        self.request("clearbreakpoint", Some(json!({ "breakpoint": id })))
    }

    /// Runs on, or steps (`"in"`, `"out"` or `"next"`).
    pub fn resume(&self, step: Option<&str>) -> Option<u64> {
        let arguments = step.map(|action| json!({"stepaction": action, "stepcount": 1}));
        self.request("continue", arguments)
    }

    /// Stops the program wherever it is.
    pub fn interrupt(&self) -> bool {
        self.send_raw("interrupt", b"{}")
    }

    pub fn stop(&mut self) {
        self.send_raw("disconnect", &protocol::request(0, "disconnect", None));
        self.stream.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

fn breakpoint_args(target: &str, line: usize) -> Value {
    json!({"type": "scriptRegExp", "target": target, "line": line, "enabled": true})
}

/// Connects, shakes hands, sets the first breakpoints and lets the program start, then
/// reads until the connection closes.
fn run(
    port: u16,
    shared: &Arc<Mutex<Option<TcpStream>>>,
    events: &Events,
    seq: &AtomicU64,
    target: &str,
    breakpoints: &[usize],
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut stream = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => break stream,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("Could not reach the QML debugger: {e}")),
        }
    };
    stream.set_nodelay(true).ok();
    stream
        .write_all(&protocol::frame(&protocol::hello()))
        .map_err(|e| e.to_string())?;
    let mut deframer = protocol::Deframer::default();
    let mut buffer = [0u8; 65536];
    let mut packets = std::collections::VecDeque::new();
    let mut next_packet = |stream: &mut TcpStream| -> Result<Option<Vec<u8>>, String> {
        loop {
            if let Some(packet) = packets.pop_front() {
                return Ok(Some(packet));
            }
            let n = stream.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(None);
            }
            packets.extend(
                deframer
                    .push(&buffer[..n])
                    .ok_or("The QML debugger sent a broken packet.")?,
            );
        }
    };
    let Some(answer) = next_packet(&mut stream)? else {
        return Err("The QML debugger closed the connection.".into());
    };
    let services = protocol::parse_hello(&answer).ok_or("The QML debugger did not answer.")?;
    if !services.iter().any(|s| s == protocol::SERVICE) {
        return Err(
            "This QML runtime has no JavaScript debugger. Use one built with QML debugging.".into(),
        );
    }
    // Breakpoints go in before the program starts, so the first lines can stop too.
    for line in breakpoints {
        let id = seq.fetch_add(1, Ordering::SeqCst) + 1;
        let body = protocol::request(id, "setbreakpoint", Some(breakpoint_args(target, *line)));
        stream
            .write_all(&protocol::frame(&protocol::service_message(
                "v8request",
                &body,
            )))
            .map_err(|e| e.to_string())?;
    }
    stream
        .write_all(&protocol::frame(&protocol::service_message(
            "connect", b"{}",
        )))
        .map_err(|e| e.to_string())?;
    *shared.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(stream.try_clone().map_err(|e| e.to_string())?);
    push(events, Event::Connected);
    while let Some(packet) = next_packet(&mut stream)? {
        for (kind, payload) in protocol::parse_service_packet(&packet).unwrap_or_default() {
            if kind == "v8message" {
                if let Some(event) = parse_message(&payload) {
                    push(events, event);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_become_events() {
        let pause = br#"{"body":{"breakpoints":[1],"invocationText":"bump","script":{"name":"file:///tmp/a.qml"},"sourceLine":6},"event":"break","seq":1,"type":"event"}"#;
        assert_eq!(
            parse_message(pause),
            Some(Event::Paused {
                line: 6,
                function: "bump".into(),
                script: "file:///tmp/a.qml".into()
            })
        );
        let response = br#"{"body":{"breakpoint":1,"type":"scriptRegExp"},"command":"setbreakpoint","request_seq":3,"running":true,"seq":0,"success":true,"type":"response"}"#;
        let Some(Event::Response {
            seq,
            command,
            success,
            running,
            body,
            ..
        }) = parse_message(response)
        else {
            panic!("a response");
        };
        assert_eq!(
            (seq, command.as_str(), success, running),
            (3, "setbreakpoint", true, true)
        );
        assert_eq!(body["breakpoint"], 1);
        assert_eq!(parse_message(b"{}"), None);
        assert_eq!(parse_message(b"not json"), None);
    }
}

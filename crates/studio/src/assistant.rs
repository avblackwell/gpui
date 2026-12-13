//! The AI Assistant: Claude, reached through the Anthropic Messages API, working on the
//! project's QML files with a small set of file tools, like Qt Design Studio's MCP-based
//! assistant.
//!
//! This module holds the parts that need no window: the request body, the tools and what
//! they do to the files, the record of changes a run made so they can be reverted, and
//! the HTTP transport. The AI Assistant view drives the loop: send, run the tools Claude
//! asks for, send their results, until Claude ends its turn.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const API_URL: &str = "https://api.anthropic.com";

/// The Messages endpoint, at `ANTHROPIC_BASE_URL` when that is set, as the Anthropic
/// SDKs do, for gateways and proxies.
pub fn messages_url() -> String {
    let base = std::env::var("ANTHROPIC_BASE_URL")
        .ok()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| API_URL.to_string());
    format!("{}/v1/messages", base.trim_end_matches('/'))
}
pub const API_VERSION: &str = "2026-10-21";
/// Server-side fallbacks: a request Claude's safety classifiers decline is run again on
/// Anthropic's recommended fallback model within the same call.
pub const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
pub const MAX_TOKENS: u32 = 16_000;
/// Rounds of tool calls one prompt may take before the assistant stops.
pub const MAX_ROUNDS: usize = 25;
/// Largest file the read tool returns.
const MAX_READ: usize = 200_000;
/// Most files the list tool returns.
const MAX_LIST: usize = 500;

/// The models the selector offers, by API id and label. The first is the default.
pub const MODELS: [(&str, &str); 3] = [
    ("claude-opus-5-5", "Opus 5.5"),
    ("claude-sonnet-5-5", "Sonnet 5.5"),
    ("claude-haiku-5-5", "Haiku 5.5"),
];

/// Whether `model` takes the server-side `fallbacks` parameter. Haiku has no fallback.
pub fn has_fallbacks(model: &str) -> bool {
    !model.starts_with("claude-haiku")
}

/// The assistant's saved choices, in `assistant.json` next to the other settings. The API
/// key is kept apart from `settings.json` so that file can be shared.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantSettings {
    pub model: String,
    pub api_key: String,
}

impl AssistantSettings {
    pub fn default_path() -> Option<PathBuf> {
        Some(
            crate::dock::workspaces::default_path()?
                .parent()?
                .join("assistant.json"),
        )
    }

    pub fn load(path: Option<&Path>) -> Self {
        let mut settings: Self = path
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        if !MODELS.iter().any(|(id, _)| *id == settings.model) {
            settings.model = MODELS[0].0.to_string();
        }
        settings
    }

    pub fn save(&self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    /// The key to send: the `ANTHROPIC_API_KEY` environment variable, else the saved key.
    pub fn key(&self) -> Option<String> {
        std::env::var("ANTHROPIC_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
            .or_else(|| Some(self.api_key.trim().to_string()).filter(|k| !k.is_empty()))
    }
}

/// Sends one request body and returns the response body.
pub trait Transport: Send + Sync {
    fn send(&self, body: &Value) -> Result<Value, String>;
}

/// The real transport, over HTTPS.
pub struct Http {
    pub api_key: String,
}

#[cfg(target_family = "wasm")]
impl Transport for Http {
    fn send(&self, _body: &Value) -> Result<Value, String> {
        let _ = &self.api_key;
        Err(crate::platform::WEB_UNAVAILABLE_AI.into())
    }
}

#[cfg(not(target_family = "wasm"))]
impl Transport for Http {
    fn send(&self, body: &Value) -> Result<Value, String> {
        let agent = http_agent(Duration::from_secs(600));
        let model = body["model"].as_str().unwrap_or_default();
        let mut request = agent
            .post(messages_url())
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", API_VERSION)
            .header("content-type", "application/json");
        if has_fallbacks(model) {
            request = request.header("anthropic-beta", FALLBACK_BETA);
        }
        let mut response = request
            .send(body.to_string())
            .map_err(|e| format!("Could not reach the Anthropic API: {e}"))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(50 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| format!("The API answered {status}: {}", first_line(&text)))?;
        if status >= 400 || value["type"] == "error" {
            return Err(api_error(status, &value));
        }
        Ok(value)
    }
}

#[cfg(not(target_family = "wasm"))]
/// An HTTP agent that trusts the system's certificates, so it works behind company
/// proxies too, and returns error statuses as responses.
pub fn http_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

/// A readable message for an API error body.
pub fn api_error(status: u16, body: &Value) -> String {
    let message = body["error"]["message"].as_str().unwrap_or("unknown error");
    match status {
        401 => "The API key was not accepted. Check it, or paste a new one.".into(),
        429 => format!("Rate limited: {message}"),
        529 => "The API is overloaded. Try again in a moment.".into(),
        _ => format!("API error {status}: {message}"),
    }
}

/// The instructions Claude works under.
pub fn system_prompt(project: Option<&str>, open_file: Option<&str>) -> String {
    let mut text = String::from(
        "You are the AI assistant inside a QML UI design tool, like Qt Design Studio. \
The user designs 2D Qt Quick interfaces; you help by reading and changing the project's \
files with the tools you have.\n\n\
Guidelines:\n\
- Look at the files before you change them. Keep the project's style, ids and imports.\n\
- Write complete, valid QML. A .qml file that does not parse is rejected, and you are \
told why; fix it and write it again.\n\
- Use Qt Quick and Qt Quick Controls types for 2D interfaces. Do not add 3D content.\n\
- Change only what the request needs. Do not delete files unless asked.\n\
- The user reviews your changes in the editor and can revert all of them, so make them \
directly instead of asking for permission.\n\
- When you are done, say in a sentence or two what you changed.\n\n",
    );
    match project {
        Some(root) => text.push_str(&format!(
            "Paths are relative to the project folder, {root}.\n"
        )),
        None => text.push_str(
            "The open file has not been saved yet, so there is no project folder; only \
the open file can be read and written.\n",
        ),
    }
    if let Some(open) = open_file {
        text.push_str(&format!(
            "The file open in the editor is {open}. Changes to it are applied in the \
editor as one undo step; the user saves them.\n"
        ));
    }
    text
}

/// The tools, in the Messages API's format.
pub fn tools() -> Value {
    let path = json!({"type": "string", "description": "Path relative to the project folder, such as screens/Main.qml"});
    json!([
        {
            "name": "list_files",
            "description": "Lists the project's files, as paths relative to the project folder. Hidden folders and build output are left out.",
            "input_schema": {"type": "object", "properties": {}, "additionalProperties": false}
        },
        {
            "name": "read_file",
            "description": "Returns the text of one project file. For the file open in the editor this is the editor's current, possibly unsaved, text.",
            "input_schema": {"type": "object", "properties": {"path": path}, "required": ["path"], "additionalProperties": false}
        },
        {
            "name": "write_file",
            "description": "Creates a file or replaces its whole text. Folders are created as needed. QML that does not parse is rejected with the error.",
            "input_schema": {
                "type": "object",
                "properties": {"path": path, "content": {"type": "string", "description": "The file's complete new text"}},
                "required": ["path", "content"],
                "additionalProperties": false
            }
        },
        {
            "name": "delete_file",
            "description": "Deletes one project file. Only when the user asked for it.",
            "input_schema": {"type": "object", "properties": {"path": path}, "required": ["path"], "additionalProperties": false}
        }
    ])
}

/// The request body for the conversation so far.
pub fn request_body(model: &str, system: &str, messages: &[Value]) -> Value {
    let mut body = json!({
        "model": model,
        "max_tokens": MAX_TOKENS,
        "thinking": {"type": "adaptive"},
        "output_config": {"effort": "medium"},
        "cache_control": {"type": "ephemeral"},
        "system": system,
        "tools": tools(),
        "messages": messages,
    });
    if has_fallbacks(model) {
        body["fallbacks"] = json!("default");
    }
    body
}

/// A file a run changed, with its text before the run's first change to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: PathBuf,
    /// `None` when the run created the file.
    pub before: Option<String>,
}

/// What the tools work on: the project folder and the file open in the editor.
pub struct ToolContext<'a> {
    /// The project folder, when the open file is saved.
    pub root: Option<PathBuf>,
    /// The open file's path and its current text in the editor.
    pub open: Option<(PathBuf, String)>,
    /// Other files open in the editor, which are not written behind its back.
    pub other_open: Vec<PathBuf>,
    /// Checks QML before it is written: `Err` with the reason when it does not load.
    pub validate: &'a dyn Fn(&str) -> Result<(), String>,
    /// The open file's new text, when a tool changed it. The view applies it.
    pub open_edit: Option<String>,
    /// Every file changed so far, first change only.
    pub changes: Vec<Change>,
}

impl ToolContext<'_> {
    /// The absolute path for a path Claude gave, inside the project folder.
    fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        let relative = Path::new(path.trim());
        if relative.as_os_str().is_empty() {
            return Err("The path is empty.".into());
        }
        if relative.is_absolute()
            || relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(format!(
                "{path} is outside the project. Give a path relative to the project folder."
            ));
        }
        match (&self.root, &self.open) {
            (Some(root), _) => Ok(root.join(relative)),
            (None, Some((open, _))) if open.file_name() == Some(relative.as_os_str()) => {
                Ok(open.clone())
            }
            _ => Err("Only the open file is available until it is saved.".into()),
        }
    }

    fn is_open(&self, path: &Path) -> bool {
        self.open.as_ref().is_some_and(|(open, _)| open == path)
    }

    fn record(&mut self, path: &Path, before: Option<String>) {
        if !self.changes.iter().any(|c| c.path == path) {
            self.changes.push(Change {
                path: path.to_path_buf(),
                before,
            });
        }
    }

    /// Runs one tool. `Ok` and `Err` both go back to Claude, `Err` marked as an error.
    pub fn run(&mut self, name: &str, input: &Value) -> Result<String, String> {
        let path = || input["path"].as_str().unwrap_or_default();
        match name {
            "list_files" => self.list(),
            "read_file" => self.read(path()),
            "write_file" => match input["content"].as_str() {
                Some(content) => self.write(path(), content),
                None => Err("write_file needs content.".into()),
            },
            "delete_file" => self.delete(path()),
            _ => Err(format!("There is no tool named {name}.")),
        }
    }

    fn list(&self) -> Result<String, String> {
        let Some(root) = &self.root else {
            return Ok(self
                .open
                .as_ref()
                .and_then(|(p, _)| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default());
        };
        let mut files = Vec::new();
        list_dir(root, root, &mut files);
        files.sort();
        let more = files.len().saturating_sub(MAX_LIST);
        files.truncate(MAX_LIST);
        let mut text = files.join("\n");
        if more > 0 {
            text.push_str(&format!("\n… and {more} more"));
        }
        Ok(text)
    }

    fn read(&self, path: &str) -> Result<String, String> {
        let full = self.resolve(path)?;
        if self.is_open(&full) {
            let text = self.open_edit.clone();
            return Ok(text.unwrap_or_else(|| self.open.as_ref().unwrap().1.clone()));
        }
        let bytes = std::fs::read(&full).map_err(|e| format!("Could not read {path}: {e}"))?;
        let text = String::from_utf8(bytes).map_err(|_| format!("{path} is not a text file."))?;
        if text.len() > MAX_READ {
            let mut end = MAX_READ;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            return Ok(format!("{}\n… (cut off at {MAX_READ} bytes)", &text[..end]));
        }
        Ok(text)
    }

    fn write(&mut self, path: &str, content: &str) -> Result<String, String> {
        let full = self.resolve(path)?;
        if self.other_open.contains(&full) {
            return Err(format!(
                "{path} is open in another editor tab with its own unsaved state; ask the user to switch to it first."
            ));
        }
        if full.extension().is_some_and(|e| e == "qml") {
            (self.validate)(content).map_err(|e| format!("Not written: {e}"))?;
        }
        if self.is_open(&full) {
            let before = self.open.as_ref().map(|(_, text)| text.clone());
            self.record(&full, before);
            self.open_edit = Some(content.to_string());
            return Ok(format!("Updated {path} in the editor."));
        }
        let before = std::fs::read_to_string(&full).ok();
        let existed = full.exists();
        if let Some(dir) = full.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {path}: {e}"))?;
        }
        std::fs::write(&full, content).map_err(|e| format!("Could not write {path}: {e}"))?;
        self.record(&full, before);
        Ok(if existed {
            format!("Replaced {path}.")
        } else {
            format!("Created {path}.")
        })
    }

    fn delete(&mut self, path: &str) -> Result<String, String> {
        let full = self.resolve(path)?;
        if self.is_open(&full) || self.other_open.contains(&full) {
            return Err(format!(
                "{path} is open in the editor and cannot be deleted."
            ));
        }
        let before =
            std::fs::read_to_string(&full).map_err(|e| format!("Could not read {path}: {e}"))?;
        std::fs::remove_file(&full).map_err(|e| format!("Could not delete {path}: {e}"))?;
        self.record(&full, Some(before));
        Ok(format!("Deleted {path}."))
    }
}

fn list_dir(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.')
            || name == "build"
            || name == "target"
            || name.starts_with("build-")
        {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if out.len() < MAX_LIST * 4 {
                list_dir(root, &path, out);
            }
        } else if let Ok(relative) = path.strip_prefix(root) {
            out.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// Puts the disk files back as they were before `changes`. The open file is left out:
/// its old text is returned for the view to apply in the editor.
pub fn revert_files(changes: &[Change], open: Option<&Path>) -> (Option<String>, Vec<String>) {
    let mut open_text = None;
    let mut errors = Vec::new();
    for change in changes.iter().rev() {
        if Some(change.path.as_path()) == open {
            open_text = change.before.clone();
            continue;
        }
        let result = match &change.before {
            Some(text) => std::fs::write(&change.path, text),
            None => match std::fs::remove_file(&change.path) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            },
        };
        if let Err(err) = result {
            errors.push(format!("{}: {err}", change.path.display()));
        }
    }
    (open_text, errors)
}

/// One line of the transcript the view shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    User(String),
    Claude(String),
    /// A tool Claude used, as a short line, and whether it failed.
    Tool(String, bool),
    Note(String),
    Error(String),
}

/// What to do after a response.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// Send again: the tool results, or a paused turn.
    Continue,
    Done,
}

/// The conversation with Claude and its record of changes.
#[derive(Default)]
pub struct Conversation {
    pub messages: Vec<Value>,
    pub entries: Vec<Entry>,
    /// Files changed since the conversation started, first change only.
    pub changes: Vec<Change>,
    /// Where the current prompt's messages start, to drop them after a refusal.
    turn_start: usize,
    /// Whether the current prompt was added to a message of tool results.
    merged: bool,
    rounds: usize,
}

impl Conversation {
    pub fn prompt(&mut self, text: &str) {
        self.rounds = 0;
        self.entries.push(Entry::User(text.to_string()));
        // After a stopped run the last message holds tool results; the prompt joins it,
        // since user and assistant turns alternate.
        if let Some(last) = self.messages.last_mut() {
            if last["role"] == "user" {
                if let Some(blocks) = last["content"].as_array_mut() {
                    blocks.push(json!({"type": "text", "text": text}));
                    self.turn_start = self.messages.len();
                    self.merged = true;
                    return;
                }
            }
        }
        self.turn_start = self.messages.len();
        self.merged = false;
        self.messages.push(json!({"role": "user", "content": text}));
    }

    /// Answers a tool request that will not run with error results, so the conversation
    /// stays valid.
    fn answer_dangling(&mut self, reason: &str) {
        let Some(last) = self.messages.last() else {
            return;
        };
        if last["role"] != "assistant" {
            return;
        }
        let results: Vec<Value> = last["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "tool_use")
            .map(|b| {
                json!({"type": "tool_result", "tool_use_id": b["id"], "content": reason, "is_error": true})
            })
            .collect();
        if !results.is_empty() {
            self.messages
                .push(json!({"role": "user", "content": results}));
        }
    }

    /// Handles one response: records Claude's text, runs the tools it asked for with
    /// `tools`, and adds their results to the conversation.
    pub fn handle(&mut self, response: Value, tools: &mut ToolContext) -> Next {
        let stop = response["stop_reason"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if stop == "refusal" {
            self.messages.truncate(self.turn_start);
            if self.merged {
                if let Some(blocks) = self
                    .messages
                    .last_mut()
                    .and_then(|m| m["content"].as_array_mut())
                {
                    blocks.pop();
                }
            }
            self.entries.push(Entry::Note(
                "Claude declined this request. Rephrase it, or try another model.".into(),
            ));
            return Next::Done;
        }
        let content = response["content"].as_array().cloned().unwrap_or_default();
        self.messages
            .push(json!({"role": "assistant", "content": content.clone()}));
        let mut results = Vec::new();
        for block in &content {
            match block["type"].as_str() {
                Some("text") => {
                    let text = block["text"].as_str().unwrap_or_default().trim();
                    if !text.is_empty() {
                        self.entries.push(Entry::Claude(text.to_string()));
                    }
                }
                Some("tool_use") if stop == "tool_use" => {
                    let name = block["name"].as_str().unwrap_or_default();
                    let input = &block["input"];
                    let result = tools.run(name, input);
                    self.entries.push(Entry::Tool(
                        tool_summary(name, input, &result),
                        result.is_err(),
                    ));
                    let (text, is_error) = match result {
                        Ok(text) => (text, false),
                        Err(text) => (text, true),
                    };
                    results.push(json!({
                        "type": "tool_result",
                        "tool_use_id": block["id"],
                        "content": text,
                        "is_error": is_error,
                    }));
                }
                _ => {}
            }
        }
        self.changes_from(tools);
        match stop.as_str() {
            "tool_use" => {
                self.messages
                    .push(json!({"role": "user", "content": results}));
                self.rounds += 1;
                if self.rounds >= MAX_ROUNDS {
                    // The results stay; a new prompt joins them and Claude continues.
                    self.entries.push(Entry::Note(format!(
                        "Stopped after {MAX_ROUNDS} rounds of tool use. Send a prompt to continue."
                    )));
                    return Next::Done;
                }
                Next::Continue
            }
            "pause_turn" => Next::Continue,
            "max_tokens" => {
                self.answer_dangling("The reply was cut off before this tool ran.");
                self.entries.push(Entry::Note(
                    "The reply was cut off at its length limit.".into(),
                ));
                Next::Done
            }
            _ => Next::Done,
        }
    }

    fn changes_from(&mut self, tools: &mut ToolContext) {
        for change in tools.changes.drain(..) {
            if !self.changes.iter().any(|c| c.path == change.path) {
                self.changes.push(change);
            }
        }
    }

    /// Stops a run partway: a dangling tool request is removed so the next prompt is
    /// valid.
    pub fn stopped(&mut self) {
        self.settle();
        self.entries.push(Entry::Note("Stopped.".into()));
    }

    /// Leaves the conversation valid after a run ended early, for example on an error.
    pub fn settle(&mut self) {
        match self.messages.last() {
            Some(last) if last["role"] == "assistant" => {
                self.answer_dangling("The user stopped the run before this tool ran.")
            }
            // A request was in flight: its prompt or results stay, and the next prompt
            // joins them.
            Some(last) if last["content"].is_string() => {
                let text = last["content"].clone();
                self.messages.last_mut().unwrap()["content"] =
                    json!([{"type": "text", "text": text}]);
            }
            _ => {}
        }
    }
}

fn tool_summary(name: &str, input: &Value, result: &Result<String, String>) -> String {
    let path = input["path"].as_str().unwrap_or_default();
    match result {
        Err(err) => format!("{name} {path}: {err}"),
        Ok(text) => match name {
            "list_files" => format!("Listed {} files", text.lines().count()),
            "read_file" => format!("Read {path}"),
            _ => text.clone(),
        },
    }
}

/// A transport that answers from a list, for tests.
#[cfg(test)]
pub struct Scripted {
    pub responses: std::sync::Mutex<std::collections::VecDeque<Result<Value, String>>>,
    pub requests: std::sync::Mutex<Vec<Value>>,
}

#[cfg(test)]
impl Scripted {
    pub fn new(responses: Vec<Result<Value, String>>) -> Arc<Self> {
        Arc::new(Self {
            responses: std::sync::Mutex::new(responses.into()),
            requests: std::sync::Mutex::new(Vec::new()),
        })
    }
}

#[cfg(test)]
impl Transport for Scripted {
    fn send(&self, body: &Value) -> Result<Value, String> {
        self.requests.lock().unwrap().push(body.clone());
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err("no more scripted responses".into()))
    }
}

/// How the view makes a transport for a key; tests replace it.
pub type TransportFactory = Arc<dyn Fn(String) -> Arc<dyn Transport> + Send + Sync>;

pub fn http_factory() -> TransportFactory {
    Arc::new(|api_key| Arc::new(Http { api_key }) as Arc<dyn Transport>)
}

/// Model ids to labels.
pub fn model_label(id: &str) -> &'static str {
    let labels: HashMap<&str, &str> = MODELS.iter().copied().collect();
    labels.get(id).copied().unwrap_or("Claude")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(_: &str) -> Result<(), String> {
        Ok(())
    }

    fn context<'a>(
        root: &Path,
        validate: &'a dyn Fn(&str) -> Result<(), String>,
    ) -> ToolContext<'a> {
        ToolContext {
            root: Some(root.to_path_buf()),
            open: Some((root.join("Main.qml"), "Rectangle {}\n".into())),
            other_open: Vec::new(),
            validate,
            open_edit: None,
            changes: Vec::new(),
        }
    }

    #[test]
    fn the_body_asks_for_adaptive_thinking_tools_and_fallbacks() {
        let body = request_body(
            "claude-opus-5-5",
            "sys",
            &[json!({"role":"user","content":"hi"})],
        );
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert_eq!(body["output_config"]["effort"], "medium");
        assert_eq!(body["fallbacks"], "default");
        assert_eq!(body["tools"].as_array().unwrap().len(), 4);
        assert!(body.get("temperature").is_none());
        let haiku = request_body("claude-haiku-5-5", "sys", &[]);
        assert!(haiku.get("fallbacks").is_none());
    }

    #[test]
    fn tools_stay_inside_the_project_and_record_changes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Main.qml"), "Rectangle {}\n").unwrap();
        std::fs::write(dir.path().join("Old.qml"), "Item {}\n").unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join(".git/config"), "x").unwrap();
        let mut tools = context(dir.path(), &ok);

        assert_eq!(
            tools.run("list_files", &json!({})).unwrap(),
            "Main.qml\nOld.qml"
        );
        assert!(tools
            .run("read_file", &json!({"path": "../etc/passwd"}))
            .is_err());
        assert!(tools
            .run("read_file", &json!({"path": "/etc/passwd"}))
            .is_err());

        tools
            .run(
                "write_file",
                &json!({"path": "ui/Card.qml", "content": "Item {}\n"}),
            )
            .unwrap();
        assert!(dir.path().join("ui/Card.qml").exists());
        tools
            .run(
                "write_file",
                &json!({"path": "Old.qml", "content": "Rectangle {}\n"}),
            )
            .unwrap();
        tools
            .run(
                "write_file",
                &json!({"path": "Old.qml", "content": "Text {}\n"}),
            )
            .unwrap();
        tools
            .run("delete_file", &json!({"path": "ui/Card.qml"}))
            .unwrap();
        // The open file is changed in the editor, not on disk.
        tools
            .run(
                "write_file",
                &json!({"path": "Main.qml", "content": "Item {}\n"}),
            )
            .unwrap();
        assert_eq!(tools.open_edit.as_deref(), Some("Item {}\n"));
        assert_eq!(
            tools
                .run("read_file", &json!({"path": "Main.qml"}))
                .unwrap(),
            "Item {}\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Main.qml")).unwrap(),
            "Rectangle {}\n"
        );
        assert!(tools
            .run("delete_file", &json!({"path": "Main.qml"}))
            .is_err());

        let changes = std::mem::take(&mut tools.changes);
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[1].before.as_deref(), Some("Item {}\n"));
        let (open_text, errors) = revert_files(&changes, Some(&dir.path().join("Main.qml")));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(open_text.as_deref(), Some("Rectangle {}\n"));
        assert!(!dir.path().join("ui/Card.qml").exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Old.qml")).unwrap(),
            "Item {}\n"
        );
    }

    #[test]
    fn qml_that_does_not_load_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let validate = |text: &str| {
            if text.contains('{') {
                Ok(())
            } else {
                Err("syntax error at line 1".to_string())
            }
        };
        let mut tools = context(dir.path(), &validate);
        let err = tools
            .run("write_file", &json!({"path": "Bad.qml", "content": "Item"}))
            .unwrap_err();
        assert!(err.contains("syntax error"));
        assert!(!dir.path().join("Bad.qml").exists());
        // Other files are written as they are.
        tools
            .run(
                "write_file",
                &json!({"path": "notes.txt", "content": "Item"}),
            )
            .unwrap();
    }

    #[test]
    fn a_turn_runs_tools_and_sends_their_results_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut tools = context(dir.path(), &ok);
        let mut conversation = Conversation::default();
        conversation.prompt("Make it blue");
        let response = json!({
            "stop_reason": "tool_use",
            "content": [
                {"type": "thinking", "thinking": "", "signature": "sig"},
                {"type": "text", "text": "Looking at the file."},
                {"type": "tool_use", "id": "t1", "name": "read_file", "input": {"path": "Main.qml"}},
                {"type": "tool_use", "id": "t2", "name": "read_file", "input": {"path": "Nope.qml"}}
            ]
        });
        assert_eq!(conversation.handle(response, &mut tools), Next::Continue);
        // The thinking block goes back unchanged, and both results in one message.
        assert_eq!(conversation.messages[1]["content"][0]["signature"], "sig");
        let results = conversation.messages[2]["content"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["content"], "Rectangle {}\n");
        assert_eq!(results[1]["is_error"], true);
        assert!(
            matches!(&conversation.entries[1], Entry::Claude(t) if t == "Looking at the file.")
        );

        let done =
            json!({"stop_reason": "end_turn", "content": [{"type": "text", "text": "Done."}]});
        assert_eq!(conversation.handle(done, &mut tools), Next::Done);
        assert_eq!(conversation.messages.len(), 4);
    }

    #[test]
    fn a_refusal_drops_the_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let mut tools = context(dir.path(), &ok);
        let mut conversation = Conversation::default();
        conversation.prompt("first");
        conversation.handle(
            json!({"stop_reason": "end_turn", "content": [{"type": "text", "text": "ok"}]}),
            &mut tools,
        );
        conversation.prompt("second");
        conversation.handle(json!({"stop_reason": "refusal", "content": []}), &mut tools);
        assert_eq!(conversation.messages.len(), 2);
        assert!(matches!(conversation.entries.last(), Some(Entry::Note(_))));
    }

    #[test]
    fn stopping_mid_run_leaves_a_valid_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let mut tools = context(dir.path(), &ok);
        let mut conversation = Conversation::default();
        conversation.prompt("go");
        conversation.handle(
            json!({"stop_reason": "tool_use", "content": [
                {"type": "tool_use", "id": "t1", "name": "list_files", "input": {}}
            ]}),
            &mut tools,
        );
        conversation.stopped();
        // The results stay, and the next prompt joins them.
        assert_eq!(conversation.messages.len(), 3);
        assert_eq!(
            conversation.messages[2]["content"][0]["type"],
            "tool_result"
        );
        conversation.prompt("again");
        assert_eq!(conversation.messages.len(), 3);
        assert_eq!(conversation.messages[2]["content"][1]["text"], "again");
        // A refusal of that prompt removes only the prompt.
        conversation.handle(json!({"stop_reason": "refusal", "content": []}), &mut tools);
        assert_eq!(
            conversation.messages[2]["content"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn a_tool_request_cut_off_gets_error_results() {
        let dir = tempfile::tempdir().unwrap();
        let mut tools = context(dir.path(), &ok);
        let mut conversation = Conversation::default();
        conversation.prompt("go");
        conversation.handle(
            json!({"stop_reason": "max_tokens", "content": [
                {"type": "tool_use", "id": "t1", "name": "write_file", "input": {"path": "A.qml"}}
            ]}),
            &mut tools,
        );
        assert_eq!(conversation.messages.len(), 3);
        assert_eq!(conversation.messages[2]["content"][0]["is_error"], true);
        assert!(!dir.path().join("A.qml").exists());
    }

    #[test]
    fn settings_default_to_opus_and_save_privately() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("assistant.json");
        let settings = AssistantSettings::load(Some(&path));
        assert_eq!(settings.model, "claude-opus-5-5");
        let saved = AssistantSettings {
            model: "claude-haiku-5-5".into(),
            api_key: "sk-test".into(),
        };
        saved.save(Some(&path)).unwrap();
        assert_eq!(AssistantSettings::load(Some(&path)), saved);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn api_errors_read_well() {
        assert!(api_error(401, &json!({})).contains("API key"));
        assert_eq!(
            api_error(400, &json!({"error": {"message": "bad"}})),
            "API error 400: bad"
        );
    }
}

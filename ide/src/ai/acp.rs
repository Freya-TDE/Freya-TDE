//! AI agents over the Agent Client Protocol (ACP, agentclientprotocol.com)
//! as providers of the AI window: Gemini CLI (`gemini --acp`), Claude Code
//! through `claude-agent-acp`, Codex through `codex-acp`, OpenCode and
//! others. Freya TDE is the client: it starts the agent (JSON-RPC 2.0,
//! one message per line over stdio), opens a session in the project folder
//! with Freya TDE's MCP server (`freya-tde --mcp`) and sends the
//! developer's messages; the agent's text and tool calls come back as
//! `session/update` notifications.
//!
//! Changes go through Freya TDE: the client offers no file system or
//! terminal of its own, switches the session into the agent's "ask first"
//! mode when it has one, and answers permission requests itself – reading,
//! searching and Freya TDE's MCP tools are allowed (Freya TDE asks the
//! developer there), the agent's own editing, deleting, moving and shell
//! tools are rejected. Freya TDE stores no login data; agents log in
//! themselves.
//!
//! *KI-Agenten über das Agent Client Protocol (Gemini CLI, Claude Code
//! über Adapter, Codex …) als Anbieter des KI-Fensters. Änderungen laufen
//! über Freyas MCP-Werkzeuge; eigene Schreib- und Shell-Werkzeuge des
//! Agenten werden abgelehnt.*

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use serde_json::{Value, json};

use super::{AiError, codes};

/// The ACP version this client speaks.
pub const PROTOCOL_VERSION: u64 = 1;

/// Tool kinds of the agent that would change the project or run programs
/// past Freya TDE: rejected (Freya TDE's MCP tools do it with preview).
pub const REJECTED_KINDS: &[&str] = &["edit", "delete", "move", "execute"];

/// Set to print every message of the agent to stderr (diagnosis).
pub const DEBUG_ENV: &str = "FREYA_TDE_DEBUG_ACP";

/// Modes meaning "ask before changes", in order of preference.
const ASK_MODES: &[&str] = &["default", "ask", "manual", "read-only"];

/// What the agent reports.
#[derive(Debug, Clone, PartialEq)]
pub enum AcpEvent {
    /// A piece of the answer's text (streamed).
    Chunk(String),
    /// The agent calls one of its tools.
    Tool { title: String, kind: String },
    /// The agent asked for permission and Freya TDE answered.
    Permission {
        title: String,
        kind: String,
        allowed: bool,
    },
}

type Reply = mpsc::Sender<Result<Value, AiError>>;
type Events = Box<dyn FnMut(AcpEvent) + Send>;

/// A running agent.
pub struct AcpConnection {
    writer: Mutex<Box<dyn Write + Send>>,
    pending: Mutex<HashMap<u64, Reply>>,
    next_id: AtomicU64,
    events: Mutex<Option<Events>>,
    /// While a session is loaded, the agent replays its history: not shown.
    replaying: AtomicBool,
    child: Mutex<Option<Child>>,
    /// The agent's answer to `initialize`.
    capabilities: Mutex<Value>,
    /// Last lines of the agent's stderr (for error messages).
    stderr: Arc<Mutex<Vec<String>>>,
    program: String,
}

impl std::fmt::Debug for AcpConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpConnection")
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

/// The command of an ACP profile: program and arguments from one line
/// (`gemini --acp`, `"C:\Tools\agent.exe" --stdio`).
pub fn parse_command(line: &str) -> Option<(PathBuf, Vec<String>)> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                    any = false;
                }
            }
            c => current.push(c),
        }
    }
    if any || !current.is_empty() {
        parts.push(current);
    }
    let mut it = parts.into_iter();
    let program = it.next().filter(|p| !p.is_empty())?;
    Some((PathBuf::from(program), it.collect()))
}

impl AcpConnection {
    /// Starts the agent `program args` in `dir` and initialises it.
    pub fn start(program: &Path, args: &[String], dir: &Path) -> Result<Arc<Self>, AiError> {
        let mut command = super::cli::base_command(program);
        command
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = spawn(&mut command, program)?;
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let connection = Self::connect(
            Box::new(stdout),
            Box::new(stdin),
            Some(child),
            program.display().to_string(),
        );
        let lines = connection.stderr.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut lines = lines
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                lines.push(line);
                if lines.len() > 20 {
                    lines.remove(0);
                }
            }
        });
        connection.initialize()?;
        Ok(connection)
    }

    /// A connection over any reader/writer (tests: a fake agent).
    pub fn connect(
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        child: Option<Child>,
        program: String,
    ) -> Arc<Self> {
        let connection = Arc::new(Self {
            writer: Mutex::new(writer),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(0),
            events: Mutex::new(None),
            replaying: AtomicBool::new(false),
            child: Mutex::new(child),
            capabilities: Mutex::new(Value::Null),
            stderr: Arc::new(Mutex::new(Vec::new())),
            program,
        });
        let weak = Arc::downgrade(&connection);
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let Some(connection) = weak.upgrade() else {
                    return;
                };
                connection.received(&line);
            }
            // Agent beendet: alle Wartenden bekommen einen Fehler.
            if let Some(connection) = weak.upgrade() {
                let detail = connection.ended();
                for (_, reply) in connection.lock_pending().drain() {
                    let _ = reply.send(Err(AiError::new(codes::CLI_FAILED, detail.clone())));
                }
            }
        });
        connection
    }

    fn lock_pending(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Reply>> {
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn ended(&self) -> String {
        let lines = self
            .stderr
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match lines.last() {
            Some(last) => format!("{} ended: {last}", self.program),
            None => format!("{} ended", self.program),
        }
    }

    /// Where the events go (the UI's channel).
    pub fn set_events(&self, events: impl FnMut(AcpEvent) + Send + 'static) {
        *self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(events));
    }

    fn emit(&self, event: AcpEvent) {
        if self.replaying.load(Ordering::SeqCst) {
            return;
        }
        if let Some(f) = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
        {
            f(event);
        }
    }

    fn write(&self, message: &Value) -> Result<(), AiError> {
        let mut w = self
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        writeln!(w, "{message}")
            .and_then(|()| w.flush())
            .map_err(|e| AiError::new(codes::CLI_FAILED, format!("{}: {e}", self.program)))
    }

    /// Sends a request and waits for its answer.
    pub fn request(&self, method: &str, params: Value) -> Result<Value, AiError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.lock_pending().insert(id, tx);
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        rx.recv()
            .unwrap_or_else(|_| Err(AiError::new(codes::CLI_FAILED, self.ended())))
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), AiError> {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    fn received(&self, line: &str) {
        // Diagnose: alles vom Agenten auf stderr (FREYA_TDE_DEBUG_ACP=1).
        if std::env::var_os(DEBUG_ENV).is_some() {
            eprintln!("acp <- {}", line.trim());
        }
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            return;
        };
        let method = message["method"].as_str();
        match (method, message.get("id")) {
            // Antwort auf eine eigene Anfrage.
            (None, Some(id)) => {
                let Some(reply) = id.as_u64().and_then(|id| self.lock_pending().remove(&id)) else {
                    return;
                };
                let result = match message.get("error") {
                    Some(e) => Err(rpc_error(e)),
                    None => Ok(message["result"].clone()),
                };
                let _ = reply.send(result);
            }
            // Anfrage des Agenten.
            (Some(method), Some(id)) => {
                let answer = match method {
                    "session/request_permission" => {
                        let (result, event) = permission_answer(&message["params"]);
                        self.emit(event);
                        json!({"jsonrpc": "2.0", "id": id, "result": result})
                    }
                    _ => json!({"jsonrpc": "2.0", "id": id, "error": {
                        "code": -32601, "message": format!("method not found: {method}")}}),
                };
                let _ = self.write(&answer);
            }
            (Some("session/update"), None) => {
                if let Some(event) = update_event(&message["params"]["update"]) {
                    self.emit(event);
                }
            }
            _ => {}
        }
    }

    fn initialize(&self) -> Result<(), AiError> {
        let answer = self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                // Kein eigenes Dateisystem, kein Terminal: Änderungen über Freyas MCP.
                // Anmelden im Terminal kann Freya (der Agent nennt den Befehl).
                "clientCapabilities": {"auth": {"terminal": true}},
                "clientInfo": {"name": "freya-tde", "title": "Freya TDE",
                    "version": env!("CARGO_PKG_VERSION")},
            }),
        )?;
        if answer["protocolVersion"].as_u64() != Some(PROTOCOL_VERSION) {
            return Err(AiError::new(
                codes::CLI_FAILED,
                format!(
                    "{} speaks ACP version {}, Freya TDE {PROTOCOL_VERSION}",
                    self.program, answer["protocolVersion"]
                ),
            ));
        }
        *self
            .capabilities
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = answer;
        Ok(())
    }

    /// The agent's `initialize` answer (capabilities, auth methods).
    pub fn capabilities(&self) -> Value {
        self.capabilities
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Opens a session in `dir` with `mcp_servers` (ACP shape): continues
    /// `resume` if the agent can load sessions (its replay is not shown),
    /// else starts a new one. Then switches to the agent's "ask first" mode.
    pub fn open_session(
        &self,
        dir: &Path,
        mcp_servers: Value,
        resume: Option<&str>,
    ) -> Result<String, AiError> {
        let cwd = dir.display().to_string();
        let can_load = self.capabilities()["agentCapabilities"]["loadSession"] == true;
        let mut answer = None;
        let mut id = None;
        if let (Some(resume), true) = (resume, can_load) {
            self.replaying.store(true, Ordering::SeqCst);
            let loaded = self.request(
                "session/load",
                json!({"sessionId": resume, "cwd": cwd, "mcpServers": mcp_servers}),
            );
            self.replaying.store(false, Ordering::SeqCst);
            if let Ok(a) = loaded {
                answer = Some(a);
                id = Some(resume.to_owned());
            }
        }
        if id.is_none() {
            let a = self.request(
                "session/new",
                json!({"cwd": cwd, "mcpServers": mcp_servers}),
            )?;
            id = a["sessionId"].as_str().map(str::to_owned);
            answer = Some(a);
        }
        let id = id.ok_or_else(|| AiError::new(codes::BAD_RESPONSE, "session without id"))?;
        if let Some(mode) = answer.as_ref().and_then(ask_mode) {
            // Ein Agent ohne diesen Modus fragt sowieso; Fehler sind hier egal.
            let _ = self.request("session/set_mode", json!({"sessionId": id, "modeId": mode}));
        }
        Ok(id)
    }

    /// Asks the agent to log in with `method` (it opens the browser itself).
    pub fn authenticate(&self, method: &str) -> Result<(), AiError> {
        self.request("authenticate", json!({"methodId": method}))
            .map(|_| ())
    }

    /// Sends the developer's message; returns the stop reason when the
    /// turn is over (`end_turn`, `cancelled` …) and the tokens if given.
    pub fn prompt(&self, session: &str, text: &str) -> Result<(String, u64, u64), AiError> {
        let answer = self.request(
            "session/prompt",
            json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]}),
        )?;
        let usage = &answer["usage"];
        let tokens = |k: &str| usage[k].as_u64().unwrap_or(0);
        Ok((
            answer["stopReason"]
                .as_str()
                .unwrap_or("end_turn")
                .to_owned(),
            tokens("inputTokens") + tokens("cachedReadTokens") + tokens("cachedWriteTokens"),
            tokens("outputTokens"),
        ))
    }

    /// Asks the agent to stop the running turn.
    pub fn cancel(&self, session: &str) {
        let _ = self.notify("session/cancel", json!({"sessionId": session}));
    }

    /// Ends the agent.
    pub fn stop(&self) {
        if let Some(mut child) = self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Is the agent's process still running?
    pub fn alive(&self) -> bool {
        self.child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
            .is_none_or(|c| c.try_wait().ok().flatten().is_none())
    }
}

impl Drop for AcpConnection {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn(command: &mut Command, program: &Path) -> Result<Child, AiError> {
    command.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            AiError::new(
                codes::CLI_MISSING,
                format!(
                    "{}: {e} – install the agent or set its command in the profile",
                    program.display()
                ),
            )
        } else {
            AiError::new(codes::CLI_FAILED, format!("{}: {e}", program.display()))
        }
    })
}

/// How an agent logs in (from its `authMethods`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Login {
    /// Run the agent's command plus these arguments in a terminal.
    Terminal(Vec<String>),
    /// Ask the agent with `authenticate` (it logs in itself).
    Agent(String),
}

/// The login Freya TDE starts by itself: a way without billing (no API
/// key, console, cloud or gateway account), in a terminal if the agent
/// offers one, else done by the agent. `None` if only billed ways exist –
/// those are the developer's choice.
pub fn login_method(capabilities: &Value) -> Option<Login> {
    let methods = capabilities["authMethods"].as_array()?;
    let billed = |m: &Value| {
        let text = format!("{} {} {}", m["id"], m["name"], m["description"]).to_ascii_lowercase();
        [
            "console",
            "api key",
            "api-key",
            "billing",
            "vertex",
            "enterprise",
            "gateway",
            "cloud",
        ]
        .iter()
        .any(|w| text.contains(w))
    };
    let free: Vec<&Value> = methods.iter().filter(|m| !billed(m)).collect();
    free.iter()
        .find(|m| m["type"] == "terminal")
        .map(|m| {
            Login::Terminal(
                m["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(str::to_owned))
                    .collect(),
            )
        })
        .or_else(|| {
            free.iter()
                .find(|m| m.get("type").is_none_or(|t| t == "agent"))
                .and_then(|m| m["id"].as_str())
                .map(|id| Login::Agent(id.to_owned()))
        })
}

/// The command line of a terminal login: the agent's command plus the
/// method's arguments (quoted where needed).
pub fn terminal_login(program: &Path, args: &[String], extra: &[String]) -> String {
    std::iter::once(program.display().to_string())
        .chain(args.iter().cloned())
        .chain(extra.iter().cloned())
        .map(|a| {
            if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// JSON-RPC error → AiError (`-32000` = the agent needs a login).
fn rpc_error(e: &Value) -> AiError {
    let message = e["message"].as_str().unwrap_or("error").to_owned();
    if e["code"].as_i64() == Some(-32000) {
        AiError::new(codes::CLI_NOT_LOGGED_IN, message)
    } else {
        AiError::new(codes::CLI_FAILED, message)
    }
}

/// The agent's "ask before changes" mode in a `session/new` answer, if it
/// offers one and is not in it already.
fn ask_mode(answer: &Value) -> Option<String> {
    let modes = &answer["modes"];
    let available: Vec<&str> = modes["availableModes"]
        .as_array()?
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    let mode = ASK_MODES.iter().find(|m| available.contains(m))?;
    (modes["currentModeId"].as_str() != Some(mode)).then(|| (*mode).to_owned())
}

/// Is the tool call one of Freya TDE's own MCP tools? Agents name them
/// differently: `mcp__freya__designer` (Claude), `freya: designer`, or the
/// server in the input (`"ServerName": "freya"`, Antigravity).
pub fn is_freya_tool(call: &Value) -> bool {
    let names = [&call["name"], &call["title"]];
    if names.iter().filter_map(|v| v.as_str()).any(|n| {
        let n = n.trim().to_ascii_lowercase();
        n.starts_with("mcp__freya__") || n.starts_with("freya:") || n.starts_with("freya/")
    }) {
        return true;
    }
    [&call["rawInput"], &call["args"]].iter().any(|input| {
        input.as_object().is_some_and(|o| {
            o.iter().any(|(k, v)| {
                matches!(
                    k.to_ascii_lowercase().as_str(),
                    "servername" | "server_name" | "server" | "mcpserver"
                ) && v.as_str() == Some("freya")
            })
        })
    })
}

/// Freya TDE's answer to `session/request_permission`: Freya TDE's own MCP
/// tools are always allowed (Freya TDE asks the developer there), other
/// tools unless they would edit, delete, move or run something themselves.
pub fn permission_answer(params: &Value) -> (Value, AcpEvent) {
    let call = &params["toolCall"];
    let kind = call["kind"].as_str().unwrap_or("other").to_owned();
    let title = call["title"].as_str().unwrap_or_default().to_owned();
    let allowed = is_freya_tool(call) || !REJECTED_KINDS.contains(&kind.as_str());
    let wanted: &[&str] = if allowed {
        &["allow_once", "allow_always"]
    } else {
        &["reject_once", "reject_always"]
    };
    let options = params["options"].as_array().cloned().unwrap_or_default();
    let option = wanted.iter().find_map(|k| {
        options
            .iter()
            .find(|o| o["kind"] == *k)
            .and_then(|o| o["optionId"].as_str())
    });
    let outcome = match option {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    };
    (
        outcome,
        AcpEvent::Permission {
            title,
            kind,
            allowed,
        },
    )
}

/// A `session/update` as event (text pieces and tool calls; the rest is
/// not shown).
pub fn update_event(update: &Value) -> Option<AcpEvent> {
    match update["sessionUpdate"].as_str()? {
        "agent_message_chunk" => {
            let content = &update["content"];
            (content["type"] == "text")
                .then(|| {
                    content["text"]
                        .as_str()
                        .map(|t| AcpEvent::Chunk(t.to_owned()))
                })
                .flatten()
        }
        "tool_call" => Some(AcpEvent::Tool {
            title: update["title"].as_str().unwrap_or_default().to_owned(),
            kind: update["kind"].as_str().unwrap_or("other").to_owned(),
        }),
        _ => None,
    }
}

/// Freya TDE's MCP server for a session (ACP stdio shape).
pub fn freya_mcp_server(helper: &Path, env: Option<&str>) -> Value {
    let env: Vec<Value> = env
        .map(|v| json!({"name": crate::mcp::ENV, "value": v}))
        .into_iter()
        .collect();
    json!([{
        "name": "freya",
        "command": helper,
        "args": [crate::mcp::SWITCH],
        "env": env,
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines() {
        assert_eq!(
            parse_command("gemini --acp"),
            Some(("gemini".into(), vec!["--acp".into()]))
        );
        assert_eq!(
            parse_command(r#""C:\My Tools\agent.exe"  --stdio "a b""#),
            Some((
                r"C:\My Tools\agent.exe".into(),
                vec!["--stdio".into(), "a b".into()]
            ))
        );
        assert_eq!(parse_command("   "), None);
    }

    #[test]
    fn permissions() {
        let options = json!([
            {"optionId": "a1", "name": "Allow", "kind": "allow_once"},
            {"optionId": "r1", "name": "Reject", "kind": "reject_once"}
        ]);
        let ask = |kind: &str| {
            permission_answer(&json!({"sessionId": "s",
                "toolCall": {"toolCallId": "t", "title": "x", "kind": kind},
                "options": options}))
        };
        for kind in ["read", "search", "fetch", "think", "other"] {
            assert_eq!(ask(kind).0["outcome"]["optionId"], "a1", "{kind}");
        }
        for kind in REJECTED_KINDS {
            let (answer, event) = ask(kind);
            assert_eq!(answer["outcome"]["optionId"], "r1", "{kind}");
            assert!(matches!(event, AcpEvent::Permission { allowed: false, .. }));
        }
        // Freyas eigene Werkzeuge gehen immer durch, egal welche Art.
        let freya = |call: Value| {
            permission_answer(&json!({"toolCall": call, "options": options})).0["outcome"]
                ["optionId"]
                .clone()
        };
        assert_eq!(
            freya(json!({"kind": "execute", "title": "MCP Tool designer",
                "rawInput": {"ServerName": "freya", "ToolName": "designer"}})),
            "a1"
        );
        assert_eq!(
            freya(json!({"kind": "edit", "name": "mcp__freya__write_file"})),
            "a1"
        );
        assert_eq!(
            freya(json!({"kind": "edit", "title": "freya: designer"})),
            "a1"
        );
        assert_eq!(
            freya(json!({"kind": "execute", "title": "MCP Tool x",
                "rawInput": {"ServerName": "other"}})),
            "r1"
        );
        // Ohne passende Option: abbrechen.
        let none = permission_answer(&json!({"toolCall": {"kind": "edit"},
            "options": [{"optionId": "a", "kind": "allow_once"}]}));
        assert_eq!(none.0["outcome"]["outcome"], "cancelled");
    }

    #[test]
    fn modes_and_updates() {
        let answer = json!({"sessionId": "s", "modes": {"currentModeId": "auto",
            "availableModes": [{"id": "auto"}, {"id": "default"}, {"id": "plan"}]}});
        assert_eq!(ask_mode(&answer).as_deref(), Some("default"));
        let already = json!({"modes": {"currentModeId": "default",
            "availableModes": [{"id": "default"}]}});
        assert_eq!(ask_mode(&already), None);
        assert_eq!(ask_mode(&json!({"sessionId": "s"})), None);
        assert_eq!(
            update_event(&json!({"sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "Hal"}})),
            Some(AcpEvent::Chunk("Hal".into()))
        );
        assert_eq!(
            update_event(&json!({"sessionUpdate": "tool_call", "toolCallId": "t",
                "title": "Read main.rs", "kind": "read"})),
            Some(AcpEvent::Tool {
                title: "Read main.rs".into(),
                kind: "read".into()
            })
        );
        assert_eq!(
            update_event(&json!({"sessionUpdate": "usage_update", "used": 1})),
            None
        );
        let servers = freya_mcp_server(Path::new("/bin/freya-tde"), Some("1:t:P"));
        assert_eq!(servers[0]["args"][0], "--mcp");
        assert_eq!(servers[0]["env"][0]["name"], crate::mcp::ENV);
    }

    #[test]
    fn login_without_billing() {
        // Antigravity: Google-Konto im Terminal statt API-Key.
        let agy = json!({"authMethods": [
            {"id": "oauth-personal", "name": "Continue with Google"},
            {"id": "gemini-api-key", "name": "Gemini API key"},
            {"id": "terminal-login", "name": "Log in from the terminal", "type": "terminal",
             "args": ["--login"]}]});
        assert_eq!(
            login_method(&agy),
            Some(Login::Terminal(vec!["--login".into()]))
        );
        // Claude-Adapter: Abo, nicht die Console (API-Abrechnung).
        let claude = json!({"authMethods": [
            {"id": "console-login", "name": "Anthropic Console", "description": "API usage billing",
             "type": "terminal", "args": ["--cli", "auth", "login", "--console"]},
            {"id": "claude-ai-login", "name": "Claude Subscription", "type": "terminal",
             "args": ["--cli", "auth", "login", "--claudeai"]}]});
        assert_eq!(
            login_method(&claude),
            Some(Login::Terminal(vec![
                "--cli".into(),
                "auth".into(),
                "login".into(),
                "--claudeai".into()
            ]))
        );
        // Gemini CLI: nur Wege des Agenten.
        let gemini = json!({"authMethods": [
            {"id": "oauth-personal", "name": "Log in with Google"},
            {"id": "gemini-api-key", "name": "Gemini API key"},
            {"id": "vertex-ai", "name": "Vertex AI"}]});
        assert_eq!(
            login_method(&gemini),
            Some(Login::Agent("oauth-personal".into()))
        );
        // Nur bezahlte Wege: Freya wählt nichts.
        let billed = json!({"authMethods": [{"id": "api-key", "name": "API key"}]});
        assert_eq!(login_method(&billed), None);
        assert_eq!(login_method(&json!({})), None);
        assert_eq!(
            terminal_login(Path::new("agy"), &["acp".into()], &["--login".into()]),
            "agy acp --login"
        );
        assert_eq!(
            terminal_login(Path::new("/opt/my agent"), &[], &["x".into()]),
            "\"/opt/my agent\" x"
        );
    }

    /// A fake agent on the other end of two pipes.
    fn fake_agent(load: bool) -> (Arc<AcpConnection>, std::thread::JoinHandle<Vec<Value>>) {
        let (client_read, mut agent_write) = std::io::pipe().unwrap();
        let (agent_read, client_write) = std::io::pipe().unwrap();
        let agent = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let mut send = |m: Value| writeln!(agent_write, "{m}").unwrap();
            let mut lines = BufReader::new(agent_read).lines();
            while let Some(Ok(line)) = lines.next() {
                let m: Value = serde_json::from_str(&line).unwrap();
                seen.push(m.clone());
                let id = m["id"].clone();
                match m["method"].as_str().unwrap_or_default() {
                    "initialize" => send(json!({"jsonrpc": "2.0", "id": id, "result": {
                        "protocolVersion": 1, "agentCapabilities": {"loadSession": load}}})),
                    "session/new" => send(json!({"jsonrpc": "2.0", "id": id, "result": {
                        "sessionId": "neu", "modes": {"currentModeId": "auto",
                        "availableModes": [{"id": "auto"}, {"id": "default"}]}}})),
                    "session/load" => {
                        // Verlauf wiederholen: darf nicht angezeigt werden.
                        send(
                            json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                            "sessionId": "alt", "update": {"sessionUpdate": "agent_message_chunk",
                            "content": {"type": "text", "text": "ALT"}}}}),
                        );
                        send(json!({"jsonrpc": "2.0", "id": id, "result": {}}));
                    }
                    "session/set_mode" => send(json!({"jsonrpc": "2.0", "id": id, "result": {}})),
                    "session/prompt" => {
                        let sid = m["params"]["sessionId"].clone();
                        let update = |u: Value| {
                            json!({"jsonrpc": "2.0", "method": "session/update",
                            "params": {"sessionId": sid, "update": u}})
                        };
                        send(update(json!({"sessionUpdate": "agent_message_chunk",
                            "content": {"type": "text", "text": "Hallo "}})));
                        send(update(
                            json!({"sessionUpdate": "tool_call", "toolCallId": "t1",
                            "title": "Edit main.rs", "kind": "edit"}),
                        ));
                        send(
                            json!({"jsonrpc": "2.0", "id": 900, "method": "session/request_permission",
                            "params": {"sessionId": sid, "toolCall": {"toolCallId": "t1",
                            "title": "Edit main.rs", "kind": "edit"}, "options": [
                            {"optionId": "ok", "kind": "allow_once"},
                            {"optionId": "no", "kind": "reject_once"}]}}),
                        );
                        // Erst auf die Antwort zur Freigabe warten.
                        let answer: Value =
                            serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
                        seen.push(answer);
                        send(update(json!({"sessionUpdate": "agent_message_chunk",
                            "content": {"type": "text", "text": "Welt"}})));
                        send(json!({"jsonrpc": "2.0", "id": id, "result": {
                            "stopReason": "end_turn", "usage": {"inputTokens": 3, "outputTokens": 4}}}));
                    }
                    _ => {}
                }
            }
            seen
        });
        let connection = AcpConnection::connect(
            Box::new(client_read),
            Box::new(client_write),
            None,
            "fake".into(),
        );
        connection.initialize().unwrap();
        (connection, agent)
    }

    #[test]
    fn talks_to_an_agent() {
        let (connection, agent) = fake_agent(false);
        let (tx, events) = mpsc::channel();
        connection.set_events(move |e| {
            let _ = tx.send(e);
        });
        let session = connection
            .open_session(
                Path::new("/p"),
                freya_mcp_server(Path::new("/f"), None),
                Some("alt"),
            )
            .unwrap();
        assert_eq!(session, "neu", "ohne loadSession: neue Sitzung");
        let (stop, input, output) = connection.prompt(&session, "Hi").unwrap();
        assert_eq!((stop.as_str(), input, output), ("end_turn", 3, 4));
        let events: Vec<AcpEvent> = events.try_iter().collect();
        assert_eq!(events[0], AcpEvent::Chunk("Hallo ".into()));
        assert!(matches!(&events[1], AcpEvent::Tool { kind, .. } if kind == "edit"));
        assert!(matches!(
            &events[2],
            AcpEvent::Permission { allowed: false, .. }
        ));
        assert_eq!(events[3], AcpEvent::Chunk("Welt".into()));
        drop(connection);
        let seen = agent.join().unwrap();
        let method = |m: &str| seen.iter().find(|v| v["method"] == m).cloned().unwrap();
        assert_eq!(
            method("initialize")["params"]["clientCapabilities"],
            json!({"auth": {"terminal": true}})
        );
        assert_eq!(
            method("session/new")["params"]["mcpServers"][0]["name"],
            "freya"
        );
        assert_eq!(method("session/set_mode")["params"]["modeId"], "default");
        let permission = seen.iter().find(|v| v["id"] == 900).unwrap();
        assert_eq!(permission["result"]["outcome"]["optionId"], "no");
    }

    #[test]
    fn loads_a_session_without_showing_the_replay() {
        let (connection, agent) = fake_agent(true);
        let (tx, events) = mpsc::channel();
        connection.set_events(move |e| {
            let _ = tx.send(e);
        });
        let session = connection
            .open_session(Path::new("/p"), json!([]), Some("alt"))
            .unwrap();
        assert_eq!(session, "alt");
        assert!(
            events.try_iter().next().is_none(),
            "Wiederholung nicht gezeigt"
        );
        drop(connection);
        let seen = agent.join().unwrap();
        assert!(seen.iter().any(|v| v["method"] == "session/load"));
        assert!(!seen.iter().any(|v| v["method"] == "session/new"));
    }
}

//! Freya TDE as an MCP server (Model Context Protocol): AI command line
//! tools such as Claude Code use the same tools as the AI window – with the
//! same permissions, previews and undo.
//!
//! An MCP client starts `freya-tde --mcp` as its server (stdio). That
//! helper finds the running Freya TDE of the project and only relays the
//! JSON-RPC lines; the tools run in Freya TDE on its session:
//!
//! ```text
//! claude ──stdio──> freya-tde --mcp ──127.0.0.1 + token──> Freya TDE (McpServer)
//! ```
//!
//! The helper finds Freya TDE through [`ENV`] (set for programs Freya TDE
//! starts itself) or the file `.freya-tde/mcp.json` in the project (or a
//! folder above the working directory), which the running Freya TDE writes
//! (owner only; the folder is never committed). Register it for a command
//! line tool started elsewhere, e.g. `claude mcp add freya -- freya-tde --mcp`.
//!
//! The protocol (MCP over JSON-RPC 2.0, one message per line) is small
//! enough to speak by hand: `initialize`, `ping`, `tools/list`,
//! `tools/call`; notifications are ignored. No async runtime.
//!
//! *Freya TDE als MCP-Server: KI-Kommandozeilenwerkzeuge (z. B. Claude
//! Code) nutzen dieselben Werkzeuge wie das KI-Fenster, mit denselben
//! Rechten, Vorschauen und Rückgängig. Der Helfer `freya-tde --mcp` reicht
//! nur weiter.*

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai::ToolSpec;

/// Environment variable with `port:token` (and optionally `:profile`) for
/// the helper, set by Freya TDE for the programs it starts.
pub const ENV: &str = "FREYA_TDE_MCP";
/// The command line switch of the helper.
pub const SWITCH: &str = "--mcp";
/// File of the running server in the project's `.freya-tde/`.
pub const ENDPOINT_FILE: &str = "mcp.json";
/// MCP versions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Where a running server listens (contents of `.freya-tde/mcp.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
    /// Process of the Freya TDE that listens (for diagnostics).
    #[serde(default)]
    pub pid: u32,
}

/// Who calls (from the helper's greeting and `initialize`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    /// The client's name (`claude-code` …), from `initialize`.
    pub client: String,
    /// The AI profile of Freya TDE that started the client, if it did.
    pub profile: Option<String>,
}

/// A request for the IDE (on its GUI thread); the answer goes into `reply`.
pub enum McpRequest {
    /// The tools offered now.
    List {
        caller: Caller,
        reply: mpsc::Sender<Vec<ToolSpec>>,
    },
    /// Run a tool; the answer may come much later (approval).
    Call {
        caller: Caller,
        name: String,
        input: Value,
        reply: mpsc::Sender<Result<String, String>>,
    },
}

/// Hands a request to the IDE (e.g. through a `GuiSender`).
pub type Dispatch = Arc<dyn Fn(McpRequest) + Send + Sync>;

/// The running server in Freya TDE; cheap to clone.
#[derive(Clone)]
pub struct McpServer {
    endpoint: Endpoint,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("port", &self.endpoint.port)
            .finish_non_exhaustive()
    }
}

impl McpServer {
    /// Listens on a free port of 127.0.0.1 with a random token; every
    /// request goes to `dispatch`.
    pub fn start(dispatch: Dispatch) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let endpoint = Endpoint {
            port: listener.local_addr()?.port(),
            token: crate::git::askpass::random_token(),
            pid: std::process::id(),
        };
        let token = endpoint.token.clone();
        std::thread::Builder::new()
            .name("mcp".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let dispatch = dispatch.clone();
                    let token = token.clone();
                    std::thread::spawn(move || serve(stream, &token, &dispatch));
                }
            })?;
        Ok(Self { endpoint })
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// The value of [`ENV`] for a program started by Freya TDE (with the
    /// AI profile its calls belong to).
    pub fn env_value(&self, profile: Option<&str>) -> String {
        let mut value = format!("{}:{}", self.endpoint.port, self.endpoint.token);
        if let Some(p) = profile {
            value.push(':');
            value.push_str(p);
        }
        value
    }

    /// Writes `.freya-tde/mcp.json` in the project (owner only).
    pub fn publish(&self, project_dir: &Path) -> Result<PathBuf, crate::ai::AiError> {
        let dir = crate::ai::history::ensure_local_dir(project_dir)?;
        let file = dir.join(ENDPOINT_FILE);
        let text = serde_json::to_string_pretty(&self.endpoint).unwrap_or_default();
        let fail = |e: &dyn std::fmt::Display| {
            crate::ai::AiError::new(
                crate::ai::codes::HISTORY_WRITE_FAILED,
                format!("{}: {e}", file.display()),
            )
        };
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| fail(&e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| fail(&e))?;
        }
        std::fs::rename(&tmp, &file).map_err(|e| fail(&e))?;
        Ok(file)
    }

    /// Removes `.freya-tde/mcp.json` again, if it is this server's.
    pub fn unpublish(&self, project_dir: &Path) {
        let file = project_dir
            .join(crate::ai::history::DIR)
            .join(ENDPOINT_FILE);
        if read_endpoint(&file).is_some_and(|e| e == self.endpoint) {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// The greeting of the helper (first line on the connection).
#[derive(Debug, Serialize, Deserialize)]
struct Hello {
    token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
}

fn serve(stream: TcpStream, token: &str, dispatch: &Dispatch) {
    let Ok(writer) = stream.try_clone() else {
        return;
    };
    let writer = Arc::new(Mutex::new(writer));
    let mut lines = BufReader::new(stream).lines();
    let Some(Ok(first)) = lines.next() else {
        return;
    };
    let Ok(hello) = serde_json::from_str::<Hello>(&first) else {
        return;
    };
    if hello.token != token {
        return;
    }
    let caller = Arc::new(Mutex::new(Caller {
        client: String::new(),
        profile: hello.profile.filter(|p| !p.is_empty()),
    }));
    for line in lines {
        let Ok(line) = line else {
            return;
        };
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(m) => m,
            Err(e) => {
                send(
                    &writer,
                    &error(Value::Null, -32700, &format!("parse error: {e}")),
                );
                continue;
            }
        };
        // Werkzeugaufrufe können lange warten (Freigabe): eigener Thread,
        // damit `ping` und weitere Anfragen weiter beantwortet werden.
        let writer = writer.clone();
        let caller = caller.clone();
        let dispatch = dispatch.clone();
        let call = message["method"] == "tools/call";
        let work = move || {
            if let Some(reply) = respond(&message, &caller, &*dispatch) {
                send(&writer, &reply);
            }
        };
        if call {
            std::thread::spawn(work);
        } else {
            work();
        }
    }
}

fn send(writer: &Mutex<TcpStream>, message: &Value) {
    if let Ok(mut w) = writer.lock() {
        let _ = writeln!(w, "{message}");
        let _ = w.flush();
    }
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// Answers one JSON-RPC message (`None` for notifications).
pub fn respond(
    message: &Value,
    caller: &Mutex<Caller>,
    dispatch: &(dyn Fn(McpRequest) + Send + Sync),
) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message["method"].as_str().unwrap_or_default();
    let params = &message["params"];
    let who = || caller.lock().map(|c| c.clone()).unwrap_or_default();
    Some(match method {
        "initialize" => {
            if let (Ok(mut c), Some(name)) = (caller.lock(), params["clientInfo"]["name"].as_str())
            {
                c.client = name.to_owned();
            }
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = PROTOCOL_VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&PROTOCOL_VERSIONS[0]);
            result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "freya-tde", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => {
            let (tx, rx) = mpsc::channel();
            dispatch(McpRequest::List {
                caller: who(),
                reply: tx,
            });
            let Ok(specs) = rx.recv() else {
                return Some(error(id, -32603, "Freya TDE did not answer"));
            };
            let tools: Vec<Value> = specs
                .into_iter()
                .map(|s| {
                    json!({
                        "name": s.name,
                        "description": s.description,
                        "inputSchema": s.input_schema,
                    })
                })
                .collect();
            result(id, json!({ "tools": tools }))
        }
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(error(id, -32602, "tools/call without name"));
            };
            let input = match &params["arguments"] {
                Value::Null => json!({}),
                other => other.clone(),
            };
            let (tx, rx) = mpsc::channel();
            dispatch(McpRequest::Call {
                caller: who(),
                name: name.to_owned(),
                input,
                reply: tx,
            });
            let (text, is_error) = match rx.recv() {
                Ok(Ok(text)) => (text, false),
                Ok(Err(e)) => (e, true),
                Err(_) => (
                    "Freya TDE was closed before the tool finished.".to_owned(),
                    true,
                ),
            };
            result(
                id,
                json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
            )
        }
        _ => error(id, -32601, &format!("method not found: {method}")),
    })
}

/// What the client's model learns about this server.
const INSTRUCTIONS: &str = "Tools of Freya TDE, a visual Rust IDE in the style of Delphi/Lazarus. \
Use them for the open project: read the project, forms, code and problems; change forms with the \
designer tool (same commands and undo as the developer's designer); write files; generate code; \
run cargo. Generated `.gen.rs` files belong to Freya TDE – change the forms instead. Depending on \
the project's settings, changes wait for the developer's approval in Freya TDE; a rejected change \
returns an error with the reason.";

/// Reads `.freya-tde/mcp.json`.
pub fn read_endpoint(file: &Path) -> Option<Endpoint> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

/// The endpoint file in `dir` or the nearest folder above it.
pub fn find_endpoint(dir: &Path) -> Option<(PathBuf, Endpoint)> {
    dir.ancestors().find_map(|d| {
        let file = d.join(crate::ai::history::DIR).join(ENDPOINT_FILE);
        read_endpoint(&file).map(|e| (file, e))
    })
}

/// If started as MCP helper (`freya-tde --mcp [--project DIR]`), relays
/// stdin/stdout to the running Freya TDE and returns the exit code; else
/// `None`.
pub fn helper_main() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.iter().any(|a| a == SWITCH) {
        return None;
    }
    let project = args
        .iter()
        .position(|a| a == "--project")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    Some(match helper(project.as_deref()) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("freya-tde --mcp: {e}");
            1
        }
    })
}

/// Where the helper connects: [`ENV`], else the endpoint file of the
/// project (`dir`, else the working directory or a folder above).
pub fn locate(env: Option<&str>, dir: &Path) -> Result<(Endpoint, Option<String>), String> {
    if let Some(value) = env.filter(|v| !v.is_empty()) {
        let mut parts = value.splitn(3, ':');
        let port = parts.next().and_then(|p| p.parse().ok());
        let token = parts.next().map(str::to_owned);
        let profile = parts.next().map(str::to_owned);
        return match (port, token) {
            (Some(port), Some(token)) => Ok((
                Endpoint {
                    port,
                    token,
                    pid: 0,
                },
                profile,
            )),
            _ => Err(format!("{ENV} is malformed (port:token[:profile])")),
        };
    }
    find_endpoint(dir).map(|(_, e)| (e, None)).ok_or_else(|| {
        format!(
            "Freya TDE does not run for {} (no {}/{ENDPOINT_FILE}); open the project in Freya TDE first",
            dir.display(),
            crate::ai::history::DIR
        )
    })
}

fn helper(project: Option<&Path>) -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let (endpoint, profile) = locate(std::env::var(ENV).ok().as_deref(), project.unwrap_or(&cwd))?;
    let stream = TcpStream::connect(("127.0.0.1", endpoint.port)).map_err(|e| {
        format!(
            "Freya TDE does not answer on port {} ({e}); is it still running?",
            endpoint.port
        )
    })?;
    let mut to_freya = stream.try_clone().map_err(|e| e.to_string())?;
    let hello = Hello {
        token: endpoint.token,
        profile,
    };
    writeln!(
        to_freya,
        "{}",
        serde_json::to_string(&hello).unwrap_or_default()
    )
    .map_err(|e| e.to_string())?;
    // Freya → stdout in einem eigenen Thread, stdin → Freya hier.
    let from_freya = std::thread::spawn(move || {
        let stdout = std::io::stdout();
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            let mut out = stdout.lock();
            if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    });
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if writeln!(to_freya, "{line}").is_err() {
            break;
        }
    }
    let _ = to_freya.shutdown(std::net::Shutdown::Write);
    let _ = from_freya.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host like the IDE: one read tool, one tool that fails.
    fn host() -> Dispatch {
        Arc::new(|request| match request {
            McpRequest::List { reply, .. } => {
                let _ = reply.send(vec![ToolSpec {
                    name: "project_info".into(),
                    description: "Info".into(),
                    input_schema: json!({"type": "object", "properties": {}}),
                }]);
            }
            McpRequest::Call {
                caller,
                name,
                input,
                reply,
            } => {
                let _ = reply.send(if name == "project_info" {
                    Ok(format!("{} {:?} {input}", caller.client, caller.profile))
                } else {
                    Err(format!("unknown tool `{name}`"))
                });
            }
        })
    }

    #[test]
    fn speaks_mcp() {
        let dispatch = host();
        let caller = Mutex::new(Caller {
            client: String::new(),
            profile: Some("Claude Code".into()),
        });
        let ask = |m: Value| respond(&m, &caller, &*dispatch);
        let init = ask(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "claude-code", "version": "2.1"}
            }}),
        )
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["serverInfo"]["name"], "freya-tde");
        assert!(init["result"]["capabilities"]["tools"].is_object());
        let unknown_version = ask(json!({"jsonrpc": "2.0", "id": 2, "method": "initialize",
            "params": {"protocolVersion": "1999-01-01"}}))
        .unwrap();
        assert_eq!(
            unknown_version["result"]["protocolVersion"],
            PROTOCOL_VERSIONS[0]
        );
        assert_eq!(
            ask(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})),
            None
        );
        assert_eq!(
            ask(json!({"jsonrpc": "2.0", "id": 3, "method": "ping"})).unwrap()["result"],
            json!({})
        );
        let list = ask(json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"})).unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], "project_info");
        assert!(list["result"]["tools"][0]["inputSchema"].is_object());
        let call = ask(json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "project_info", "arguments": {"x": 1}}}))
        .unwrap();
        assert_eq!(call["id"], 5);
        assert_eq!(call["result"]["isError"], false);
        let text = call["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("claude-code") && text.contains("Claude Code"),
            "{text}"
        );
        let failed = ask(json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call",
            "params": {"name": "nope"}}))
        .unwrap();
        assert_eq!(failed["result"]["isError"], true);
        let missing = ask(json!({"jsonrpc": "2.0", "id": 7, "method": "resources/list"})).unwrap();
        assert_eq!(missing["error"]["code"], -32601);
    }

    #[test]
    fn server_relays_over_tcp_with_token() {
        let server = McpServer::start(host()).unwrap();
        let port = server.endpoint().port;
        // Falsches Token: keine Antwort, Verbindung zu.
        let mut wrong = TcpStream::connect(("127.0.0.1", port)).unwrap();
        writeln!(wrong, "{}", json!({"token": "falsch"})).unwrap();
        // Der Server darf schon geschlossen haben (dann scheitert das Schreiben).
        let _ = writeln!(
            wrong,
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})
        );
        let mut line = String::new();
        // Geschlossen (je nach System leer gelesen oder zurückgesetzt).
        let read = BufReader::new(wrong).read_line(&mut line);
        assert!(read.is_err() || line.is_empty(), "{line}");
        // Richtiges Token.
        let mut ok = TcpStream::connect(("127.0.0.1", port)).unwrap();
        writeln!(
            ok,
            "{}",
            json!({"token": server.endpoint().token, "profile": "P"})
        )
        .unwrap();
        writeln!(
            ok,
            "{}",
            json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": {"name": "project_info"}})
        )
        .unwrap();
        let mut reader = BufReader::new(ok.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["id"], 9);
        assert!(
            answer["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Some(\"P\")")
        );
    }

    #[test]
    fn helper_finds_the_server() {
        let dir = std::env::temp_dir().join(format!("freya-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        assert!(locate(None, &dir.join("src/deep")).is_err());
        let server = McpServer::start(host()).unwrap();
        let file = server.publish(&dir).unwrap();
        assert!(file.ends_with(".freya-tde/mcp.json"));
        let (found, profile) = locate(None, &dir.join("src/deep")).unwrap();
        assert_eq!(&found, server.endpoint());
        assert_eq!(profile, None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let env = server.env_value(Some("Claude Code"));
        let (found, profile) = locate(Some(&env), Path::new("/")).unwrap();
        assert_eq!(found.port, server.endpoint().port);
        assert_eq!(profile.as_deref(), Some("Claude Code"));
        assert!(locate(Some("kaputt"), Path::new("/")).is_err());
        server.unpublish(&dir);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

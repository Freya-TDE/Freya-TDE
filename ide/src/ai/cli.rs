//! An AI command line tool as provider of the AI window: Claude Code
//! (`claude`), started per message in print mode (`-p`) with its JSON event
//! stream, continued with `--resume <session>`.
//!
//! Freya TDE stores no login data: the tool logs in itself (browser, the
//! provider releases it) and Freya TDE only asks whether it is logged in
//! (`claude auth status --json`). The tool gets Freya TDE's tools over MCP
//! ([`crate::mcp`]); its own file editing and shell tools are switched off,
//! so every change goes through Freya TDE's permissions, previews and undo.
//!
//! *Eine KI-Kommandozeile (Claude Code) als Anbieter des KI-Fensters: je
//! Nachricht `claude -p` mit JSON-Ereignissen, fortgesetzt mit `--resume`.
//! Freya TDE speichert keine Zugangsdaten und fragt nur, ob die CLI
//! angemeldet ist.*

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use super::{AiError, codes};
use crate::settings::AiProfile;

/// Environment variable naming the `claude` program (else the profile's
/// program, else `claude` in the `PATH`).
pub const PROGRAM_ENV: &str = "FREYA_TDE_CLAUDE";

/// Tools of Claude Code that are switched off: changes go through Freya
/// TDE's MCP tools (permission, preview, undo).
pub const DISALLOWED_TOOLS: &[&str] = &["Bash", "Edit", "Write", "MultiEdit", "NotebookEdit"];

/// Prefix of Freya TDE's tools as Claude Code names them.
pub const FREYA_TOOLS: &str = "mcp__freya__";

/// Added to Claude Code's system prompt.
const SYSTEM: &str = "You run inside Freya TDE, a visual Rust IDE in the style of Delphi/Lazarus, \
in the developer's open project. Use the `freya` MCP tools to read and change the project (forms \
with the designer tool, files, code generation, cargo); your own editing and shell tools are \
switched off. Generated `.gen.rs` files belong to Freya TDE – change the forms instead. Depending \
on the project's settings, changes wait for the developer's approval; a rejected change returns an \
error with the reason. Answer in the developer's language.";

/// The program of a CLI profile.
pub fn program(profile: &AiProfile) -> PathBuf {
    std::env::var_os(PROGRAM_ENV)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            profile
                .endpoint
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from("claude"))
}

/// Is the tool logged in? Only `loggedIn` and the kind of login are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginStatus {
    pub logged_in: bool,
    /// `claude.ai`, `api_key` … (as the tool names it).
    pub method: Option<String>,
}

/// Asks the tool whether it is logged in (`claude auth status --json`).
pub fn login_status(program: &Path) -> Result<LoginStatus, AiError> {
    let output = no_window(base_command(program).args(["auth", "status", "--json"]))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| missing(program, &e))?;
    parse_login_status(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| {
        AiError::new(
            codes::CLI_FAILED,
            format!(
                "{} auth status: {}",
                program.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        )
    })
}

/// Reads the answer of `claude auth status --json`.
pub fn parse_login_status(json: &str) -> Option<LoginStatus> {
    let v: Value = serde_json::from_str(json.trim()).ok()?;
    Some(LoginStatus {
        logged_in: v["loggedIn"].as_bool()?,
        method: v["authMethod"].as_str().map(str::to_owned),
    })
}

/// The command line that logs in (run in a terminal; it opens the browser).
pub fn login_command(program: &Path) -> String {
    let p = program.display().to_string();
    let p = if p.contains(' ') {
        format!("\"{p}\"")
    } else {
        p
    };
    format!("{p} auth login")
}

/// What one message to the tool needs.
#[derive(Debug, Clone)]
pub struct CliRequest {
    pub program: PathBuf,
    /// Project folder (working directory of the tool).
    pub dir: PathBuf,
    /// Session to continue (`--resume`), `None` = a new one.
    pub session: Option<String>,
    /// Model alias or name (`--model`), empty = the tool's default.
    pub model: String,
    /// The program that serves MCP (`freya-tde`, run with `--mcp`).
    pub mcp_helper: PathBuf,
    /// Value of [`crate::mcp::ENV`] for the helper (port, token, profile).
    pub mcp_env: Option<String>,
}

impl CliRequest {
    /// The command; the developer's message goes to its stdin (a prompt
    /// argument could be taken for a value of a list option).
    pub fn command(&self) -> Command {
        let mut command = base_command(&self.program);
        command
            .current_dir(&self.dir)
            .args(["-p", "--output-format", "stream-json", "--verbose"])
            .arg("--append-system-prompt")
            .arg(SYSTEM)
            .arg("--strict-mcp-config")
            .arg("--mcp-config")
            .arg(self.mcp_config())
            .arg("--allowedTools")
            .arg(format!("{FREYA_TOOLS}*"))
            .arg("--disallowedTools")
            .args(DISALLOWED_TOOLS);
        if let Some(session) = &self.session {
            command.args(["--resume", session]);
        }
        if !self.model.trim().is_empty() {
            command.args(["--model", self.model.trim()]);
        }
        if let Some(env) = &self.mcp_env {
            command.env(crate::mcp::ENV, env);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        no_window(&mut command);
        command
    }

    /// `--mcp-config` as JSON: Freya TDE's helper as server `freya`.
    pub fn mcp_config(&self) -> String {
        serde_json::json!({ "mcpServers": { "freya": {
            "command": self.mcp_helper,
            "args": [crate::mcp::SWITCH],
        }}})
        .to_string()
    }
}

/// What the tool reports while it works.
#[derive(Debug, Clone, PartialEq)]
pub enum CliEvent {
    /// The session (new or continued).
    Session(String),
    /// A text block of the answer.
    Text(String),
    /// The tool calls one of its tools (Freya TDE's: `mcp__freya__…`).
    Tool { name: String, input: Value },
    /// A piece of the answer's text (ACP agents stream).
    Chunk(String),
    /// Freya TDE refused one of the agent's own tools (edit, shell …).
    Refused(String),
    /// Done: final text, tokens, error.
    Result {
        text: String,
        is_error: bool,
        input_tokens: u64,
        output_tokens: u64,
    },
}

/// Reads one line of `--output-format stream-json` (unknown lines give
/// nothing).
pub fn parse_line(line: &str) -> Vec<CliEvent> {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
        return Vec::new();
    };
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "init" => v["session_id"]
            .as_str()
            .map(|s| vec![CliEvent::Session(s.to_owned())])
            .unwrap_or_default(),
        Some("assistant") => v["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|part| match part["type"].as_str() {
                Some("text") => part["text"]
                    .as_str()
                    .filter(|t| !t.trim().is_empty())
                    .map(|t| CliEvent::Text(t.to_owned())),
                Some("tool_use") => Some(CliEvent::Tool {
                    name: part["name"].as_str().unwrap_or_default().to_owned(),
                    input: part["input"].clone(),
                }),
                _ => None,
            })
            .collect(),
        Some("result") => {
            let mut events = Vec::new();
            if let Some(s) = v["session_id"].as_str() {
                events.push(CliEvent::Session(s.to_owned()));
            }
            let usage = &v["usage"];
            let tokens = |k: &str| usage[k].as_u64().unwrap_or(0);
            events.push(CliEvent::Result {
                text: v["result"].as_str().unwrap_or_default().to_owned(),
                is_error: v["is_error"].as_bool().unwrap_or(false),
                input_tokens: tokens("input_tokens")
                    + tokens("cache_read_input_tokens")
                    + tokens("cache_creation_input_tokens"),
                output_tokens: tokens("output_tokens"),
            });
            events
        }
        _ => Vec::new(),
    }
}

/// A command for `program`. Under Windows a bare name is looked up in the
/// `PATH` as `.exe`, `.cmd` or `.bat` (npm installs `claude.cmd`, which
/// only runs through `cmd /C`).
pub fn base_command(program: &Path) -> Command {
    #[cfg(windows)]
    {
        let found = resolve_windows(program, std::env::var_os("PATH").as_deref());
        if let Some(path) = found.as_deref().or(Some(program))
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        {
            let mut command = Command::new("cmd");
            command.arg("/C").arg(path);
            return command;
        }
        if let Some(path) = found {
            return Command::new(path);
        }
    }
    Command::new(program)
}

/// Windows: the file a bare program name means (`.exe` before `.cmd`
/// before `.bat`, first match in the `PATH`).
#[cfg_attr(not(windows), allow(dead_code))]
fn resolve_windows(program: &Path, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    if program.extension().is_some() || program.components().count() > 1 {
        return None;
    }
    let dirs: Vec<PathBuf> = std::env::split_paths(path?).collect();
    for ext in ["exe", "cmd", "bat"] {
        for dir in &dirs {
            let candidate = dir.join(program).with_extension(ext);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn missing(program: &Path, e: &std::io::Error) -> AiError {
    AiError::new(
        codes::CLI_MISSING,
        format!(
            "{}: {e} – install Claude Code or set the program in the profile ({PROGRAM_ENV})",
            program.display()
        ),
    )
}

/// The error when the program cannot be started.
pub fn start_error(program: &Path, e: &std::io::Error) -> AiError {
    if e.kind() == std::io::ErrorKind::NotFound {
        missing(program, e)
    } else {
        AiError::new(codes::CLI_FAILED, format!("{}: {e}", program.display()))
    }
}

/// Windows: no console window for the tool.
fn no_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_event_stream() {
        let init = r#"{"type":"system","subtype":"init","cwd":"/p","session_id":"s-1","tools":[],"model":"haiku"}"#;
        assert_eq!(parse_line(init), vec![CliEvent::Session("s-1".into())]);
        let thinking = r#"{"type":"system","subtype":"thinking_tokens","session_id":"s-1"}"#;
        assert!(parse_line(thinking).is_empty());
        let answer = r#"{"type":"assistant","message":{"content":[
            {"type":"thinking","thinking":"","signature":"x"},
            {"type":"text","text":"Ich lese das Projekt."},
            {"type":"tool_use","id":"t1","name":"mcp__freya__project_info","input":{}}]},"session_id":"s-1"}"#
            .replace('\n', "");
        assert_eq!(
            parse_line(&answer),
            vec![
                CliEvent::Text("Ich lese das Projekt.".into()),
                CliEvent::Tool {
                    name: "mcp__freya__project_info".into(),
                    input: serde_json::json!({})
                }
            ]
        );
        let result = r#"{"type":"result","subtype":"success","is_error":false,"result":"hi","session_id":"s-1","usage":{"input_tokens":2,"cache_read_input_tokens":100,"output_tokens":5}}"#;
        assert_eq!(
            parse_line(result),
            vec![
                CliEvent::Session("s-1".into()),
                CliEvent::Result {
                    text: "hi".into(),
                    is_error: false,
                    input_tokens: 102,
                    output_tokens: 5
                }
            ]
        );
        assert!(parse_line("kein json").is_empty());
        assert!(parse_line(r#"{"type":"rate_limit_event"}"#).is_empty());
    }

    #[test]
    fn login_status_reads_only_what_it_needs() {
        let status = parse_login_status(
            r#"{"loggedIn": true, "authMethod": "claude.ai", "email": "geheim@example.org"}"#,
        )
        .unwrap();
        assert_eq!(
            status,
            LoginStatus {
                logged_in: true,
                method: Some("claude.ai".into())
            }
        );
        assert!(
            !parse_login_status(r#"{"loggedIn": false}"#)
                .unwrap()
                .logged_in
        );
        assert_eq!(parse_login_status("Not logged in"), None);
        assert_eq!(login_command(Path::new("claude")), "claude auth login");
        assert_eq!(
            login_command(Path::new("/opt/my tools/claude")),
            "\"/opt/my tools/claude\" auth login"
        );
    }

    #[test]
    fn windows_names_are_resolved() {
        let dir = std::env::temp_dir().join(format!("freya-cli-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("claude.cmd"), "").unwrap();
        let path = std::env::join_paths([&a, &b]).unwrap();
        assert_eq!(
            resolve_windows(Path::new("claude"), Some(&path)),
            Some(a.join("claude.cmd"))
        );
        // .exe geht vor, auch weiter hinten im PATH.
        std::fs::write(b.join("claude.exe"), "").unwrap();
        assert_eq!(
            resolve_windows(Path::new("claude"), Some(&path)),
            Some(b.join("claude.exe"))
        );
        assert_eq!(
            resolve_windows(Path::new("C:/x/claude.exe"), Some(&path)),
            None
        );
        assert_eq!(resolve_windows(Path::new("other"), Some(&path)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn command_line() {
        let request = CliRequest {
            program: "claude".into(),
            dir: "/p".into(),
            session: Some("s-1".into()),
            model: "haiku".into(),
            mcp_helper: "/usr/bin/freya-tde".into(),
            mcp_env: Some("1:t:Claude Code".into()),
        };
        let command = request.command();
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let has = |pair: [&str; 2]| args.windows(2).any(|w| w == pair);
        assert!(
            has(["--resume", "s-1"]) && has(["--model", "haiku"]),
            "{args:?}"
        );
        assert!(has(["--output-format", "stream-json"]));
        assert!(has(["--allowedTools", "mcp__freya__*"]));
        assert!(args.contains(&"--strict-mcp-config".to_owned()));
        // Die eigenen Schreib- und Shell-Werkzeuge sind aus.
        let off = args.iter().position(|a| a == "--disallowedTools").unwrap();
        assert_eq!(
            &args[off + 1..off + 1 + DISALLOWED_TOOLS.len()],
            DISALLOWED_TOOLS
        );
        let config: Value = serde_json::from_str(&request.mcp_config()).unwrap();
        assert_eq!(config["mcpServers"]["freya"]["args"][0], "--mcp");
        assert_eq!(command.get_current_dir(), Some(Path::new("/p")));
        let env: Vec<_> = command.get_envs().collect();
        assert!(
            env.iter()
                .any(|(k, v)| *k == crate::mcp::ENV && v.is_some_and(|v| v == "1:t:Claude Code"))
        );
    }
}

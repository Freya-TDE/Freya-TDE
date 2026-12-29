//! The MCP helper `freya-tde --mcp` relays stdio to a running server
//! (without UI: the server here answers itself, like the IDE would).

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;

use freya_tde::ai::ToolSpec;
use freya_tde::mcp::{ENV, McpRequest, McpServer};
use serde_json::{Value, json};

fn server() -> McpServer {
    McpServer::start(Arc::new(|request| match request {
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
            reply,
            ..
        } => {
            let _ = reply.send(Ok(format!(
                "{name} for {} ({})",
                caller.client,
                caller.profile.unwrap_or_default()
            )));
        }
    }))
    .unwrap()
}

/// Sends `messages` through the helper and returns its answers.
fn talk(command: &mut Command, messages: &[Value]) -> (Vec<Value>, String, bool) {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for m in messages {
        writeln!(stdin, "{m}").unwrap();
    }
    let expected = messages.iter().filter(|m| m.get("id").is_some()).count();
    let stdout = child.stdout.take().unwrap();
    let mut answers = Vec::new();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        answers.push(serde_json::from_str::<Value>(&line).unwrap());
        if answers.len() == expected {
            break;
        }
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    (
        answers,
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.success(),
    )
}

#[test]
fn helper_relays_to_the_server() {
    let server = server();
    let (answers, stderr, ok) = talk(
        Command::new(env!("CARGO_BIN_EXE_freya-tde"))
            .arg("--mcp")
            .env(ENV, server.env_value(Some("Claude Code"))),
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "claude-code", "version": "2"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "project_info", "arguments": {}}}),
        ],
    );
    assert!(ok, "{stderr}");
    assert_eq!(answers.len(), 3, "{answers:?}");
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "freya-tde");
    assert_eq!(answers[1]["result"]["tools"][0]["name"], "project_info");
    assert_eq!(
        answers[2]["result"]["content"][0]["text"],
        "project_info for claude-code (Claude Code)"
    );
}

#[test]
fn helper_finds_the_project_and_reports_a_missing_server() {
    let dir = std::env::temp_dir().join(format!("freya-mcp-helper-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    // Kein Freya TDE für den Ordner: klare Meldung, Fehlercode.
    let (_, stderr, ok) = talk(
        Command::new(env!("CARGO_BIN_EXE_freya-tde"))
            .arg("--mcp")
            .current_dir(dir.join("src"))
            .env_remove(ENV),
        &[],
    );
    assert!(!ok);
    assert!(stderr.contains("does not run"), "{stderr}");
    // Mit veröffentlichtem Endpunkt: gefunden über den Projektordner.
    let server = server();
    server.publish(&dir).unwrap();
    let (answers, stderr, ok) = talk(
        Command::new(env!("CARGO_BIN_EXE_freya-tde"))
            .args(["--mcp", "--project"])
            .arg(&dir)
            .env_remove(ENV),
        &[json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})],
    );
    assert!(ok, "{stderr}");
    assert_eq!(answers[0]["result"], json!({}));
    server.unpublish(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}

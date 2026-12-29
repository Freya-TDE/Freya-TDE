# 13 Automation and AI

[Contents](README.md) · back: [12 Settings](12-settings.md) · next: [14 RUF and RNCL](14-ruf.md)

From the start, Freya TDE has been built so that an AI (or a script) can use it without the UI. Every
function exists as a library API; results and messages are machine-readable.

## Principles

- **Library first:** the logic lives in modules without UI (`tdr_core`, `tdr_designer`, `freya_tde::wizard`,
  `git`, `debug`, `files`, `settings`, `codetools`, `tools`, `snippets` …); the windows only pass things on.
- **Stable codes:** messages have a fixed `code` in snake_case and a `detail`, and are serializable with
  serde (`Issue`, `CodegenIssue`, `WizardIssue`, `GitError` …).
- **Preview before writing:** code generation, file operations, Git commands, the new-project wizard and
  `cargo update` show first what would happen.
- **Deterministic:** same input, same output; formats are documented as schemas.

## Command line

```bash
freya-tde path/app.ptdr                 # open a project
freya-tde --commands cmds.json          # apply designer commands (JSON)
freya-tde --generate --show-code        # generate code and open it in the editor
freya-tde --screenshots shots           # every window as PNG, then quit
freya-tde --no-splash                   # without splash screen
freya-tde --mcp [--project folder]      # MCP server for AI command line tools (stdio)
```

Designer commands are JSON, e.g.:

```json
[{"command": "add_widget", "form": "main_form", "parent": "window", "type": "core/Button", "name": "ok"},
 {"command": "set_property", "form": "main_form", "element": "ok", "property": "caption", "value": {"Text": "OK"}}]
```

## From Rust

The IDE itself (`freya_tde::Ide`) offers automation for tests and a future AI integration: `run_commands`,
`design_surface` (simulate mouse and keys), `screenshots`, `code_text`/`set_code_text`, `create_project`,
`update_settings`, `run_tool`, `insert_snippet`, `dock_view`, `git_run`, `debug_command` and many more – an
overview is in [`ide/README.md`](../../ide/README.md).

## The AI integration

![Window "AI"](../images/ai-en.png)

The core is a library without UI (`freya_tde::ai`); the window **AI** (Window → AI, Ctrl+Shift+K) builds on
it. At the top you choose the AI from all profiles (drop-down); every AI has its own conversation per project,
switching shows the chosen AI's conversation, and the choice is remembered for the project (like "For this
project" in the settings). The other AIs keep working in the background; the drop-down shows "working …" or
"waiting for approval". Next to it is what the AI may do. Requests run in the background, so
does `cargo`; the AI's changes go through the same commands as the designer (undoable) and show up in open
code tabs at once.

- **Providers:** three protocols cover the usual cloud services and local models, also in the local network –
  Anthropic Messages (Claude), OpenAI-compatible (OpenAI, xAI/Grok, Mistral, DeepSeek, Groq, OpenRouter,
  Ollama, LM Studio, llama.cpp, vLLM …) and Google Gemini. `Client::models` lists the models, `Client::chat`
  sends a request (synchronous, for worker threads), `Client::chat_stream` too, but hands over the text piece by
  piece as it is written (server-sent events; a server without streaming is read the usual way). The AI window
  shows answers this way while they are being written. Errors have stable codes (`auth_failed`, `rate_limited`,
  `unreachable`, `timeout` …). If an API key would go over `http://` to another machine, Freya TDE warns
  (`insecure_key_transport`).
- **Tools** are the library API: reading (`project_info`, `list_files`, `read_file`, `search_files`,
  `read_form`, `component_types`, `problems`, `generated_code`) is always allowed; changing (`write_file`,
  `edit_file`, `designer`, `generate_code`) and running (`cargo` check/clippy/test) follow the project's
  permission. The AI changes forms only through designer commands and never touches generated files.
- **Permission per project:** "read only", "with preview" (default: every change is first a proposal with a
  diff and only "Accept" applies it) and "autonomous". It lives in the personal settings, not in the
  `.ptdr` – a cloned repository cannot grant the AI rights.
- **Conversation:** `Conversation` is a state machine without network or UI (`say`, `request`, `receive`,
  `decide`); `ai::run` handles one message in a loop (tests, scripts).
- **Skills** in the open Agent Skills format: built in are the skills of Freya TDE (`ide/skills`), RUF and the
  CT-Editor. A project's own skills (`.agents/skills/`) apply only after approval; the approval remembers the
  SHA-256 of the content, so a changed skill needs a new one. The AI first sees only names and descriptions
  and loads the text when needed (`load_skill`).
- **Skill packs** bring new skills between two releases. The launcher puts them into the write-protected
  installation folder: `<program>/../share/freya-tde/skills` (Linux, Homebrew) or `<program folder>/skills`
  (Windows); `FREYA_TDE_SKILL_PACK` comes first (tests). A pack consists of `pack.json` (`format`, `version`,
  `min_freya`, the SHA-256 of every `<name>/SKILL.md`), `pack.json.sig` (Ed25519 signature over `pack.json`,
  hex) and the skill folders. Freya TDE checks the signature against the built-in key, the minimum version and
  every file; unlisted files are not allowed. Any error refuses the whole pack, the message appears under
  "Problems" (source AI, codes `skill_pack_no_key`, `skill_pack_signature`, `skill_pack_hash`,
  `skill_pack_version`, `skill_pack_invalid`). A pack skill replaces the built-in one of the same name and is
  trusted like it.

### Conversations are kept

Every conversation is stored in the project after every round and continued when the project is opened again
– the AI goes on with its context (like `claude --resume`). The files are kept only locally in
`.freya-tde/ai/`; the folder `.freya-tde/` carries its own `.gitignore` with `*` and is never committed, even
without an entry in the project's `.gitignore` (files readable by the owner only). An unsaved project has no
folder yet; its conversation stays in memory. **Conversation ▾** offers:

- **New conversation:** the current one goes into the project's archive.
- **Hand over to …:** another AI goes on with this conversation (its own goes into the archive). Between a
  command line tool and an API AI the conversation text is handed over as context.
- **Earlier conversations:** bring back an archived conversation.
- **Summarise now** (see below), for a command line tool **Log in**.

A broken or newer history file is never overwritten (`history_unreadable`).

### Summarising long conversations

Before a message is sent, Freya TDE estimates the context (about four characters per token). Once it passes
three quarters of the profile's context size, the same AI summarises the older rounds; the last rounds stay
word for word, a tool round is never cut and the window keeps the full text. By hand: **Conversation ▾ →
Summarise now**. The context size is set in the profile (empty = the provider's usual size, chosen cautiously
– for local models with a larger context enter your own number).

### Freya TDE as MCP server

AI command line tools such as Claude Code use the same tools as the AI window – with the same permissions,
previews and undo – over the Model Context Protocol:

```bash
claude mcp add freya -- freya-tde --mcp
```

`freya-tde --mcp [--project folder]` is a helper the command line tool starts: it finds the running Freya TDE
of the project through `.freya-tde/mcp.json` (127.0.0.1 with a random token, owner only; also from
subfolders) or `FREYA_TDE_MCP` and only relays the messages. Reading runs at once; with "with preview" changes
appear in the AI window as proposals with the program's name (`[claude-code] …`) and wait for **Accept** – a
rejected one returns an error with the reason. If Freya TDE does not run for the folder, the helper says so.

### AI command line tools in the AI window

- **Claude Code** (provider "Claude Code (command line)"): Freya TDE runs `claude -p` for every message in the
  project folder with Freya TDE's MCP server and shows the answers; the session is stored in the project and
  continued with `--resume`. Claude Code's own edit and shell tools are switched off – every change goes
  through Freya TDE's tools. Program from the profile, `FREYA_TDE_CLAUDE` or the `PATH` (Windows: `claude.exe`
  or npm's `claude.cmd`). Freya TDE stores no login data and only asks `claude auth status`. If Claude Code is not
  logged in, Freya TDE runs `claude auth login` in a terminal right away (also **Conversation ▾ → Log in**), the
  login happens in the browser at the provider; the message is back in the input. The
  provider's terms apply.
- **Agents over ACP** (provider "Agent (ACP)", Agent Client Protocol): the profile holds the command line, e.g.
  `gemini --acp`, `agy acp` (Antigravity), `claude-agent-acp` or `codex-acp`. Freya TDE starts the agent once per conversation, opens
  its session in the project folder with Freya TDE's MCP server and loads it again after a restart. Freya TDE
  offers no file system or terminal of its own, switches the session into the agent's "ask first" mode and
  answers permission requests itself: reading, searching and Freya TDE's tools are allowed, the agent's own
  editing, deleting, moving and shell are refused. If the agent is not logged in, Freya TDE starts its login
  right away – in a terminal when the agent names a command for it (`agy acp --login`, the subscription for the
  Claude adapter), else it asks the agent to log in itself. Ways with billing (API key, console, cloud, gateway)
  are never chosen by Freya TDE on its own. Gemini CLI connects MCP servers only in folders it trusts –
  trust the project folder in Gemini first. `FREYA_TDE_DEBUG_ACP=1` prints every message of the agent to stderr
  (diagnosis).

A test against a real provider runs with
`FREYA_TDE_TEST_AI="ollama|http://localhost:11434|qwen3:8b" cargo test -p freya-tde --test ai_live`
(key from `FREYA_TDE_AI_KEY`).

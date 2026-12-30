# Changelog

All notable changes to Freya TDE. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versions follow
[Semantic Versioning](https://semver.org/). Downloads: [GitHub releases](https://github.com/Freya-TDE/Freya-TDE/releases),
the DS-Launcher and Homebrew (`freya-tde/tap/freya-tde`). RUF and the CT-Editor have their own changelogs
([RUF](RUF/CHANGELOG.md), [CT-Editor](CT-Editor/CHANGELOG.md)).

*Alle wichtigen Änderungen an Freya TDE, neueste Version oben. Die Einträge sind englisch wie die
Commit-Messages; das Handbuch (`docs/de`, `docs/en`) erklärt die Funktionen auf Deutsch und Englisch.*

## [Unreleased]

## [0.6.0] – 2026-12-30

### Added
- Firebird pack (`firebird`, **Firebird 5 and newer only**): `Connection` to a server (pure Rust client, no
  fbclient needed) or an embedded database file (the Firebird 5 runtime in `<program>/firebird`, the file
  created if missing), checked at connect – older servers are refused with `firebird_version_unsupported`.
  `Query` is a data source for lists, grids, data sets and bound fields and writes edited rows back (`table`,
  `key`). Generated code uses `crate::app::FirebirdPool` (`query`, `execute`, `engine_version`) and
  `firebird_get` (columns by name). Driver rsfbclient 0.31 (MIT) with r2d2_firebird.
- Firebird runtime for embedded databases: Freya TDE downloads the official Firebird 5 package of the system itself
  (version and SHA-256 pinned in `components/firebird/runtime.toml`), unpacks it into its cache and puts the
  embedded part next to the program after every build (`target/<profile>/firebird`, own `firebird.conf` with
  `ServerMode = SuperClassic`, licence texts). `freya-tde --firebird-runtime <program>` does the same for own
  scripts and releases. Linux ships the system's `libtommath`; macOS unpacks the `.pkg` and relocates and re-signs
  its libraries.
- Firebird in the schema browser: window "Database", "Test connection" and "Take columns from the database" for
  Firebird connections and queries – tables, views, columns with primary keys, procedures and functions from the
  system tables, result columns of a statement without running it. Embedded databases are opened with the cached
  runtime (`ServerMode = SuperClassic`, so the running program may have the same file open) and never created;
  relative paths start at `target/debug/` like the program's. Firebird older than 5 is refused.
- New-project wizard: Firebird 5 as database, "Firebird 5 – Server" or "Firebird 5 – Embedded" (a file next to the
  program, created on the first start); the address becomes the connection's properties (code
  `firebird_url_invalid` if it cannot be read). Manual (de/en, chapter 8), pack list and the IDE's skill describe
  Firebird.
- AI conversations are kept: every AI (profile) has its own conversation per project, stored after every round
  and continued when the project is opened again – the AI goes on with its context. Stored only locally in the
  project in `.freya-tde/`, which carries its own `.gitignore` (`*`), so it is never committed.
- AI window "Conversation ▾": start a new conversation (the old one goes into the project's archive), hand the
  conversation over to another AI, or continue an earlier one.
- Long AI conversations are summarised before they fill the model's context: before a message is sent, the
  older rounds are replaced by a summary written by the same AI (the last rounds stay word for word, the window
  keeps the full text). Also by hand: "Conversation ▾ → Summarise now". The context size is set per profile in
  the settings (next to the model; empty = the provider's usual size).

- Freya TDE is an MCP server: AI command line tools such as Claude Code use the same tools as the AI window
  (project, forms, code, problems, designer commands, files, code generation, cargo) with the same permissions,
  previews and undo – changes wait for approval in the AI window, marked with the client's name. Register it
  with `claude mcp add freya -- freya-tde --mcp`; the helper finds the running Freya TDE of the project
  through `.freya-tde/mcp.json` (127.0.0.1 with a random token, owner only, never committed). The AI's tools
  cannot read `.freya-tde/`.
- Claude Code as an AI in the AI window (provider "Claude Code (command line)"): Freya TDE runs `claude` for every
  message in the project folder and shows its answers; its session is stored in the project and continued
  (`--resume`), so it keeps its context between sessions. Claude Code works with Freya TDE's tools over MCP;
  its own file editing and shell tools are switched off, so every change goes through Freya TDE's permissions
  and previews. Freya TDE stores no login data: it only asks whether `claude` is logged in; "Conversation ▾ →
  Log in" runs `claude auth login` in a terminal (browser login by the provider); when `claude` is not logged in,
  this starts by itself and the message goes back into the input. Program from the profile,
  `FREYA_TDE_CLAUDE` or the `PATH` (Windows: `claude.exe` or npm's `claude.cmd`).
- AI agents over the Agent Client Protocol (provider "Agent (ACP)", command line in the profile, e.g.
  `gemini --acp`, `agy acp` (Antigravity), `claude-agent-acp` or `codex-acp`): Freya TDE starts the agent once per conversation, opens
  its session in the project folder with Freya TDE's MCP server and streams its answers; the session is stored
  and loaded again (its replay is not shown twice). Freya TDE offers no file system or terminal of its own,
  switches the session into the agent's "ask first" mode and answers permission requests itself: reading,
  searching and Freya TDE's tools are allowed (recognised by name or server, whatever kind the agent gives
  them), the agent's own editing, deleting, moving and shell tools are refused – changes go through Freya TDE's previews. Gemini CLI connects MCP servers only in folders it trusts
  (its folder trust): trust the project folder in Gemini first. `FREYA_TDE_DEBUG_ACP=1` prints the agent's
  messages to stderr. An agent that is not logged in gets its login started right away: in a terminal with the
  command it names (`agy acp --login`; the subscription for the Claude adapter), else by the agent itself
  (`authenticate`); ways with billing (API key, console, cloud, gateway) are never chosen automatically.

### Changed
- Switching the AI in the drop-down shows that AI's own conversation instead of continuing the current one with
  the new AI; the other AIs keep working in the background (the drop-down marks AIs that are working or wait
  for approval). Handing a conversation over is now an explicit step.

### Fixed
- Debugger: an adapter that crashes right at its start is skipped, so gdb is used instead (Windows: LLVM's
  lldb-dap without the Python runtime `python3.dll`). Windows with gdb: Rust values (`String`, `Vec` …) are shown
  readably – Freya TDE loads Rust's pretty printers itself, Windows programs do not name them; paths go to gdb
  with `/` (gdb read the `\` as escapes). gdb no longer asks about debuginfod at start (`DEBUGINFOD_URLS`), which
  could hang a session. `FREYA_TDE_DEBUG_DAP=1` prints the messages to and from the debug adapter.
- When rust-analyzer ends right at its start, the status line names the reason (e.g. rustup without a default
  toolchain) instead of only "rust-analyzer ended".
- Windows: on a small main monitor the standard arrangement fitted windows to the screen without their invisible
  shadow, so the visible frame sat 12 px too low (and a test of it failed on Windows).
- Debugger on Windows with gdb: the program never started from Freya TDE (gdb's DAP replaces the program's
  whole environment with the one sent, and an empty one makes Windows refuse to create the process; gdb did
  not report it). Freya TDE now sends no empty environment and gives gdb the current one plus the extras.
- Debugger: a debug adapter is now probed with a real `initialize` request – LLVM's lldb-dap on Windows without
  Python crashes only then, so it was used and the session ended at once; now gdb is taken instead.
- Debugger "stop on panic" with Apple's lldb (macOS): current Rust names the function `__rustc::rust_panic`,
  which Apple's lldb does not find by its short name – the debugger never stopped on a panic. Freya TDE now sets
  both names.
- Code completion (Ctrl+Shift+C) added no method when the project was reached through a symbolic link (on macOS
  every folder below `/var`): rust-analyzer reports the resolved path and the change was dropped.
- freya backend on Windows with the GNU toolchain (MSYS2): instead of a puzzling Skia build error the build stops
  with `host_unsupported` and how to switch the project to the MSVC toolchain (freya ships Skia prebuilt only
  for it). Packs can declare such limits with `[backend] unsupported-hosts`.

## [0.5.1] – 2026-12-09

### Fixed
- Linux with several monitors: the standard window arrangement goes on the main (primary) monitor and is fitted
  to it. It used fixed positions from the top left of the whole desktop – with a smaller monitor left of the
  main one the windows ended up there or off screen.

## [0.5.0] – 2026-12-08

### Added
- Data sets, bound fields and a navigator, like Delphi's `TDataSet`, `TDBEdit` and `TDBNavigator`:
  - `core/DataSet` (palette "Data") loads the rows of a data source and keeps the current record and the
    record being edited; events `on_move`, `on_post`, `on_delete`, `on_post_error`; methods
    `<ds>_first/prior/next/last/goto`, `<ds>_current`, `<ds>_edit_field`, `<ds>_post`, `<ds>_cancel`,
    `<ds>_insert`, `<ds>_delete`, `<ds>_reload`.
  - Label, Edit and CheckBox and every backend's memo, switch and slider (GTK/egui also spin boxes) can be
    bound to a column (`data_set`, `data_field`); typing goes into the record.
  - `core/DataNavigator` with the buttons first, prior, next, last, new, delete, edit, save, cancel, reload
    (each can be hidden, symbols or words).
  - Designer: bound widgets carry a database badge and show their column (`[name]`); the object inspector
    offers the columns for `data_field`, `display_field`, `value_field` and `fields`; the Structure window
    shows `→ dataset.column`; the palette tooltip says which types can be bound.
  - Pack format: `[component.field]` and `[extend.field]` (`value`, `changed`, `set`).

### Changed
- TLS of the HTTP and WebSocket clients: new property `tls` – `AwsLc` (default, aws-lc-rs with the
  post-quantum key exchange X25519MLKEM768; builds on Windows without NASM) or `Ring` (the previous provider,
  deprecated by rustls 0.23.48).
- DataGrids show a data set (`data_source` points at a `DataSet`, no longer at the query); the editing events
  moved to the data set. Every bound grid reports row changes, not only editable ones.
- CT-Editor 0.4.6 (RUF 0.4.3 window fixes).
- About window and splash screen: darker, larger text below the name, version in bold.
- Handbook chapter 2: DS-Launcher prerequisites in tabs per program and "Optional", new screenshots.
- Release workflow: the Rust cache is warmed on `main` and restored by the release runs (build jobs take
  minutes instead of a quarter of an hour).

### Fixed
- rust-analyzer: files changed while it was still indexing got no diagnostics afterwards (seen on
  Windows: syntax errors only showed after the next change); open files are handed over once more when
  indexing is done.

## [0.4.0] – 2026-12-06

### Added
- Maximizing the main window arranges all windows: full width, tool windows to the screen edges, messages
  at the task bar with 7 terminal lines, designer and code editor in between; a second click restores
  everything. Designer and code editor snap into place at start; tool windows cannot be maximized.
- Terminal: choice of the shell (settings: System or a shell found – `/etc/shells` on Linux/macOS; cmd,
  PowerShell, PowerShell 7, Git Bash or MSYS2 Bash, WSL with an installed distribution on Windows), "▾"
  next to "+ New" opens a terminal with another shell.
- Handbook: screenshots of the windows (de/en), made by the example `doc_screenshots`.

### Changed
- New standard window arrangement (main window flush top left, nothing covers the palette); windows
  without a stored position use it, windows that are undocked return to their old place.
- The main window fits its height to the palette.
- Natural widths for buttons and drop-downs instead of fixed ones.
- RUF 0.4.1 – 0.4.3.

### Fixed
- Windows: ConPTY waited for the answer to the cursor position request before the shell showed anything;
  Quit froze the IDE while closing the pseudo console.
- Windows: no `\\?\` in paths and titles; Git works with MSYS2's git; windows keep their size (title bar).
- Windows: the shell list shows WSL only with a distribution and names MSYS2's bash correctly.
- macOS: focus and Command-key shortcuts (RUF), symbols missing in the fonts GTK uses on macOS.
- Designer: children keep their place when a container switches to absolute positioning.

## [0.3.0] – 2026-11-28

### Added
- Seventh UI backend **freya** (freyaui.dev, an independent project by marc2332, MIT – not related to
  Freya TDE): all of freya's components in the palette, feature widgets (markdown, code editor with
  tree-sitter languages, terminal, chart, canvas, camera, video, HTML view, Lucide icons), style, animation
  and events on every widget, window switches, tray, further forms as windows, router, translations with
  Fluent, switches for freya-radio, freya-query and freya-sdk. freya's own AI skill is embedded with its
  license.
- Pack format: `[pack] title`, backend-wide widget properties and events, conditional backend
  dependencies; templates get the used types.

## [0.2.2] – 2026-11-27

### Fixed
- Windows 10/11: windows keep their size across restarts (RUF learns the title bar offset); the main
  window is no longer cut off.

## [0.2.1] – 2026-11-27

### Added
- Code window: tabs can be reordered by dragging.

### Fixed
- Windows 11: the drag icon no longer stays on screen.
- Debugger buttons sized for the theme.

## [0.2.0] – 2026-11-26

### Added
- English version: user interface, messages and errors, packs and palette, AI texts in English. The
  language follows the system and can be chosen in the settings.

## [0.1.6] – 2026-11-25

### Changed
- The designer is above the code window at start; lower minimum height of the main window on Linux and
  macOS.

### Added
- `FREYA_TDE_DEBUG_WINDOWS` for window diagnostics.

## [0.1.5] – 2026-11-25

### Fixed
- Window places are applied again once the start-up resizing is done (RUF 0.3.4).

## [0.1.4] – 2026-11-25

### Fixed
- Terminal and Git graph follow light/dark at once; the database hint wraps below the buttons (RUF 0.3.3).

## [0.1.3] – 2026-11-20

### Added
- All tool windows dock and undock by their grip (the project manager is its own window).
- Code editor: close tabs with "x" or the middle mouse button; drag a tab out into its own window and back.

### Fixed
- Context menus reach their window while docked.
- Windows: minimum height of the main window, so the palette and the status line fit.

## [0.1.2] – 2026-11-18

### Fixed
- Windows: no console window (GUI subsystem, child processes start hidden), program icon in the `.exe`,
  the theme setting is applied again after start.
- Debugger: finds `lldb-dap` in `%ProgramFiles%\LLVM\bin` (winget's LLVM is not in the `PATH`).

## [0.1.1] – 2026-11-17

### Changed
- The CT-Editor is no longer bundled: the DS-Launcher installs it along, Homebrew as a dependency; Freya TDE
  finds it next to its own folder.

## [0.1.0] – 2026-11-17

First release.

- Component model with properties, events, provides/requires, dependency graph and code generation
  (`tdr-core`); packs as TOML (`components/`, `widgets/`).
- Designer with palette, object inspector, structure, layouts, sizes in percent and anchors.
- UI backends GTK 4, egui, iced, Slint, Flutter and WebView; data binding of lists and tables (SQLx,
  Redis), editing in the data grid, pictures.
- Code editor (GtkSourceView 5) with rust-analyzer, code completion like the Lazarus CodeTools, snippets,
  tool bar (check, clippy, format, test, update, docs, SQLx prepare).
- Debugger (DAP with `lldb-dap` or `gdb`), source control with Git, project manager, database window,
  terminal, AI window with several providers and signed skill packs.
- New project wizard, free-floating windows with stored arrangement, handbook in German and English.

[Unreleased]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.6.0...HEAD
[0.6.0]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.5.1...v0.6.0
[0.5.1]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.1.6...v0.2.0
[0.1.6]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.1.5...v0.1.6
[0.1.5]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.1.4...v0.1.5
[0.1.4]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/Freya-TDE/Freya-TDE/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/Freya-TDE/Freya-TDE/releases/tag/v0.1.0

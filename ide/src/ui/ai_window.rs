//! Window "KI": conversation with the AI of the chosen profile (drop-down,
//! switchable at any time, remembered per project), what it may do in the
//! project, its proposals with preview, the active skills and the input.
//! Dockable as a tab like structure and object inspector.
//!
//! Every AI (profile) has its own conversation per project, stored locally
//! in the project after every round ([`crate::ai::history`]) and continued
//! when the project is opened again. Switching the AI shows its
//! conversation; the others go on in the background. "Gespräch ▾" starts a
//! new one (the old one goes into the archive), hands the conversation over
//! to another AI or brings back an earlier one.
//!
//! The logic is [`crate::ai`]: requests go to a worker thread, tools run
//! here on the [`Session`] (same commands and undo as the designer), cargo
//! runs in the background.
//!
//! *Fenster „KI“: Gespräch mit der KI des gewählten Profils (Drop-down),
//! Rechte, Vorschläge mit Vorschau, Skills und Eingabe.*

use crate::tr;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rncl::prelude::*;
use ruf::dialog;

use super::{Ide, with, with0};
use crate::ai::history::{self, Archived, History, SavedConversation};
use crate::ai::skills::SkillOrigin;
use crate::ai::{
    self, AiError, ChatResponse, Client, Conversation, Decision, Event, ModelInfo, Proposal,
    SkillTable, Turn, Workspace,
};
use crate::desktop::window;
use crate::mcp::{Caller, McpRequest};
use crate::session::{Changes, Session};
use crate::settings::{AiPermission, AiProfile, Settings};

/// Results of the background work. The first field names the profile
/// whose conversation asked.
pub enum AiDone {
    /// A piece of the answer's text arrived (request generation, text).
    Text(String, u64, String),
    /// The model answered (request generation, answer).
    Chat(String, u64, Result<ChatResponse, AiError>),
    /// A cargo run finished (generation, call id, report).
    Run(String, u64, String, Result<String, String>),
    /// The summary of the older conversation arrived (generation, what was
    /// summarised, send the waiting request afterwards, answer).
    Summary(
        String,
        u64,
        Box<ai::Compaction>,
        bool,
        Result<ChatResponse, AiError>,
    ),
    /// "Abrufen" in the settings window answered (request number, models).
    Models(u64, Result<Vec<ModelInfo>, AiError>),
    /// An AI command line tool reported something (generation, event).
    Cli(String, u64, ai::cli::CliEvent),
    /// The command line tool ended (generation, error).
    CliEnd(String, u64, Result<(), AiError>),
    /// The agent needs a login in a terminal (command line).
    CliLogin(String, String),
}

const M: i32 = 6;
const ROW: i32 = 28;
const GAP: i32 = 6;
/// How often streamed text is shown.
const STREAM_INTERVAL: std::time::Duration = std::time::Duration::from_millis(80);

/// The conversation of one AI (profile) in the project.
#[derive(Default)]
struct Chat {
    conversation: Option<Conversation>,
    /// Creation time, title and CLI session of the stored conversation.
    saved: Option<SavedConversation>,
    /// The text of the window for this conversation.
    transcript: String,
    status: String,
    busy: bool,
    /// Counts requests; answers of an older (cancelled) one are dropped.
    generation: u64,
    /// Text of the running request already shown (streaming).
    streamed: String,
    shown_events: usize,
    /// The waiting proposals with the developer's decision so far.
    decisions: Vec<(Proposal, Option<bool>)>,
    /// Changes asked for over MCP (AI command line tools), waiting for
    /// approval; decided one by one.
    mcp_waiting: Vec<McpWaiting>,
    /// The stored file could not be read: never overwrite it.
    unreadable: bool,
    /// The running command line tool (to cancel it).
    cli_child: Option<Arc<Mutex<Option<std::process::Child>>>>,
    /// Context handed over from another AI, sent with the next message to
    /// a command line tool.
    handed_context: Option<String>,
    /// The running ACP agent and its session (kept between messages).
    acp: Arc<Mutex<Option<AcpLink>>>,
    /// The last message to a command line tool (back into the input when
    /// it first has to log in).
    last_prompt: Option<String>,
    /// How this agent logs in in a terminal, once it told us.
    login_command: Option<String>,
}

/// An ACP agent of a conversation: connection, session and the request
/// its events belong to.
struct AcpLink {
    connection: Arc<ai::acp::AcpConnection>,
    session: String,
    generation: Arc<std::sync::atomic::AtomicU64>,
}

/// A change asked for over MCP that waits for the developer.
struct McpWaiting {
    proposal: Proposal,
    /// Who asked (`claude-code` …).
    client: String,
    reply: std::sync::mpsc::Sender<Result<String, String>>,
}

/// Conversation that shows MCP calls when no AI profile is set up.
const MCP_CHAT: &str = "(MCP)";

impl Chat {
    fn idle(&self) -> bool {
        !self.busy && self.decisions.is_empty() && self.mcp_waiting.is_empty()
    }

    /// What waits for a decision: the conversation's proposals, then the
    /// MCP ones (marked with their client).
    fn waiting(&self) -> Vec<(Proposal, Option<bool>)> {
        let mut list = self.decisions.clone();
        list.extend(self.mcp_waiting.iter().map(|w| {
            let mut p = w.proposal.clone();
            p.summary = format!("[{}] {}", w.client, p.summary);
            (p, None)
        }));
        list
    }
}

/// State of the AI window: the conversations of the project per profile.
#[derive(Default)]
pub struct AiState {
    chats: HashMap<String, Chat>,
    /// The profile whose conversation the window shows.
    visible: Option<String>,
    skills: SkillTable,
    /// The project conversations and skills belong to (its `.ptdr`).
    project: Option<PathBuf>,
    /// Folder of the saved project (conversations are stored there).
    project_dir: Option<PathBuf>,
    loaded: bool,
    /// Profile and permission chosen while the project is unsaved.
    profile: Option<String>,
    permission: Option<AiPermission>,
    /// Names of the profiles in the drop-down (same order).
    profile_names: Vec<String>,
    /// Earlier conversations of the visible AI ("Gespräch ▾").
    archived: Vec<Archived>,
    /// Other profiles offered for "Übergeben an".
    hand_over: Vec<String>,
}

impl AiState {
    fn current(&self) -> Option<&Chat> {
        self.visible.as_ref().and_then(|p| self.chats.get(p))
    }

    fn decisions(&self) -> Vec<(Proposal, Option<bool>)> {
        self.current().map(Chat::waiting).unwrap_or_default()
    }
}

pub struct AiWindow {
    pub window: RnclWindow,
    pub pane: super::dock::DockPane,
    profile_label: RnclLabel,
    profile: RnclComboBox,
    permission_label: RnclLabel,
    permission: RnclComboBox,
    new_chat: RnclButton,
    skills: RnclLabel,
    approve_skills: RnclButton,
    transcript: RnclTextArea,
    proposals: RnclListBox,
    preview: RnclTextArea,
    accept: RnclButton,
    reject: RnclButton,
    accept_all: RnclButton,
    input: RnclTextArea,
    send: RnclButton,
    cancel: RnclButton,
    status: RnclLabel,
    pub state: RefCell<AiState>,
}

/// The window's menu (shortcuts while it is its own window).
pub(super) fn menu() -> Menu {
    Menu::new()
        .item("ai.send", &tr!("menu.ai.send"), Some("Ctrl+Enter"))
        .item("ai.cancel", &tr!("menu.ai.cancel"), None)
        .item("ai.new", &tr!("menu.ai.new"), None)
        .separator()
        .item("ai.accept", &tr!("menu.ai.accept"), None)
        .item("ai.reject", &tr!("menu.ai.reject"), None)
        .item("ai.accept_all", &tr!("menu.ai.accept_all"), None)
        .separator()
        .item("ai.skills", &tr!("menu.ai.skills"), None)
}

impl AiWindow {
    pub fn build() -> Self {
        let window = RnclWindow::new(&tr!("ai.title"));
        window.set_menu_bar(vec![(tr!("ai.title"), menu())]);
        let pane = super::dock::DockPane::new(&window, window::AI, &tr!("ai.title"));
        let p = &pane.root;
        let profile_label = RnclLabel::new(p, &tr!("ai.title"));
        let profile = RnclComboBox::new(p);
        profile.widget().set_tool_tip(&tr!("ai.profile_tip"));
        let permission_label = RnclLabel::new(p, &tr!("ai.may"));
        let permission = RnclComboBox::new(p);
        permission.set_items(&AiPermission::ALL.map(AiPermission::label));
        permission.widget().set_tool_tip(&tr!("ai.permission_tip"));
        let new_chat = RnclButton::new(p, &tr!("ai.conversation"));
        new_chat.widget().set_tool_tip(&tr!("ai.conversation_tip"));
        let skills = RnclLabel::new(p, "");
        let approve_skills = RnclButton::new(p, &tr!("ai.project_skills"));
        approve_skills
            .widget()
            .set_tool_tip(&tr!("ai.project_skills_tip"));
        let transcript = RnclTextArea::new(p);
        transcript.set_read_only(true);
        transcript.set_word_wrap(true);
        transcript.add_highlight_rule(r"^Du:", "#2a7ae2", true);
        transcript.add_highlight_rule(r"^KI:", "#2e9d4f", true);
        transcript.add_highlight_rule(r"^Fehler:.*", "#d03b3b", false);
        transcript.add_highlight_rule(r"^\s+✗.*", "#d03b3b", false);
        transcript.add_highlight_rule(r"^\s+✓.*", "#2e9d4f", false);
        transcript.add_highlight_rule(r"^\s+\?.*", "#c27c0e", true);
        transcript.add_highlight_rule(r"^\s+·.*", "#888888", false);
        transcript.add_highlight_rule(r"^—.*—$", "#888888", false);
        let proposals = RnclListBox::new(p);
        let preview = RnclTextArea::new(p);
        preview.set_read_only(true);
        preview.set_monospace(true);
        preview.set_word_wrap(true);
        preview.add_highlight_rule(r"^\+.*", "#2e9d4f", false);
        preview.add_highlight_rule(r"^-.*", "#d03b3b", false);
        preview.add_highlight_rule(r"^@@.*", "#888888", false);
        let accept = RnclButton::new(p, &tr!("ai.accept"));
        let reject = RnclButton::new(p, &tr!("ai.reject"));
        let accept_all = RnclButton::new(p, &tr!("ai.accept_all"));
        let input = RnclTextArea::new(p);
        input.set_word_wrap(true);
        input.set_placeholder(&tr!(
            "ai.input_placeholder",
            key = super::git_window::commit_key()
        ));
        let send = RnclButton::new(p, &tr!("menu.ai.send"));
        let cancel = RnclButton::new(p, &tr!("menu.ai.cancel"));
        let status = RnclLabel::new(p, "");
        Self {
            window,
            pane,
            profile_label,
            profile,
            permission_label,
            permission,
            new_chat,
            skills,
            approve_skills,
            transcript,
            proposals,
            preview,
            accept,
            reject,
            accept_all,
            input,
            send,
            cancel,
            status,
            state: RefCell::new(AiState::default()),
        }
    }

    fn deciding(&self) -> bool {
        !self.state.borrow().decisions().is_empty()
    }

    /// Lays out the content of the pane (`w` × `h`).
    fn layout(&self, w: i32, h: i32) {
        let mut y = self.pane.layout_grip(w) + 2;
        let inner = (w - 2 * M).max(100);
        // Profil, Rechte, Neu – Breiten nach dem Thema (feste Werte waren unter GTK zu
        // schmal, die Drop-downs schoben sich unter „Neu“). Reicht eine Zeile nicht,
        // kommen die Rechte in eine eigene.
        let natural = |widget: &Widget| {
            widget.adjust_size();
            widget.size().width
        };
        let new_w = natural(self.new_chat.widget()).max(60);
        let label_w = natural(self.profile_label.widget()) + GAP;
        let permission_label_w = natural(self.permission_label.widget()) + GAP;
        let permission_nat = natural(self.permission.widget()).max(60);
        let profile_min = 120;
        let one_row =
            label_w + profile_min + GAP + permission_label_w + permission_nat + GAP + new_w;
        self.new_chat.set_geometry(w - M - new_w, y, new_w, ROW);
        self.profile_label.set_geometry(M, y, label_w, ROW);
        if inner >= one_row {
            let profile_w =
                inner - label_w - GAP - permission_label_w - permission_nat - GAP - new_w;
            self.profile.set_geometry(M + label_w, y, profile_w, ROW);
            let x = M + label_w + profile_w + GAP;
            self.permission_label
                .set_geometry(x, y, permission_label_w, ROW);
            self.permission
                .set_geometry(x + permission_label_w, y, permission_nat, ROW);
        } else {
            let profile_w = (inner - label_w - GAP - new_w).max(60);
            self.profile.set_geometry(M + label_w, y, profile_w, ROW);
            y += ROW + GAP;
            self.permission_label
                .set_geometry(M, y, permission_label_w, ROW);
            let permission_w = (inner - permission_label_w).min(permission_nat.max(160));
            self.permission
                .set_geometry(M + permission_label_w, y, permission_w.max(60), ROW);
        }
        y += ROW + GAP;
        // Skills.
        let skill_w = natural(self.approve_skills.widget()).max(130);
        self.skills
            .set_geometry(M, y, (inner - skill_w - GAP).max(10), ROW);
        self.approve_skills
            .set_geometry(w - M - skill_w, y, skill_w, ROW);
        y += ROW + GAP;
        // Unten: Status, Eingabe, ggf. Vorschläge.
        let status_y = h - M - 20;
        self.status.set_geometry(M, status_y, inner, 20);
        let input_h = 76;
        let input_y = status_y - GAP - input_h;
        let button_w = natural(self.send.widget())
            .max(natural(self.cancel.widget()))
            .max(100);
        self.input
            .set_geometry(M, input_y, (inner - button_w - GAP).max(10), input_h);
        self.send
            .set_geometry(w - M - button_w, input_y, button_w, ROW);
        self.cancel
            .set_geometry(w - M - button_w, input_y + ROW + GAP, button_w, ROW);
        let mut bottom = input_y - GAP;
        let deciding = self.deciding();
        for widget in [
            self.proposals.widget(),
            self.preview.widget(),
            self.accept.widget(),
            self.reject.widget(),
            self.accept_all.widget(),
        ] {
            widget.set_visible(deciding);
        }
        if deciding {
            let buttons_y = bottom - ROW;
            let bw = ((inner - 2 * GAP) / 3).max(40);
            self.accept.set_geometry(M, buttons_y, bw, ROW);
            self.reject.set_geometry(M + bw + GAP, buttons_y, bw, ROW);
            self.accept_all
                .set_geometry(M + 2 * (bw + GAP), buttons_y, bw, ROW);
            let area = ((bottom - y) / 2).clamp(120, 320);
            let preview_h = area - 70 - GAP;
            let preview_y = buttons_y - GAP - preview_h;
            self.preview.set_geometry(M, preview_y, inner, preview_h);
            let list_y = preview_y - GAP - 70;
            self.proposals.set_geometry(M, list_y, inner, 70);
            bottom = list_y - GAP;
        }
        self.transcript
            .set_geometry(M, y, inner, (bottom - y).max(40));
    }

    fn relayout(&self) {
        let size = self.pane.root.size();
        if size.width > 0 && size.height > 0 {
            self.layout(size.width, size.height);
        }
    }

    fn log(&self, line: &str) {
        self.transcript.append_line(line);
        self.scroll_down();
    }

    /// Appends `piece` to the last line (streamed answer).
    fn append(&self, piece: &str) {
        let mut text = self.transcript.text();
        text.push_str(piece);
        self.transcript.set_text(&text);
        self.scroll_down();
    }

    fn scroll_down(&self) {
        let lines = self.transcript.text().lines().count() as i32;
        self.transcript.goto_line(lines.max(1));
    }

    /// Fills drop-downs, skills and buttons from the IDE's state.
    pub fn refresh(&self, ide: &Ide) {
        let settings = ide.settings.borrow();
        let names: Vec<String> = settings
            .ai
            .profiles
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let current = ide.ai_profile();
        let items: Vec<String> = {
            let state = self.state.borrow();
            settings
                .ai
                .profiles
                .iter()
                .map(|p| {
                    let mut item = if p.model.is_empty() {
                        // „Claude Code (Kommandozeile)“ statt doppeltem Namen.
                        let label = p.provider.label();
                        if label.starts_with(&p.name) {
                            label
                        } else {
                            format!("{} ({label})", p.name)
                        }
                    } else {
                        format!("{} – {}", p.name, p.model)
                    };
                    // Was die anderen KIs im Hintergrund tun.
                    if current.as_deref() != Some(p.name.as_str())
                        && let Some(chat) = state.chats.get(&p.name)
                    {
                        if !chat.decisions.is_empty() || !chat.mcp_waiting.is_empty() {
                            item.push_str(&tr!("ai.marker_waiting"));
                        } else if chat.busy {
                            item.push_str(&tr!("ai.marker_busy"));
                        }
                    }
                    item
                })
                .collect()
        };
        drop(settings);
        if self.profile.items() != items {
            self.profile.set_items(&items);
        }
        let index = current
            .as_deref()
            .and_then(|c| names.iter().position(|n| n == c))
            .map_or(-1, |i| i as i32);
        if self.profile.current_index() != index {
            self.profile.set_current_index(index);
        }
        self.state.borrow_mut().profile_names = names;
        let permission = ide.ai_permission();
        let pi = AiPermission::ALL
            .iter()
            .position(|p| *p == permission)
            .unwrap_or(1) as i32;
        if self.permission.current_index() != pi {
            self.permission.set_current_index(pi);
        }
        let state = self.state.borrow();
        let trusted = state.skills.skills().iter().filter(|s| s.trusted()).count();
        let own = state.skills.skills().len() - trusted;
        let pending = state.skills.pending().len();
        let mut text = tr!("ai.skills_trusted", count = trusted);
        if own > 0 {
            text.push_str(&tr!("ai.skills_own", count = own));
        }
        if pending > 0 {
            text.push_str(&tr!("ai.skills_pending", count = pending));
        }
        self.skills.set_text(&text);
        self.skills.widget().set_tool_tip(
            &state
                .skills
                .skills()
                .iter()
                .map(|s| match &s.origin {
                    SkillOrigin::Pack { version } => {
                        format!("{}: {} (Skill-Paket {version})", s.name, s.description)
                    }
                    _ => format!("{}: {}", s.name, s.description),
                })
                .collect::<Vec<_>>()
                .join("\n"),
        );
        self.approve_skills.widget().set_enabled(pending > 0);
        let busy = state.current().is_some_and(|c| c.busy);
        let deciding = !state.decisions().is_empty();
        drop(state);
        self.send
            .widget()
            .set_enabled(!busy && !deciding && index >= 0);
        self.cancel.widget().set_enabled(busy || deciding);
        if index < 0 {
            self.status.set_text(&tr!("ai.no_profile"));
        }
    }

    fn fill_proposals(&self) {
        let state = self.state.borrow();
        let items: Vec<String> = state
            .decisions()
            .iter()
            .map(|(p, d)| {
                let mark = match d {
                    None => "•",
                    Some(true) => "✓",
                    Some(false) => "✗",
                };
                format!("{mark} {}", p.summary)
            })
            .collect();
        let current = self.proposals.current_index();
        drop(state);
        self.proposals.set_items(&items);
        let next = if current >= 0 && (current as usize) < items.len() {
            current
        } else {
            0
        };
        self.proposals.set_current_index(next);
        self.show_preview(next);
        self.relayout();
    }

    fn show_preview(&self, index: i32) {
        let text = usize::try_from(index)
            .ok()
            .and_then(|i| {
                self.state
                    .borrow()
                    .decisions()
                    .get(i)
                    .map(|(p, _)| p.preview.clone())
            })
            .unwrap_or_default();
        self.preview.set_text(&text);
    }
}

/// Short form of a tool input for the transcript.
fn brief(tool: &str, input: &serde_json::Value) -> String {
    for key in ["path", "query", "form", "name", "filter", "tool"] {
        if let Some(v) = input[key].as_str() {
            return format!("{tool} {v}");
        }
    }
    tool.to_owned()
}

/// The project as the AI's tools see it in the IDE: the session plus the
/// open editors (unsaved text counts; written files are shown there).
struct IdeWorkspace<'a> {
    ide: &'a Ide,
    session: std::cell::RefMut<'a, Session>,
    written: Vec<(PathBuf, String)>,
    generation: Option<tdr_core::codegen::Generation>,
    model: bool,
}

impl Workspace for IdeWorkspace<'_> {
    fn document(&self) -> &tdr_designer::Document {
        self.session.document()
    }

    fn apply_command(&mut self, command: tdr_designer::Command) -> Result<String, String> {
        let result = Workspace::apply_command(&mut *self.session, command);
        self.model |= result.is_ok();
        result
    }

    fn save_and_generate(&mut self) -> Result<Vec<String>, String> {
        // Wie „Code erzeugen“: offene Editoren zuerst sichern.
        self.ide.code.save_all()?;
        let (generation, written) = self.session.write_code()?;
        self.generation = Some(generation);
        self.model = true;
        Ok(written)
    }

    fn read_text(&self, rel: &str) -> std::io::Result<String> {
        let root = self
            .root()
            .ok_or_else(|| std::io::Error::other(tr!("ai.unsaved_project")))?;
        let path = root.join(rel);
        match self.ide.code.text(&path) {
            Some(text) => Ok(text),
            None => std::fs::read_to_string(path),
        }
    }

    fn write_text(&mut self, rel: &str, text: &str) -> std::io::Result<()> {
        let root = self
            .root()
            .ok_or_else(|| std::io::Error::other(tr!("ai.unsaved_project")))?;
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, text)?;
        self.written.push((path, text.to_owned()));
        Ok(())
    }
}

impl Ide {
    /// Fenster → KI.
    pub fn show_ai(&self) {
        self.ai_prepare();
        self.ai_show_chat();
        self.show_window(window::AI);
        self.ai_window.input.widget().focus();
    }

    fn ai_project(&self) -> Option<PathBuf> {
        self.path.borrow().clone()
    }

    /// The profile the AI window uses: the project's, else the one chosen
    /// in the window (unsaved project), else the default, else the first.
    pub fn ai_profile(&self) -> Option<String> {
        let settings = self.settings.borrow();
        let project = self.ai_project();
        let exists = |n: &String| settings.ai.profile(n).is_some();
        project
            .as_deref()
            .and_then(|p| settings.ai.projects.get(p))
            .filter(|n| exists(n))
            .cloned()
            .or_else(|| self.ai_window.state.borrow().profile.clone().filter(exists))
            .or_else(|| settings.ai.default_profile.clone().filter(exists))
            .or_else(|| settings.ai.profiles.first().map(|p| p.name.clone()))
    }

    /// What the AI may do in the current project.
    pub fn ai_permission(&self) -> AiPermission {
        match self.ai_project() {
            Some(p) => self.settings.borrow().ai.permission_for(Some(&p)),
            None => self.ai_window.state.borrow().permission.unwrap_or_default(),
        }
    }

    /// Changes the settings and saves them (window choices).
    fn ai_store_settings(&self, change: impl FnOnce(&mut Settings, &Path)) -> bool {
        let Some(project) = self.ai_project() else {
            return false;
        };
        let mut settings = self.settings.borrow_mut();
        change(&mut settings, &project);
        if let Some(file) = &self.settings_file
            && let Err(e) = settings.save_to(file)
        {
            drop(settings);
            self.set_status(&e.detail);
        }
        true
    }

    /// Chooses the AI (drop-down); remembered for the project. The window
    /// shows the conversation of the chosen AI; the others go on.
    pub fn set_ai_profile(&self, name: &str) -> Result<(), String> {
        if self.settings.borrow().ai.profile(name).is_none() {
            return Err(format!("unbekanntes KI-Profil „{name}“"));
        }
        if self.ai_profile().as_deref() == Some(name) {
            return Ok(());
        }
        let stored = self.ai_store_settings(|s, p| {
            s.ai.projects.insert(p.to_path_buf(), name.to_owned());
        });
        if !stored {
            self.ai_window.state.borrow_mut().profile = Some(name.to_owned());
        }
        self.ai_show_chat();
        Ok(())
    }

    /// Sets what the AI may do in the project (drop-down); for every AI.
    pub fn set_ai_permission(&self, permission: AiPermission) {
        let stored = self.ai_store_settings(|s, p| {
            if permission == AiPermission::default() {
                s.ai.permissions.remove(p);
            } else {
                s.ai.permissions.insert(p.to_path_buf(), permission);
            }
        });
        if !stored {
            self.ai_window.state.borrow_mut().permission = Some(permission);
        }
        for chat in self.ai_window.state.borrow_mut().chats.values_mut() {
            if let Some(c) = chat.conversation.as_mut() {
                c.permission = permission;
            }
        }
        self.ai_window.refresh(self);
    }

    /// Problems with skills: a refused skill pack (always) and broken or
    /// shadowed project skills (once the AI window loaded them).
    pub(super) fn skill_problems(&self) -> Vec<crate::problems::Problem> {
        let state = self.ai_window.state.borrow();
        crate::ai::skills::installed_pack()
            .as_ref()
            .err()
            .into_iter()
            .chain(state.skills.issues())
            .map(|issue| crate::problems::Problem {
                code: Some(issue.code.to_owned()),
                file: issue.path.clone(),
                ..crate::problems::Problem::new(
                    crate::problems::ProblemSource::Ai,
                    crate::problems::ProblemSeverity::Warning,
                    &issue.detail,
                )
            })
            .collect()
    }

    /// Loads the skills for the current project and starts over when the
    /// project changed (the conversations are stored already; the new
    /// project's ones are loaded when shown).
    pub(super) fn ai_prepare(&self) {
        let project = self.ai_project();
        let changed = {
            let state = self.ai_window.state.borrow();
            !state.loaded || state.project != project
        };
        if !changed {
            return;
        }
        let project_dir = project.as_ref().and(self.session().project_dir());
        let mut skills = SkillTable::trusted();
        if let (Some(ptdr), Some(dir)) = (&project, &project_dir) {
            let approved = self.settings.borrow().ai.approved_skills(ptdr);
            skills.load_project(dir, &approved);
        }
        {
            let mut state = self.ai_window.state.borrow_mut();
            *state = AiState {
                skills,
                project,
                project_dir,
                loaded: true,
                profile: state.profile.take(),
                permission: state.permission.take(),
                ..AiState::default()
            };
        }
        self.ai_show_chat();
    }

    /// The conversations of the project on disk (saved projects only).
    fn ai_history(&self) -> Option<History> {
        self.ai_window
            .state
            .borrow()
            .project_dir
            .as_ref()
            .map(History::new)
    }

    /// Makes sure the conversation of `profile` is loaded (from the
    /// project, if stored there).
    fn ai_load_chat(&self, profile: &str) {
        if self.ai_window.state.borrow().chats.contains_key(profile) {
            return;
        }
        let mut chat = Chat::default();
        if let Some(history) = self.ai_history() {
            match history.load(profile) {
                Ok(Some(saved)) => {
                    // Eine Kommandozeile hält ihren Verlauf selbst (Sitzung).
                    if !self.ai_is_cli(profile) {
                        let mut conversation = Conversation::restore(
                            String::new(),
                            self.ai_permission(),
                            saved.messages.clone(),
                            saved.usage,
                        );
                        conversation.defer_runs = true;
                        chat.shown_events = conversation.events().len();
                        chat.conversation = Some(conversation);
                    }
                    chat.transcript = saved.transcript.clone();
                    chat.status = tr!("ai.resumed", date = history::format_time(saved.updated));
                    chat.saved = Some(saved);
                }
                Ok(None) => {}
                Err(e) => {
                    chat.unreadable = true;
                    chat.status = format!("{} ({})", e.detail, e.code);
                }
            }
        }
        self.ai_window
            .state
            .borrow_mut()
            .chats
            .insert(profile.to_owned(), chat);
    }

    /// Shows the conversation of the chosen AI in the window.
    fn ai_show_chat(&self) {
        let profile = self.ai_profile().or_else(|| {
            self.ai_window
                .state
                .borrow()
                .chats
                .contains_key(MCP_CHAT)
                .then(|| MCP_CHAT.to_owned())
        });
        if let Some(p) = &profile {
            self.ai_load_chat(p);
        }
        let (transcript, status) = {
            let mut state = self.ai_window.state.borrow_mut();
            state.visible = profile;
            state
                .current()
                .map(|c| (c.transcript.clone(), c.status.clone()))
                .unwrap_or_default()
        };
        self.ai_window.transcript.set_text(&transcript);
        self.ai_window.scroll_down();
        self.ai_window.status.set_text(&status);
        self.ai_window.fill_proposals();
        self.ai_window.refresh(self);
    }

    /// The conversation the window shows (an AI profile or [`MCP_CHAT`]).
    fn ai_visible(&self) -> Option<String> {
        self.ai_window.state.borrow().visible.clone()
    }

    fn ai_is_visible(&self, profile: &str) -> bool {
        self.ai_window.state.borrow().visible.as_deref() == Some(profile)
    }

    /// Runs `f` on the (loaded) conversation of `profile`.
    fn ai_chat<R>(&self, profile: &str, f: impl FnOnce(&mut Chat) -> R) -> R {
        self.ai_load_chat(profile);
        let mut state = self.ai_window.state.borrow_mut();
        f(state.chats.get_mut(profile).expect("loaded"))
    }

    /// A line in the transcript of `profile`.
    fn ai_log(&self, profile: &str, line: &str) {
        self.ai_chat(profile, |c| {
            if !c.transcript.is_empty() {
                c.transcript.push('\n');
            }
            c.transcript.push_str(line);
        });
        if self.ai_is_visible(profile) {
            self.ai_window.log(line);
        }
    }

    /// Appends `piece` to the last line of `profile`'s transcript.
    fn ai_append(&self, profile: &str, piece: &str) {
        self.ai_chat(profile, |c| c.transcript.push_str(piece));
        if self.ai_is_visible(profile) {
            self.ai_window.append(piece);
        }
    }

    fn ai_set_status(&self, profile: &str, text: &str) {
        self.ai_chat(profile, |c| c.status = text.to_owned());
        if self.ai_is_visible(profile) {
            self.ai_window.status.set_text(text);
        }
    }

    /// Stores the conversation of `profile` in the project (saved projects
    /// only; an unreadable file is never overwritten).
    fn ai_save(&self, profile: &str) {
        let Some(history) = self.ai_history() else {
            return;
        };
        let saved = self.ai_chat(profile, |c| {
            if c.unreadable {
                return None;
            }
            if c.conversation.is_none()
                && let Some(saved) = c.saved.as_mut()
                && saved.cli_session.is_some()
            {
                saved.transcript = c.transcript.clone();
                return Some(saved.clone());
            }
            let conversation = c.conversation.as_ref()?;
            let saved = c
                .saved
                .get_or_insert_with(|| SavedConversation::new(profile));
            if saved.title.is_empty()
                && let Some(first) = conversation
                    .history()
                    .iter()
                    .find(|m| m.role == ai::Role::User && !m.text().trim().is_empty())
            {
                saved.title = history::title_of(&first.text());
            }
            saved.messages = conversation.history().to_vec();
            saved.usage = conversation.usage();
            saved.transcript = c.transcript.clone();
            Some(saved.clone())
        });
        if let Some(saved) = saved
            && let Err(e) = history.save(&saved)
        {
            self.ai_set_status(profile, &format!("{} ({})", e.detail, e.code));
        }
    }

    /// Starts a new conversation with the chosen AI ("Neues Gespräch"); the
    /// old one goes into the project's archive.
    pub fn ai_new_conversation(&self) {
        let Some(profile) = self.ai_profile() else {
            return;
        };
        let unreadable = self.ai_chat(&profile, |c| c.unreadable);
        if !unreadable
            && let Some(history) = self.ai_history()
            && let Err(e) = history.archive(&profile)
        {
            self.ai_set_status(&profile, &format!("{} ({})", e.detail, e.code));
            return;
        }
        self.ai_window
            .state
            .borrow_mut()
            .chats
            .insert(profile, Chat::default());
        self.ai_show_chat();
    }

    /// Hands the conversation of the chosen AI over to `target`, which goes
    /// on with it (its own conversation goes into the archive) and becomes
    /// the chosen AI.
    pub fn ai_hand_over(&self, target: &str) -> Result<(), String> {
        let source = self.ai_profile().ok_or_else(|| tr!("ai.no_profile"))?;
        if source == target {
            return Ok(());
        }
        if self.settings.borrow().ai.profile(target).is_none() {
            return Err(format!("unbekanntes KI-Profil „{target}“"));
        }
        let (messages, transcript) = self.ai_chat(&source, |c| {
            if !c.idle() {
                return Err(tr!("ai.busy"));
            }
            match c.conversation.as_ref() {
                Some(conversation) => Ok((conversation.history().to_vec(), c.transcript.clone())),
                // Kommandozeile: ihr Verlauf liegt bei ihr, übergeben wird der Fenstertext.
                None if !c.transcript.trim().is_empty() => Ok((
                    vec![
                        ai::Message::user(handed_context(&source, &c.transcript)),
                        ai::Message::assistant("Understood – I go on from there."),
                    ],
                    c.transcript.clone(),
                )),
                None => Err(tr!("ai.no_conversation")),
            }
        })?;
        if !self.ai_chat(target, |c| c.idle()) {
            return Err(tr!("ai.busy"));
        }
        if let Some(history) = self.ai_history() {
            history
                .archive(target)
                .map_err(|e| format!("{} ({})", e.detail, e.code))?;
        }
        let mut conversation = Conversation::restore(
            String::new(),
            self.ai_permission(),
            messages,
            ai::Usage::default(),
        );
        conversation.defer_runs = true;
        let mut saved = SavedConversation::new(target);
        saved.title = self
            .ai_chat(&source, |c| c.saved.as_ref().map(|s| s.title.clone()))
            .unwrap_or_default();
        let note = tr!("ai.handed_over", from = source.as_str());
        let cli = self.ai_is_cli(target);
        let handed = cli.then(|| {
            conversation
                .history()
                .iter()
                .map(|m| match m.role {
                    ai::Role::User => format!("Developer: {}", m.text()),
                    ai::Role::Assistant => format!("Assistant: {}", m.text()),
                })
                .filter(|l| !l.trim_end().ends_with(':'))
                .collect::<Vec<_>>()
                .join("\n\n")
        });
        let chat = Chat {
            shown_events: conversation.events().len(),
            handed_context: handed.map(|t| handed_context(&source, &t)),
            conversation: (!cli).then_some(conversation),
            saved: Some(saved),
            transcript: if transcript.is_empty() {
                note.clone()
            } else {
                format!("{transcript}\n{note}")
            },
            ..Chat::default()
        };
        self.ai_window
            .state
            .borrow_mut()
            .chats
            .insert(target.to_owned(), chat);
        self.ai_save(target);
        self.set_ai_profile(target)
    }

    /// The earlier conversations of the chosen AI, newest first.
    pub fn ai_archived(&self) -> Vec<Archived> {
        match (self.ai_history(), self.ai_profile()) {
            (Some(history), Some(profile)) => history.archived(&profile),
            _ => Vec::new(),
        }
    }

    /// Brings back an earlier conversation of the chosen AI; the running
    /// one goes into the archive.
    pub fn ai_restore(&self, path: &Path) -> Result<(), String> {
        let profile = self.ai_profile().ok_or_else(|| tr!("ai.no_profile"))?;
        let history = self.ai_history().ok_or_else(|| tr!("ai.unsaved_project"))?;
        if !self.ai_chat(&profile, |c| c.idle()) {
            return Err(tr!("ai.busy"));
        }
        history
            .restore(&profile, path)
            .map_err(|e| format!("{} ({})", e.detail, e.code))?;
        self.ai_window.state.borrow_mut().chats.remove(&profile);
        self.ai_show_chat();
        Ok(())
    }

    /// "Gespräch ▾": new conversation, hand over, earlier conversations.
    fn ai_conversation_menu(&self) {
        let current = self.ai_profile();
        let others: Vec<String> = self
            .settings
            .borrow()
            .ai
            .profiles
            .iter()
            .map(|p| p.name.clone())
            .filter(|n| Some(n) != current.as_ref())
            .collect();
        let archived = self.ai_archived();
        let mut hand_over = Menu::new();
        if others.is_empty() {
            hand_over = hand_over.disabled_item("ai.none", &tr!("ai.no_other_ai"));
        }
        for (i, name) in others.iter().enumerate() {
            hand_over = hand_over.item(&format!("ai.hand_over:{i}"), name, None);
        }
        let mut earlier = Menu::new();
        if archived.is_empty() {
            earlier = earlier.disabled_item("ai.none", &tr!("ai.no_earlier"));
        }
        for (i, a) in archived.iter().enumerate() {
            let title = if a.title.is_empty() {
                tr!("ai.untitled")
            } else {
                a.title.clone()
            };
            earlier = earlier.item(
                &format!("ai.restore:{i}"),
                &format!("{} – {title}", history::format_time(a.updated)),
                None,
            );
        }
        let compactable = current.as_deref().is_some_and(|p| {
            self.ai_chat(p, |c| {
                c.idle()
                    && c.conversation
                        .as_ref()
                        .is_some_and(|c| c.compaction(1).is_some())
            })
        });
        let menu = Menu::new()
            .item("ai.new", &tr!("menu.ai.new"), None)
            .submenu(&tr!("ai.hand_over"), hand_over)
            .submenu(&tr!("ai.earlier"), earlier)
            .separator();
        let menu = if compactable {
            menu.item("ai.compact", &tr!("menu.ai.compact"), None)
        } else {
            menu.disabled_item("ai.compact", &tr!("menu.ai.compact"))
        };
        let menu = if current.as_deref().is_some_and(|p| self.ai_is_cli(p)) {
            menu.item("ai.login", &tr!("menu.ai.login"), None)
        } else {
            menu
        };
        {
            let mut state = self.ai_window.state.borrow_mut();
            state.archived = archived;
            state.hand_over = others;
        }
        let button = self.ai_window.new_chat.widget();
        button.popup_menu(&menu, 0, button.size().height);
    }

    /// Sends a message to the chosen AI (in the background).
    pub fn ai_send(&self, text: &str) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(tr!("ai.empty_message"));
        }
        self.ai_prepare();
        let profile = self.ai_profile().ok_or_else(|| tr!("ai.no_profile"))?;
        self.ai_chat(&profile, |c| {
            if c.busy {
                return Err(tr!("ai.busy"));
            }
            if !c.decisions.is_empty() {
                return Err(tr!("ai.decide_first"));
            }
            Ok(())
        })?;
        if self.ai_is_acp(&profile) {
            return self.ai_acp_send(&profile, text);
        }
        if self.ai_is_cli(&profile) {
            return self.ai_cli_send(&profile, text);
        }
        let client = self.ai_client_for(&profile)?;
        let permission = self.ai_permission();
        self.ai_chat(&profile, |c| {
            let conversation = c.conversation.get_or_insert_with(|| {
                let mut c = Conversation::new(String::new(), permission);
                c.defer_runs = true;
                c
            });
            conversation.permission = permission;
            conversation.say(text);
        });
        if let Some(warning) = client.warning() {
            self.ai_log(
                &profile,
                &format!("Fehler: {} ({})", warning.detail, warning.code),
            );
        }
        self.ai_log(&profile, &format!("Du: {text}"));
        self.ai_window.input.set_text("");
        self.ai_log_events(&profile);
        self.ai_save(&profile);
        // Wird der Kontext knapp, erst die älteren Runden zusammenfassen.
        let limit = self
            .settings
            .borrow()
            .ai
            .profile(&profile)
            .map_or(u32::MAX, AiProfile::context_limit);
        let needs = self.ai_chat(&profile, |c| {
            c.conversation
                .as_ref()
                .is_some_and(|c| c.needs_compaction(limit))
        });
        if needs && self.ai_compact(&profile, 2, true) {
            return Ok(());
        }
        self.ai_request(&profile, client);
        Ok(())
    }

    /// Summarises the older part of the conversation of `profile` (all but
    /// the last `keep` messages of the developer) in the background; with
    /// `then_request` the waiting request goes out afterwards. `false` when
    /// there is nothing to summarise.
    fn ai_compact(&self, profile: &str, keep: usize, then_request: bool) -> bool {
        let Some(sender) = self.ai_results.borrow().clone() else {
            return false;
        };
        let Ok(client) = self.ai_client_for(profile) else {
            return false;
        };
        let Some((compaction, generation)) = self.ai_chat(profile, |c| {
            if c.busy {
                return None;
            }
            let compaction = c.conversation.as_ref()?.compaction(keep)?;
            c.busy = true;
            c.generation += 1;
            Some((compaction, c.generation))
        }) else {
            return false;
        };
        self.ai_set_status(
            profile,
            &tr!("ai.compacting", messages = compaction.messages()),
        );
        self.ai_window.refresh(self);
        let profile = profile.to_owned();
        std::thread::spawn(move || {
            let result = client.chat(&compaction.request);
            sender.send(AiDone::Summary(
                profile,
                generation,
                Box::new(compaction),
                then_request,
                result,
            ));
        });
        true
    }

    /// "Jetzt zusammenfassen" (menu "Gespräch ▾").
    pub fn ai_compact_now(&self) -> Result<(), String> {
        let profile = self.ai_profile().ok_or_else(|| tr!("ai.no_profile"))?;
        if !self.ai_chat(&profile, |c| c.idle()) {
            return Err(tr!("ai.busy"));
        }
        if self.ai_compact(&profile, 1, false) {
            Ok(())
        } else {
            Err(tr!("ai.nothing_to_compact"))
        }
    }

    fn ai_client_for(&self, name: &str) -> Result<Client, String> {
        let settings = self.settings.borrow();
        Client::from_settings(&settings, name, self.secrets.borrow().as_ref())
            .map_err(|e| format!("{} ({})", e.detail, e.code))
    }

    /// Sends the conversation's next request in a worker thread.
    fn ai_request(&self, profile: &str, client: Client) {
        let Some(sender) = self.ai_results.borrow().clone() else {
            return;
        };
        let permission = self.ai_permission();
        let system = {
            let session = self.session();
            let state = self.ai_window.state.borrow();
            ai::system_prompt(&*session, permission, &state.skills)
        };
        let skills = self.ai_window.state.borrow().skills.clone();
        let Some((request, generation)) = self.ai_chat(profile, |c| {
            let conversation = c.conversation.as_mut()?;
            conversation.set_system(system);
            let request = conversation.request(&skills);
            c.busy = true;
            c.streamed.clear();
            c.generation += 1;
            Some((request, c.generation))
        }) else {
            return;
        };
        self.ai_set_status(profile, &format!("{} denkt …", client.model()));
        self.ai_window.refresh(self);
        let profile = profile.to_owned();
        std::thread::spawn(move || {
            // Text höchstens alle 80 ms ans Fenster, damit es flüssig bleibt.
            let mut pending = String::new();
            let mut last = std::time::Instant::now();
            let result = client.chat_stream(&request, &mut |piece| {
                pending.push_str(piece);
                if last.elapsed() >= STREAM_INTERVAL {
                    sender.send(AiDone::Text(
                        profile.clone(),
                        generation,
                        std::mem::take(&mut pending),
                    ));
                    last = std::time::Instant::now();
                }
            });
            if !pending.is_empty() {
                sender.send(AiDone::Text(profile.clone(), generation, pending));
            }
            sender.send(AiDone::Chat(profile, generation, result));
        });
    }

    /// Is `generation` still the running request of `profile`?
    fn ai_current_request(&self, profile: &str, generation: u64) -> bool {
        self.ai_window
            .state
            .borrow()
            .chats
            .get(profile)
            .is_some_and(|c| c.generation == generation)
    }

    /// Background work finished.
    pub(super) fn ai_done(&self, done: AiDone) {
        match done {
            AiDone::Text(profile, generation, piece) => {
                if !self.ai_current_request(&profile, generation) {
                    return;
                }
                let first = self.ai_chat(&profile, |c| {
                    // Leerraum am Anfang erst zeigen, wenn Text folgt.
                    let first = c.streamed.trim().is_empty();
                    c.streamed.push_str(&piece);
                    if c.streamed.trim().is_empty() {
                        return None;
                    }
                    Some(first.then(|| c.streamed.trim_start().to_owned()))
                });
                match first {
                    None => {}
                    Some(Some(text)) => self.ai_log(&profile, &format!("KI: {text}")),
                    Some(None) => self.ai_append(&profile, &piece),
                }
            }
            AiDone::Chat(profile, generation, result) => {
                if !self.ai_current_request(&profile, generation) {
                    return;
                }
                let streamed = self.ai_chat(&profile, |c| {
                    c.busy = false;
                    let streamed = !std::mem::take(&mut c.streamed).trim().is_empty();
                    if streamed {
                        let trimmed = c.transcript.trim_end().len();
                        c.transcript.truncate(trimmed);
                    }
                    streamed
                });
                if streamed && self.ai_is_visible(&profile) {
                    let text = self.ai_window.transcript.text();
                    if text.trim_end().len() != text.len() {
                        self.ai_window.transcript.set_text(text.trim_end());
                    }
                }
                match result {
                    Ok(response) => {
                        let text = response.text();
                        if !streamed && !text.trim().is_empty() {
                            self.ai_log(&profile, &format!("KI: {}", text.trim()));
                        }
                        let turn = self.ai_with_workspace(&profile, |c, ws, skills| {
                            c.receive(response, ws, skills)
                                .map_err(|e| format!("{} ({})", e.detail, e.code))
                        });
                        self.ai_turn(&profile, turn);
                    }
                    Err(e) => {
                        self.ai_log(&profile, &format!("Fehler: {} ({})", e.detail, e.code));
                        self.ai_set_status(&profile, "");
                        self.ai_save(&profile);
                        self.ai_window.refresh(self);
                    }
                }
            }
            AiDone::Run(profile, generation, call_id, result) => {
                if !self.ai_current_request(&profile, generation) {
                    return;
                }
                self.ai_chat(&profile, |c| c.busy = false);
                let turn =
                    self.ai_with_workspace(&profile, |c, _, _| Ok(c.finished(&call_id, result)));
                self.ai_turn(&profile, turn);
            }
            AiDone::Summary(profile, generation, compaction, then_request, result) => {
                if !self.ai_current_request(&profile, generation) {
                    return;
                }
                let applied = self.ai_chat(&profile, |c| {
                    c.busy = false;
                    let conversation = c
                        .conversation
                        .as_mut()
                        .ok_or_else(|| tr!("ai.no_conversation"))?;
                    let answer = result.map_err(|e| format!("{} ({})", e.detail, e.code))?;
                    conversation
                        .compact(&compaction, &answer)
                        .map_err(|e| format!("{} ({})", e.detail, e.code))
                });
                match applied {
                    Ok(()) => {
                        self.ai_log_events(&profile);
                        self.ai_set_status(&profile, "");
                    }
                    Err(e) => self.ai_log(&profile, &format!("Fehler: {e}")),
                }
                self.ai_save(&profile);
                if then_request {
                    match self.ai_client_for(&profile) {
                        Ok(client) => self.ai_request(&profile, client),
                        Err(e) => self.ai_log(&profile, &format!("Fehler: {e}")),
                    }
                }
                self.ai_window.refresh(self);
            }
            AiDone::Cli(profile, generation, event) => {
                if self.ai_current_request(&profile, generation) {
                    self.ai_cli_event(&profile, event);
                }
            }
            AiDone::CliEnd(profile, generation, result) => {
                if !self.ai_current_request(&profile, generation) {
                    return;
                }
                self.ai_chat(&profile, |c| {
                    c.busy = false;
                    c.cli_child = None;
                });
                if let Err(e) = result {
                    self.ai_log(&profile, &format!("Fehler: {} ({})", e.detail, e.code));
                    if e.code == ai::codes::CLI_NOT_LOGGED_IN {
                        // Gleich anmelden; die Nachricht kommt zurück in die Eingabe.
                        let last = self.ai_chat(&profile, |c| c.last_prompt.clone());
                        if let Some(text) = last
                            && self.ai_is_visible(&profile)
                            && self.ai_window.input.text().trim().is_empty()
                        {
                            self.ai_window.input.set_text(&text);
                        }
                        if !self.ai_is_acp(&profile) {
                            let program = self
                                .settings
                                .borrow()
                                .ai
                                .profile(&profile)
                                .map(ai::cli::program);
                            if let Some(program) = program {
                                self.ai_start_login(&profile, &ai::cli::login_command(&program));
                            }
                        } else if self.ai_chat(&profile, |c| c.login_command.is_none()) {
                            self.ai_set_status(&profile, &tr!("ai.cli_login_needed"));
                        }
                    } else {
                        self.ai_set_status(&profile, "");
                    }
                }
                self.ai_save(&profile);
                self.ai_window.refresh(self);
            }
            AiDone::CliLogin(profile, command) => {
                self.ai_chat(&profile, |c| c.login_command = Some(command.clone()));
                self.ai_start_login(&profile, &command);
            }
            AiDone::Models(request, result) => self.settings_models_done(request, result),
        }
    }

    /// Is `profile` an ACP agent?
    fn ai_is_acp(&self, profile: &str) -> bool {
        self.settings
            .borrow()
            .ai
            .profile(profile)
            .is_some_and(|p| p.provider == crate::settings::AiProvider::Acp)
    }

    /// Sends a message to an ACP agent: starts it once (it stays for the
    /// next messages), opens or loads its session in the project folder with
    /// Freya TDE's MCP server and streams its answer.
    fn ai_acp_send(&self, profile: &str, text: &str) -> Result<(), String> {
        let Some(sender) = self.ai_results.borrow().clone() else {
            return Err(tr!("ai.no_conversation"));
        };
        let dir = self
            .ai_window
            .state
            .borrow()
            .project_dir
            .clone()
            .ok_or_else(|| tr!("ai.cli_save_first"))?;
        let Some(settings_profile) = self.settings.borrow().ai.profile(profile).cloned() else {
            return Err(tr!("ai.no_profile"));
        };
        let (program, args) = settings_profile
            .endpoint
            .as_deref()
            .and_then(ai::acp::parse_command)
            .ok_or_else(|| tr!("ai.acp_no_command"))?;
        let helper = std::env::current_exe().map_err(|e| e.to_string())?;
        let servers = ai::acp::freya_mcp_server(
            &helper,
            self.mcp_server()
                .map(|s| s.env_value(Some(profile)))
                .as_deref(),
        );
        let (resume, prompt, generation, slot) = self.ai_chat(profile, |c| {
            let saved = c
                .saved
                .get_or_insert_with(|| SavedConversation::new(profile));
            if saved.title.is_empty() {
                saved.title = history::title_of(text);
            }
            let prompt = match c.handed_context.take() {
                Some(context) => format!("{context}\n\n{text}"),
                None => text.to_owned(),
            };
            c.busy = true;
            c.generation += 1;
            c.streamed.clear();
            c.last_prompt = Some(text.to_owned());
            (
                saved.cli_session.clone(),
                prompt,
                c.generation,
                c.acp.clone(),
            )
        });
        self.ai_log(profile, &format!("Du: {text}"));
        self.ai_window.input.set_text("");
        self.ai_set_status(profile, &tr!("ai.cli_running", program = program.display()));
        self.ai_window.refresh(self);
        let profile = profile.to_owned();
        std::thread::spawn(move || {
            let result = run_acp(
                &program, &args, &dir, servers, resume, &prompt, generation, &slot, &sender,
                &profile,
            );
            sender.send(AiDone::CliEnd(profile, generation, result));
        });
        Ok(())
    }

    /// Is `profile` an AI command line tool (Claude Code)?
    fn ai_is_cli(&self, profile: &str) -> bool {
        self.settings
            .borrow()
            .ai
            .profile(profile)
            .is_some_and(|p| p.provider.is_cli())
    }

    /// Sends a message to an AI command line tool: checks the login, runs
    /// it in print mode (session continued) and reads its events in the
    /// background. Its tool calls come back over MCP.
    fn ai_cli_send(&self, profile: &str, text: &str) -> Result<(), String> {
        let Some(sender) = self.ai_results.borrow().clone() else {
            return Err(tr!("ai.no_conversation"));
        };
        let dir = self
            .ai_window
            .state
            .borrow()
            .project_dir
            .clone()
            .ok_or_else(|| tr!("ai.cli_save_first"))?;
        let Some(settings_profile) = self.settings.borrow().ai.profile(profile).cloned() else {
            return Err(tr!("ai.no_profile"));
        };
        let program = ai::cli::program(&settings_profile);
        let helper = std::env::current_exe().map_err(|e| e.to_string())?;
        let mcp_env = self.mcp_server().map(|s| s.env_value(Some(profile)));
        let (session, prompt, generation, child_slot) = self.ai_chat(profile, |c| {
            let saved = c
                .saved
                .get_or_insert_with(|| SavedConversation::new(profile));
            if saved.title.is_empty() {
                saved.title = history::title_of(text);
            }
            let prompt = match c.handed_context.take() {
                Some(context) => format!("{context}\n\n{text}"),
                None => text.to_owned(),
            };
            c.busy = true;
            c.generation += 1;
            c.last_prompt = Some(text.to_owned());
            let slot = Arc::new(Mutex::new(None));
            c.cli_child = Some(slot.clone());
            (saved.cli_session.clone(), prompt, c.generation, slot)
        });
        self.ai_log(profile, &format!("Du: {text}"));
        self.ai_window.input.set_text("");
        self.ai_set_status(profile, &tr!("ai.cli_running", program = program.display()));
        self.ai_window.refresh(self);
        let request = ai::cli::CliRequest {
            program: program.clone(),
            dir,
            session,
            model: settings_profile.model.clone(),
            mcp_helper: helper,
            mcp_env,
        };
        let profile = profile.to_owned();
        std::thread::spawn(move || {
            let result = run_cli(&request, &prompt, &child_slot, &mut |event| {
                sender.send(AiDone::Cli(profile.clone(), generation, event));
            });
            sender.send(AiDone::CliEnd(profile, generation, result));
        });
        Ok(())
    }

    /// Shows what the command line tool reported.
    fn ai_cli_event(&self, profile: &str, event: ai::cli::CliEvent) {
        use ai::cli::CliEvent;
        match event {
            CliEvent::Session(id) => {
                let changed = self.ai_chat(profile, |c| {
                    let saved = c
                        .saved
                        .get_or_insert_with(|| SavedConversation::new(profile));
                    let changed = saved.cli_session.as_deref() != Some(id.as_str());
                    saved.cli_session = Some(id);
                    changed
                });
                if changed {
                    self.ai_save(profile);
                }
            }
            CliEvent::Text(text) => self.ai_log(profile, &format!("KI: {}", text.trim())),
            CliEvent::Chunk(piece) => {
                let first = self.ai_chat(profile, |c| {
                    let first = c.streamed.trim().is_empty();
                    c.streamed.push_str(&piece);
                    if c.streamed.trim().is_empty() {
                        return None;
                    }
                    Some(first.then(|| c.streamed.trim_start().to_owned()))
                });
                match first {
                    None => {}
                    Some(Some(text)) => self.ai_log(profile, &format!("KI: {text}")),
                    Some(None) => self.ai_append(profile, &piece),
                }
            }
            CliEvent::Refused(title) => {
                self.ai_chat(profile, |c| c.streamed.clear());
                self.ai_log(profile, &format!("  ✗ {title}: {}", tr!("ai.acp_refused")));
            }
            // Freyas eigene Werkzeuge meldet der MCP-Server selbst.
            CliEvent::Tool { name, input } if !name.starts_with(ai::cli::FREYA_TOOLS) => {
                self.ai_chat(profile, |c| c.streamed.clear());
                self.ai_log(profile, &format!("  · {}", brief(&name, &input)));
            }
            CliEvent::Tool { .. } => {}
            CliEvent::Result {
                text,
                is_error,
                input_tokens,
                output_tokens,
            } => {
                self.ai_chat(profile, |c| c.streamed.clear());
                if is_error {
                    self.ai_log(profile, &format!("Fehler: {}", text.trim()));
                    self.ai_set_status(profile, "");
                } else {
                    self.ai_set_status(
                        profile,
                        &tr!("ai.done", input = input_tokens, output = output_tokens),
                    );
                }
                self.ai_save(profile);
            }
        }
    }

    /// "Gespräch ▾ → Anmelden": the command line tool logs in in a
    /// terminal of Freya TDE (it opens the browser; Freya TDE stores
    /// nothing).
    pub fn ai_cli_login(&self) {
        let Some(profile) = self.ai_profile() else {
            return;
        };
        let Some(p) = self.settings.borrow().ai.profile(&profile).cloned() else {
            return;
        };
        let command = if p.provider == crate::settings::AiProvider::Acp {
            // Wie der Agent sich anmeldet, sagt er selbst (bekannt nach dem
            // ersten Versuch); sonst das Programm im Terminal.
            self.ai_chat(&profile, |c| c.login_command.clone())
                .or_else(|| {
                    p.endpoint
                        .as_deref()
                        .and_then(ai::acp::parse_command)
                        .map(|(program, _)| ai::acp::terminal_login(&program, &[], &[]))
                })
                .unwrap_or_default()
        } else {
            ai::cli::login_command(&ai::cli::program(&p))
        };
        self.ai_start_login(&profile, &command);
    }

    /// Runs a login command line in a new terminal of Freya TDE.
    fn ai_start_login(&self, profile: &str, command: &str) {
        if command.trim().is_empty() {
            return;
        }
        self.ai_log(profile, &format!("  ▶ {command}"));
        self.new_terminal();
        if let Some(view) = self.panel.terminals.active()
            && let Some(terminal) = view.terminal().as_ref()
        {
            terminal.write_text(&format!("{command}\r"));
        }
        self.ai_set_status(profile, &tr!("ai.cli_login_started"));
    }

    /// Runs `f` with the conversation of `profile` and the IDE's workspace,
    /// then shows what changed (designer, editors, generated code).
    fn ai_with_workspace(
        &self,
        profile: &str,
        f: impl FnOnce(&mut Conversation, &mut dyn Workspace, &SkillTable) -> Result<Turn, String>,
    ) -> Result<Turn, String> {
        self.ai_load_chat(profile);
        let mut guard = self.ai_window.state.borrow_mut();
        let state = &mut *guard;
        let Some(conversation) = state
            .chats
            .get_mut(profile)
            .and_then(|c| c.conversation.as_mut())
        else {
            return Err(tr!("ai.no_conversation"));
        };
        let skills = &state.skills;
        // Der Zustand bleibt geliehen, solange das Gespräch arbeitet.
        let (turn, ws) = {
            let mut ws = IdeWorkspace {
                ide: self,
                session: self.session.borrow_mut(),
                written: Vec::new(),
                generation: None,
                model: false,
            };
            let turn = f(conversation, &mut ws, skills);
            (turn, ws)
        };
        drop(guard);
        self.ide_workspace_done(ws);
        turn
    }

    /// Runs `f` with the IDE's workspace (tools without a conversation:
    /// MCP), then shows what changed.
    fn ide_workspace<R>(&self, f: impl FnOnce(&mut dyn Workspace) -> R) -> R {
        let mut ws = IdeWorkspace {
            ide: self,
            session: self.session.borrow_mut(),
            written: Vec::new(),
            generation: None,
            model: false,
        };
        let result = f(&mut ws);
        self.ide_workspace_done(ws);
        result
    }

    /// Shows what the tools changed (designer, editors, generated code).
    fn ide_workspace_done(&self, ws: IdeWorkspace<'_>) {
        let IdeWorkspace {
            written,
            generation,
            model,
            session,
            ..
        } = ws;
        drop(session);
        for (path, text) in &written {
            self.code.written(self, path, text);
        }
        if let Some(generation) = &generation {
            self.ensure_lsp();
            for (path, text) in self.code.reload_from_disk() {
                self.lsp_changed(&path, &text);
                self.lsp_saved(&[path]);
            }
            self.set_codegen_problems(generation);
        }
        if model || !written.is_empty() {
            self.refresh(Changes {
                model: true,
                selection: model,
            });
        }
    }

    /// A request of an AI command line tool over MCP ([`crate::mcp`]):
    /// the same tools, permissions and previews as the AI window. Reading
    /// runs at once; changes wait for approval in the conversation of the
    /// AI that started the tool (else the one shown).
    pub(super) fn mcp_request(&self, request: McpRequest) {
        match request {
            McpRequest::List { reply, .. } => {
                let _ = reply.send(ai::tools::specs(self.ai_permission()));
            }
            McpRequest::Call {
                caller,
                name,
                input,
                reply,
            } => self.mcp_call(&caller, &name, &input, reply),
        }
    }

    /// The conversation an MCP caller belongs to.
    fn mcp_chat(&self, caller: &Caller) -> String {
        let known = |p: &String| self.settings.borrow().ai.profile(p).is_some();
        caller
            .profile
            .clone()
            .filter(known)
            .or_else(|| self.ai_profile())
            .unwrap_or_else(|| MCP_CHAT.to_owned())
    }

    fn mcp_call(
        &self,
        caller: &Caller,
        name: &str,
        input: &serde_json::Value,
        reply: std::sync::mpsc::Sender<Result<String, String>>,
    ) {
        self.ai_prepare();
        let chat = self.mcp_chat(caller);
        let client = if caller.client.is_empty() {
            "MCP".to_owned()
        } else {
            caller.client.clone()
        };
        let Some(access) = ai::tools::access(name) else {
            self.ai_log(&chat, &format!("  ✗ [{client}] {name}: unknown tool"));
            let _ = reply.send(Err(format!("unknown tool `{name}`")));
            return;
        };
        if access == ai::Access::Read {
            let result = self.ide_workspace(|ws| ai::tools::read(ws, name, input));
            self.ai_log(
                &chat,
                &format!(
                    "  · [{client}] {}{}",
                    brief(name, input),
                    if result.is_ok() { "" } else { " (Fehler)" }
                ),
            );
            let _ = reply.send(result);
            self.mcp_shown(&chat);
            return;
        }
        let permission = self.ai_permission();
        if !access.offered(permission) {
            self.ai_log(&chat, &format!("  ✗ [{client}] {name}: read only"));
            let _ = reply.send(Err(
                "In this project the AI may only read; propose changes as text.".into(),
            ));
            self.mcp_shown(&chat);
            return;
        }
        let id = format!("mcp-{}", self.mcp_calls.get() + 1);
        self.mcp_calls.set(self.mcp_calls.get() + 1);
        let proposal = match self.ide_workspace(|ws| ai::tools::plan(ws, &id, name, input)) {
            Ok(p) => p,
            Err(e) => {
                self.ai_log(&chat, &format!("  ✗ [{client}] {name}: {e}"));
                let _ = reply.send(Err(e));
                self.mcp_shown(&chat);
                return;
            }
        };
        let waiting = McpWaiting {
            proposal,
            client,
            reply,
        };
        if permission == AiPermission::Autonomous {
            self.mcp_decided(&chat, waiting, true);
            self.mcp_shown(&chat);
            return;
        }
        self.ai_log(
            &chat,
            &format!("  ? [{}] {}", waiting.client, waiting.proposal.summary),
        );
        self.ai_chat(&chat, |c| c.mcp_waiting.push(waiting));
        self.ai_set_status(&chat, &tr!("ai.check_proposals"));
        if self.ai_visible().is_none() || self.ai_is_visible(&chat) {
            self.ai_show_chat();
            self.show_ai_window_only();
        }
        self.ai_window.refresh(self);
    }

    /// Shows the MCP conversation once it exists (no AI profile set up).
    fn mcp_shown(&self, chat: &str) {
        if chat == MCP_CHAT && self.ai_visible().is_none() {
            self.ai_show_chat();
        }
        self.ai_window.refresh(self);
    }

    /// Applies or rejects a change asked for over MCP and answers.
    fn mcp_decided(&self, chat: &str, waiting: McpWaiting, approve: bool) {
        let McpWaiting {
            proposal,
            client,
            reply,
        } = waiting;
        if !approve {
            self.ai_log(
                chat,
                &format!("  ✗ [{client}] abgelehnt: {}", proposal.summary),
            );
            let _ = reply.send(Err("Rejected by the developer.".into()));
            return;
        }
        if let ai::Action::Cargo { tool } = &proposal.action {
            // cargo im Hintergrund; die Antwort geht direkt an den Aufrufer.
            let (Some(dir), tool) = (self.session().project_dir(), *tool) else {
                let _ = reply.send(Err(tr!("ai.unsaved_project")));
                return;
            };
            let generation = self.session().generation();
            self.ai_log(chat, &format!("  ▶ [{client}] {}", proposal.summary));
            std::thread::spawn(move || {
                let result = crate::tools::run(tool, &dir, generation.as_ref(), &[])
                    .map(|report| ai::tools::cargo_summary(tool, &report))
                    .map_err(|e| e.to_string());
                let _ = reply.send(result);
            });
            return;
        }
        let result = self.ide_workspace(|ws| ai::tools::apply(ws, &proposal));
        self.ai_log(
            chat,
            &match &result {
                Ok(_) => format!("  ✓ [{client}] {}", proposal.summary),
                Err(e) => format!("  ✗ [{client}] {}: {e}", proposal.summary),
            },
        );
        let _ = reply.send(result);
    }

    /// Writes new events of the conversation of `profile` into its
    /// transcript.
    fn ai_log_events(&self, profile: &str) {
        let lines: Vec<String> = self.ai_chat(profile, |c| {
            let Some(conversation) = c.conversation.as_ref() else {
                return Vec::new();
            };
            let events = conversation.events();
            let start = c.shown_events.min(events.len());
            let lines = events[start..]
                .iter()
                .map(|e| match e {
                    Event::Read { tool, input, ok } => {
                        format!(
                            "  · {}{}",
                            brief(tool, input),
                            if *ok { "" } else { " (Fehler)" }
                        )
                    }
                    Event::Proposed { proposal } => format!("  ? {}", proposal.summary),
                    Event::Applied {
                        proposal, result, ..
                    } => match result {
                        Ok(_) => format!("  ✓ {}", proposal.summary),
                        Err(e) => format!("  ✗ {}: {e}", proposal.summary),
                    },
                    Event::Rejected { proposal } => format!("  ✗ abgelehnt: {}", proposal.summary),
                    Event::Refused { tool, reason } => format!("  ✗ {tool}: {reason}"),
                    Event::Compacted { messages } => {
                        format!("— {} —", tr!("ai.compacted", messages = *messages))
                    }
                })
                .collect();
            c.shown_events = events.len();
            lines
        });
        for line in lines {
            self.ai_log(profile, &line);
        }
    }

    /// Goes on after a turn of the conversation of `profile`.
    fn ai_turn(&self, profile: &str, turn: Result<Turn, String>) {
        self.ai_log_events(profile);
        match turn {
            Err(e) => {
                self.ai_log(profile, &format!("Fehler: {e}"));
                self.ai_set_status(profile, "");
            }
            Ok(Turn::Continue) => match self.ai_client_for(profile) {
                Ok(client) => self.ai_request(profile, client),
                Err(e) => self.ai_log(profile, &format!("Fehler: {e}")),
            },
            Ok(Turn::Approve { proposals }) => {
                self.ai_chat(profile, |c| {
                    c.decisions = proposals.into_iter().map(|p| (p, None)).collect();
                });
                self.ai_set_status(profile, &tr!("ai.check_proposals"));
                if self.ai_is_visible(profile) {
                    self.ai_window.fill_proposals();
                    self.show_ai_window_only();
                }
            }
            Ok(Turn::Run { proposals }) => self.ai_run(profile, proposals),
            Ok(Turn::Done { stop, .. }) => {
                let usage = self.ai_chat(profile, |c| {
                    c.conversation
                        .as_ref()
                        .map(Conversation::usage)
                        .unwrap_or_default()
                });
                let mut text = tr!(
                    "ai.done",
                    input = usage.input_tokens,
                    output = usage.output_tokens
                );
                if stop == ai::StopReason::MaxTokens {
                    text.push_str(&tr!("ai.truncated"));
                }
                self.ai_set_status(profile, &text);
            }
        }
        self.ai_save(profile);
        self.ai_window.refresh(self);
    }

    /// Shows the AI window (without stealing the input focus elsewhere).
    fn show_ai_window_only(&self) {
        self.show_window(window::AI);
    }

    /// Runs cargo calls of the AI in the background.
    fn ai_run(&self, profile: &str, proposals: Vec<Proposal>) {
        let Some(sender) = self.ai_results.borrow().clone() else {
            return;
        };
        let Some(dir) = self.session().project_dir() else {
            return;
        };
        let generation = self.session().generation();
        let request = self.ai_chat(profile, |c| {
            c.busy = true;
            c.generation += 1;
            c.generation
        });
        self.ai_set_status(profile, &tr!("ai.cargo_running"));
        let profile = profile.to_owned();
        std::thread::spawn(move || {
            for p in proposals {
                let result = match &p.action {
                    ai::Action::Cargo { tool } => {
                        crate::tools::run(*tool, &dir, generation.as_ref(), &[])
                            .map(|report| ai::tools::cargo_summary(*tool, &report))
                            .map_err(|e| e.to_string())
                    }
                    _ => Err("kein Programmaufruf".into()),
                };
                sender.send(AiDone::Run(
                    profile.clone(),
                    request,
                    p.call_id.clone(),
                    result,
                ));
            }
        });
    }

    /// Cancels the running request or the waiting proposals of the chosen
    /// AI.
    pub fn ai_cancel(&self) {
        let Some(profile) = self.ai_visible() else {
            return;
        };
        let had_decisions = self.ai_chat(&profile, |c| {
            c.generation += 1;
            c.busy = false;
            let had = !c.decisions.is_empty() || !c.mcp_waiting.is_empty();
            c.decisions.clear();
            if let Ok(link) = c.acp.lock()
                && let Some(link) = link.as_ref()
            {
                link.connection.cancel(&link.session);
            }
            if let Some(child) = c.cli_child.take()
                && let Ok(mut child) = child.lock()
                && let Some(child) = child.as_mut()
            {
                let _ = child.kill();
            }
            for w in c.mcp_waiting.drain(..) {
                let _ = w.reply.send(Err(tr!("ai.aborted")));
            }
            if let Some(conversation) = c.conversation.as_mut() {
                conversation.abort(&tr!("ai.aborted"));
            }
            had
        });
        self.ai_log_events(&profile);
        self.ai_set_status(&profile, "Abgebrochen.");
        if had_decisions {
            self.ai_window.fill_proposals();
        }
        self.ai_save(&profile);
        self.ai_window.refresh(self);
    }

    /// Decides the selected proposal (`index`, default: the selected one).
    pub fn ai_decide(&self, index: Option<usize>, approve: bool) {
        let Some(profile) = self.ai_visible() else {
            return;
        };
        let index = index
            .or_else(|| usize::try_from(self.ai_window.proposals.current_index()).ok())
            .unwrap_or(0);
        // Über MCP erbeten: gleich ausführen oder ablehnen und antworten.
        let mcp = self.ai_chat(&profile, |c| {
            let i = index.checked_sub(c.decisions.len())?;
            (i < c.mcp_waiting.len()).then(|| c.mcp_waiting.remove(i))
        });
        if let Some(waiting) = mcp {
            self.mcp_decided(&profile, waiting, approve);
            self.ai_window.fill_proposals();
            self.ai_window.refresh(self);
            return;
        }
        let next = self.ai_chat(&profile, |c| {
            let entry = c.decisions.get_mut(index)?;
            entry.1 = Some(approve);
            // Weiter zum nächsten offenen.
            Some(c.decisions.iter().position(|(_, d)| d.is_none()))
        });
        let Some(next) = next else {
            return;
        };
        if let Some(next) = next {
            self.ai_window.proposals.set_current_index(next as i32);
        }
        self.ai_finish_decisions(&profile);
    }

    /// Approves all open proposals.
    pub fn ai_decide_all(&self, approve: bool) {
        let Some(profile) = self.ai_visible() else {
            return;
        };
        let mcp = self.ai_chat(&profile, |c| std::mem::take(&mut c.mcp_waiting));
        for waiting in mcp {
            self.mcp_decided(&profile, waiting, approve);
        }
        self.ai_chat(&profile, |c| {
            for entry in c.decisions.iter_mut() {
                entry.1.get_or_insert(approve);
            }
        });
        self.ai_finish_decisions(&profile);
    }

    /// Once every proposal is decided, the conversation goes on.
    fn ai_finish_decisions(&self, profile: &str) {
        if self.ai_chat(profile, |c| c.decisions.is_empty()) {
            self.ai_window.fill_proposals();
            self.ai_window.refresh(self);
            return;
        }
        let decisions: Option<Vec<Decision>> = self.ai_chat(profile, |c| {
            c.decisions
                .iter()
                .map(|(p, d)| {
                    d.map(|approve| Decision {
                        call_id: p.call_id.clone(),
                        approve,
                        reason: None,
                    })
                })
                .collect()
        });
        let Some(decisions) = decisions else {
            self.ai_window.fill_proposals();
            return;
        };
        self.ai_chat(profile, |c| c.decisions.clear());
        self.ai_window.fill_proposals();
        let turn = self.ai_with_workspace(profile, |c, ws, _| Ok(c.decide(&decisions, ws)));
        self.ai_turn(profile, turn);
    }

    /// The proposals of the chosen AI waiting for a decision (automation).
    pub fn ai_pending(&self) -> Vec<Proposal> {
        self.ai_window
            .state
            .borrow()
            .decisions()
            .iter()
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// Is a request or cargo run of any AI going on?
    pub fn ai_busy(&self) -> bool {
        self.ai_window.state.borrow().chats.values().any(|c| c.busy)
    }

    /// The transcript of the window (automation).
    pub fn ai_transcript(&self) -> String {
        self.ai_window.transcript.text()
    }

    /// The text in the input of the AI window (automation).
    pub fn ai_input(&self) -> String {
        self.ai_window.input.text()
    }

    /// Picks entry `index` of the profile drop-down like the developer
    /// (automation; the change goes through the drop-down's signal).
    pub fn ai_choose_profile(&self, index: usize) {
        self.ai_window.profile.set_current_index(index as i32);
    }

    /// The drop-down's profiles and the chosen one (automation).
    pub fn ai_profile_choices(&self) -> (Vec<String>, Option<String>) {
        (self.ai_window.profile.items(), self.ai_profile())
    }

    /// "Projekt-Skills …": shows the waiting own skills and approves them.
    pub fn ai_approve_skills(&self, ask: bool) {
        let Some(project) = self.ai_project() else {
            return;
        };
        let pending = self.ai_window.state.borrow().skills.pending().to_vec();
        if pending.is_empty() {
            return;
        }
        let list: Vec<String> = pending
            .iter()
            .map(|s| {
                format!(
                    "• {}{}: {}\n  {}",
                    s.name,
                    if s.changed {
                        tr!("ai.changed")
                    } else {
                        String::new()
                    },
                    s.description,
                    s.path.display()
                )
            })
            .collect();
        if ask
            && !dialog::confirm(
                Some(self.ai_window.window.widget()),
                "Projekt-Skills freigeben",
                &format!(
                    "Diese eigenen Skills des Projekts sind nicht von Freya TDE geprüft. \
Die KI folgt ihren Anweisungen. Nur freigeben, wenn du ihnen vertraust:\n\n{}",
                    list.join("\n")
                ),
            )
        {
            return;
        }
        self.ai_store_settings(|s, p| {
            for skill in &pending {
                s.ai.approve_skill(p, &skill.name, Some(&skill.sha256));
            }
        });
        // Neu laden (die Gesprächsrunde bleibt).
        let dir = self.session().project_dir();
        let approved = self.settings.borrow().ai.approved_skills(&project);
        let mut skills = SkillTable::trusted();
        if let Some(dir) = dir {
            skills.load_project(&dir, &approved);
        }
        self.ai_window.state.borrow_mut().skills = skills;
        self.ai_window.refresh(self);
    }

    pub(super) fn ai_menu(&self, id: &str) {
        let indexed = |prefix: &str| {
            id.strip_prefix(prefix)
                .and_then(|i| i.parse::<usize>().ok())
        };
        if let Some(i) = indexed("ai.hand_over:") {
            let target = self.ai_window.state.borrow().hand_over.get(i).cloned();
            if let Some(target) = target
                && let Err(e) = self.ai_hand_over(&target)
            {
                self.ai_window.status.set_text(&e);
            }
            return;
        }
        if let Some(i) = indexed("ai.restore:") {
            let path = self
                .ai_window
                .state
                .borrow()
                .archived
                .get(i)
                .map(|a| a.path.clone());
            if let Some(path) = path
                && let Err(e) = self.ai_restore(&path)
            {
                self.ai_window.status.set_text(&e);
            }
            return;
        }
        match id {
            "ai.send" => {
                let text = self.ai_window.input.text();
                if let Err(e) = self.ai_send(&text) {
                    self.ai_window.status.set_text(&e);
                }
            }
            "ai.cancel" => self.ai_cancel(),
            "ai.new" => self.ai_new_conversation(),
            "ai.login" => self.ai_cli_login(),
            "ai.compact" => {
                if let Err(e) = self.ai_compact_now() {
                    self.ai_window.status.set_text(&e);
                }
            }
            "ai.accept" => self.ai_decide(None, true),
            "ai.reject" => self.ai_decide(None, false),
            "ai.accept_all" => self.ai_decide_all(true),
            "ai.skills" => self.ai_approve_skills(true),
            _ => {}
        }
    }
}

/// One message to an ACP agent (worker thread): starts the agent if
/// needed, opens or loads the session, sends the prompt; events go to the
/// UI as [`AiDone::Cli`].
#[allow(clippy::too_many_arguments)]
fn run_acp(
    program: &Path,
    args: &[String],
    dir: &Path,
    servers: serde_json::Value,
    resume: Option<String>,
    prompt: &str,
    generation: u64,
    slot: &Mutex<Option<AcpLink>>,
    sender: &ruf::GuiSender<AiDone>,
    profile: &str,
) -> Result<(), AiError> {
    use ai::acp::AcpEvent;
    use ai::cli::CliEvent;
    use std::sync::atomic::{AtomicU64, Ordering};
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.as_ref().is_some_and(|l| !l.connection.alive()) {
        *guard = None;
    }
    if guard.is_none() {
        let connection = ai::acp::AcpConnection::start(program, args, dir)?;
        let current = Arc::new(AtomicU64::new(generation));
        let (events, who, turn) = (sender.clone(), profile.to_owned(), current.clone());
        connection.set_events(move |event| {
            let event = match event {
                AcpEvent::Chunk(text) => CliEvent::Chunk(text),
                AcpEvent::Tool { title, .. } => CliEvent::Tool {
                    name: title,
                    input: serde_json::Value::Null,
                },
                AcpEvent::Permission { allowed: true, .. } => return,
                AcpEvent::Permission { title, .. } => CliEvent::Refused(title),
            };
            events.send(AiDone::Cli(who.clone(), turn.load(Ordering::SeqCst), event));
        });
        let session = match connection.open_session(dir, servers.clone(), resume.as_deref()) {
            Err(e) if e.code == ai::codes::CLI_NOT_LOGGED_IN => {
                match ai::acp::login_method(&connection.capabilities()) {
                    // Der Agent meldet sich selbst an (Browser); danach noch einmal.
                    Some(ai::acp::Login::Agent(method)) => {
                        connection.authenticate(&method)?;
                        connection.open_session(dir, servers, resume.as_deref())?
                    }
                    Some(ai::acp::Login::Terminal(extra)) => {
                        sender.send(AiDone::CliLogin(
                            profile.to_owned(),
                            ai::acp::terminal_login(program, args, &extra),
                        ));
                        return Err(e);
                    }
                    None => return Err(e),
                }
            }
            other => other?,
        };
        sender.send(AiDone::Cli(
            profile.to_owned(),
            generation,
            CliEvent::Session(session.clone()),
        ));
        *guard = Some(AcpLink {
            connection,
            session,
            generation: current,
        });
    }
    let link = guard.as_ref().expect("set above");
    link.generation.store(generation, Ordering::SeqCst);
    let (connection, session) = (link.connection.clone(), link.session.clone());
    // Nicht gesperrt halten, solange der Agent arbeitet (Abbrechen braucht es).
    drop(guard);
    let (stop, input_tokens, output_tokens) = match connection.prompt(&session, prompt) {
        Err(e) if e.code == ai::codes::CLI_NOT_LOGGED_IN => {
            // Nach einer Anmeldung im Terminal neu verbinden (so will es ACP).
            *slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            if let Some(ai::acp::Login::Terminal(extra)) =
                ai::acp::login_method(&connection.capabilities())
            {
                sender.send(AiDone::CliLogin(
                    profile.to_owned(),
                    ai::acp::terminal_login(program, args, &extra),
                ));
            }
            return Err(e);
        }
        other => other?,
    };
    sender.send(AiDone::Cli(
        profile.to_owned(),
        generation,
        CliEvent::Result {
            text: stop.clone(),
            is_error: stop == "refusal",
            input_tokens,
            output_tokens,
        },
    ));
    Ok(())
}

/// The context of another AI's conversation for the next message.
fn handed_context(from: &str, transcript: &str) -> String {
    format!(
        "Context: the developer worked with another AI ({from}) before; its conversation so far:\n\n\
         {transcript}\n\n(End of the earlier conversation.)"
    )
}

/// Runs the command line tool for one message (worker thread): login
/// check, then the tool with the message on stdin; events go to `event`.
fn run_cli(
    request: &ai::cli::CliRequest,
    prompt: &str,
    slot: &Mutex<Option<std::process::Child>>,
    event: &mut dyn FnMut(ai::cli::CliEvent),
) -> Result<(), AiError> {
    use std::io::{BufRead, BufReader, Read, Write};
    let status = ai::cli::login_status(&request.program)?;
    if !status.logged_in {
        return Err(AiError::new(
            ai::codes::CLI_NOT_LOGGED_IN,
            tr!("ai.cli_not_logged_in", program = request.program.display()),
        ));
    }
    let mut child = request
        .command()
        .spawn()
        .map_err(|e| ai::cli::start_error(&request.program, &e))?;
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(child);
    if let Some(stdin) = stdin.as_mut() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    drop(stdin);
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.read_to_string(&mut text);
        }
        text
    });
    let mut finished = false;
    if let Some(stdout) = stdout {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            for e in ai::cli::parse_line(&line) {
                finished |= matches!(e, ai::cli::CliEvent::Result { .. });
                event(e);
            }
        }
    }
    let exit = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .map(|mut c| c.wait());
    let errors = errors.join().unwrap_or_default();
    match exit {
        Some(Ok(status)) if !status.success() && !finished => Err(AiError::new(
            ai::codes::CLI_FAILED,
            format!(
                "{} ({status}): {}",
                request.program.display(),
                errors.trim().lines().last().unwrap_or_default()
            ),
        )),
        _ => Ok(()),
    }
}

pub fn connect(ide: &Rc<Ide>) {
    let w = &ide.ai_window;
    let weak = Rc::downgrade(ide);
    w.pane.root.widget().on_resized(move |width, height| {
        if let Some(ide) = weak.upgrade() {
            ide.ai_window.layout(width, height);
        }
    });
    w.profile
        .on_current_index_changed(with(ide, |ide, index: i32| {
            if ide.is_refreshing() || index < 0 {
                return;
            }
            let name = ide
                .ai_window
                .state
                .borrow()
                .profile_names
                .get(index as usize)
                .cloned();
            if let Some(name) = name
                && let Err(e) = ide.set_ai_profile(&name)
            {
                ide.ai_window.status.set_text(&e);
            }
        }));
    w.permission
        .on_current_index_changed(with(ide, |ide, index: i32| {
            if let Some(p) = usize::try_from(index)
                .ok()
                .and_then(|i| AiPermission::ALL.get(i))
                && *p != ide.ai_permission()
            {
                ide.set_ai_permission(*p);
            }
        }));
    w.new_chat
        .on_clicked(with0(ide, |ide| ide.ai_conversation_menu()));
    w.approve_skills
        .on_clicked(with0(ide, |ide| ide.ai_approve_skills(true)));
    w.send.on_clicked(with0(ide, |ide| ide.ai_menu("ai.send")));
    w.cancel.on_clicked(with0(ide, |ide| ide.ai_cancel()));
    w.accept
        .on_clicked(with0(ide, |ide| ide.ai_decide(None, true)));
    w.reject
        .on_clicked(with0(ide, |ide| ide.ai_decide(None, false)));
    w.accept_all
        .on_clicked(with0(ide, |ide| ide.ai_decide_all(true)));
    w.proposals
        .on_current_index_changed(with(ide, |ide, index: i32| {
            ide.ai_window.show_preview(index);
        }));
    // Strg+Enter auch, wenn das Fenster als Reiter angedockt ist (ohne Menü).
    let weak = Rc::downgrade(ide);
    w.input.widget().on_key(move |key| {
        if key.key == ruf::Key::Enter
            && (key.modifiers.ctrl || key.modifiers.meta)
            && let Some(ide) = weak.upgrade()
            && !ide.ai_window.input.text().trim().is_empty()
        {
            ide.ai_menu("ai.send");
        }
    });
}

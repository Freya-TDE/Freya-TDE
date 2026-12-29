//! Window &tr!("wizard.title"): the wizard in pages (kind → name and folder →
//! target systems → UI → components → Git and summary). The pages only
//! fill a [`NewProject`]; checks, preview and creating are in
//! [`crate::wizard`].

use crate::tr;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use rncl::prelude::*;
use ruf::dialog;
use tdr_core::schema::Driver;
use tdr_core::{Platform, ProjectKind};

use super::{Ide, with, with0};
use crate::wizard::{self, NO_BACKEND, NewProject, Starter};

const W: i32 = 600;
const H: i32 = 470;
const M: i32 = 16;
const ROW: i32 = 32;
const BAR: i32 = 48;
const LABEL_W: i32 = 150;

/// Pages in order; `Ui` is skipped for libraries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Kind,
    Place,
    Platforms,
    Ui,
    Components,
    Summary,
}

const PAGES: [Page; 6] = [
    Page::Kind,
    Page::Place,
    Page::Platforms,
    Page::Ui,
    Page::Components,
    Page::Summary,
];

impl Page {
    fn title(self) -> String {
        tr!(match self {
            Page::Kind => "wizard.page_kind",
            Page::Place => "wizard.page_place",
            Page::Platforms => "wizard.page_platforms",
            Page::Ui => "wizard.page_ui",
            Page::Components => "wizard.page_components",
            Page::Summary => "wizard.page_summary",
        })
    }
}

const PLATFORMS: [(Platform, &str); 6] = [
    (Platform::Linux, "Linux"),
    (Platform::Windows, "Windows"),
    (Platform::MacOs, "macOS"),
    (Platform::Android, "Android"),
    (Platform::Ios, "iOS"),
    (Platform::Web, "Web (WebAssembly)"),
];

const DRIVERS: [(Driver, &str, &str); 5] = [
    (
        Driver::Postgres,
        "PostgreSQL",
        "postgres://user@localhost/app",
    ),
    (
        Driver::MySql,
        "MySQL / MariaDB",
        "mysql://user@localhost/app",
    ),
    (Driver::Sqlite, "SQLite", "sqlite://app.db"),
    (
        Driver::Firebird,
        "Firebird 5 – Server",
        "firebird://SYSDBA:masterkey@localhost:3050/app",
    ),
    (
        Driver::Firebird,
        "Firebird 5 – Embedded",
        "firebird-embedded://data/app.fdb?user=SYSDBA",
    ),
];

/// The entry of `DRIVERS` for a database starter (Firebird: server or
/// embedded by its URL).
fn driver_index(driver: Driver, url: &str) -> Option<usize> {
    let embedded = url.trim().starts_with("firebird-embedded:");
    DRIVERS.iter().position(|d| {
        d.0 == driver
            && (driver != Driver::Firebird || d.2.starts_with("firebird-embedded:") == embedded)
    })
}

/// The developer's system (preselected target).
fn this_platform() -> Platform {
    if cfg!(target_os = "windows") {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::MacOs
    } else {
        Platform::Linux
    }
}

pub struct WizardWindow {
    pub window: RnclWindow,
    title: RnclLabel,
    pages: Vec<RnclPanel>,
    platforms_label: RnclLabel,
    components_label: RnclLabel,
    // Art
    kind: RnclComboBox,
    kind_hint: RnclLabel,
    // Name und Ort
    name: RnclTextField,
    parent: RnclTextField,
    browse: RnclButton,
    rust: RnclTextField,
    place_hint: RnclLabel,
    // Zielsysteme
    platforms: Vec<RnclCheckBox>,
    // Oberfläche
    backend: RnclComboBox,
    notice: RnclTextArea,
    accept: RnclCheckBox,
    /// Backend names in the order of the combo box.
    backends: RefCell<Vec<String>>,
    // Komponenten
    database: RnclCheckBox,
    driver: RnclComboBox,
    db_url: RnclTextField,
    redis: RnclCheckBox,
    redis_url: RnclTextField,
    web: RnclCheckBox,
    ws_endpoint: RnclCheckBox,
    ws_path: RnclTextField,
    socket: RnclCheckBox,
    socket_url: RnclTextField,
    http: RnclCheckBox,
    http_url: RnclTextField,
    runtime: RnclCheckBox,
    // Git und Zusammenfassung
    git: RnclCheckBox,
    commit: RnclCheckBox,
    summary: RnclTextArea,
    // Leiste
    cancel: RnclButton,
    back: RnclButton,
    next: RnclButton,
    finish: RnclButton,
    page: Cell<usize>,
    /// All installed packs, loaded when the wizard opens.
    registry: RefCell<tdr_core::TypeRegistry>,
}

fn label<P: AsWidget + ?Sized>(parent: &P, text: &str, x: i32, y: i32, w: i32) -> RnclLabel {
    let l = RnclLabel::new(parent, text);
    l.set_geometry(x, y, w, ROW);
    l
}

impl WizardWindow {
    pub fn build() -> Self {
        let window = RnclWindow::new(&tr!("wizard.title"));
        window.set_size(W, H);
        let title = RnclLabel::new(&window, "");
        let pages: Vec<RnclPanel> = PAGES.iter().map(|_| RnclPanel::new(&window)).collect();
        let lw = LABEL_W;

        // Art
        let p = &pages[0];
        label(p, &tr!("wizard.kind"), 0, 0, lw);
        let kind = RnclComboBox::new(p);
        kind.set_items(&[tr!("wizard.kind_binary"), tr!("wizard.kind_library")]);
        kind.set_current_index(0);
        let kind_hint = RnclLabel::new(p, "");

        // Name und Ort
        let p = &pages[1];
        label(p, &tr!("wizard.name"), 0, 0, lw);
        let name = RnclTextField::new(p);
        name.set_placeholder(&tr!("wizard.name_placeholder"));
        label(p, &tr!("wizard.parent"), 0, ROW + 8, lw);
        let parent = RnclTextField::new(p);
        let browse = RnclButton::new(p, "…");
        label(p, &tr!("wizard.rust_version"), 0, 2 * (ROW + 8), lw);
        let rust = RnclTextField::new(p);
        let place_hint = RnclLabel::new(p, "");

        // Zielsysteme
        let p = &pages[2];
        let platforms_label = RnclLabel::new(p, &tr!("wizard.platforms_hint"));
        let platforms = PLATFORMS
            .iter()
            .map(|(platform, text)| {
                let c = RnclCheckBox::new(p, text);
                c.set_checked(*platform == this_platform());
                c
            })
            .collect();

        // Oberfläche
        let p = &pages[3];
        label(p, &tr!("wizard.toolkit"), 0, 0, lw);
        let backend = RnclComboBox::new(p);
        let notice = RnclTextArea::new(p);
        notice.set_read_only(true);
        notice.set_word_wrap(true);
        let accept = RnclCheckBox::new(p, &tr!("wizard.accept"));

        // Komponenten
        let p = &pages[4];
        let components_label = RnclLabel::new(p, &tr!("wizard.components_hint"));
        let database = RnclCheckBox::new(p, &tr!("wizard.database"));
        let driver = RnclComboBox::new(p);
        driver.set_items(&DRIVERS.map(|d| d.1));
        driver.set_current_index(0);
        let db_url = RnclTextField::new(p);
        db_url.set_text(DRIVERS[0].2);
        let redis = RnclCheckBox::new(p, "Redis / Valkey");
        let redis_url = RnclTextField::new(p);
        redis_url.set_text("redis://127.0.0.1/");
        let web = RnclCheckBox::new(p, &tr!("wizard.web"));
        let ws_endpoint = RnclCheckBox::new(p, &tr!("wizard.ws_endpoint"));
        let ws_path = RnclTextField::new(p);
        ws_path.set_text("/ws");
        let socket = RnclCheckBox::new(p, "WebSocket-Client");
        let socket_url = RnclTextField::new(p);
        socket_url.set_text("ws://127.0.0.1:3000/ws");
        let http = RnclCheckBox::new(p, &tr!("wizard.http"));
        let http_url = RnclTextField::new(p);
        http_url.set_placeholder(&tr!("wizard.http_placeholder"));
        let runtime = RnclCheckBox::new(p, &tr!("wizard.runtime"));

        // Git und Zusammenfassung
        let p = &pages[5];
        let git = RnclCheckBox::new(p, &tr!("wizard.git"));
        git.set_checked(true);
        let commit = RnclCheckBox::new(p, &tr!("wizard.commit"));
        let summary = RnclTextArea::new(p);
        summary.set_read_only(true);
        summary.set_monospace(true);

        // Leiste
        let cancel = RnclButton::new(&window, &tr!("wizard.cancel"));
        let back = RnclButton::new(&window, &tr!("wizard.back"));
        let next = RnclButton::new(&window, &tr!("wizard.next"));
        let finish = RnclButton::new(&window, &tr!("wizard.finish"));

        let wizard = Self {
            window,
            title,
            pages,
            platforms_label,
            components_label,
            kind,
            kind_hint,
            name,
            parent,
            browse,
            rust,
            place_hint,
            platforms,
            backend,
            notice,
            accept,
            backends: RefCell::new(Vec::new()),
            database,
            driver,
            db_url,
            redis,
            redis_url,
            web,
            ws_endpoint,
            ws_path,
            socket,
            socket_url,
            http,
            http_url,
            runtime,
            git,
            commit,
            summary,
            cancel,
            back,
            next,
            finish,
            page: Cell::new(0),
            registry: RefCell::new(tdr_core::TypeRegistry::with_builtins()),
        };
        wizard.place();
        wizard
    }

    /// Places everything for the start size; anchors keep fields, hints
    /// and text areas growing with the window and the buttons at the bottom
    /// right.
    fn place(&self) {
        use ruf::Anchors as A;
        let inner = W - 2 * M;
        let page_h = H - BAR - ROW - 24;
        let fx = LABEL_W + 8;
        let fw = inner - fx;
        let put = |w: &dyn Component, x, y, width, height, anchors| {
            w.set_geometry(x, y, width, height);
            w.set_anchors(anchors);
        };
        put(&self.title, M, 8, inner, ROW, A::TOP_STRETCH);
        for p in &self.pages {
            put(p, M, 8 + ROW + 8, inner, page_h, A::ALL);
        }
        // Art
        put(&self.kind, fx, 0, fw, ROW, A::TOP_STRETCH);
        put(&self.kind_hint, 0, ROW + 12, inner, 120, A::TOP_STRETCH);
        // Name und Ort
        put(&self.name, fx, 0, fw, ROW, A::TOP_STRETCH);
        put(&self.parent, fx, ROW + 8, fw - 40, ROW, A::TOP_STRETCH);
        put(&self.browse, inner - 34, ROW + 8, 34, ROW, A::TOP_RIGHT);
        put(&self.rust, fx, 2 * (ROW + 8), 120, ROW, A::TOP_LEFT);
        let y = 3 * (ROW + 8) + 4;
        put(&self.place_hint, 0, y, inner, page_h - y, A::ALL);
        // Zielsysteme
        put(&self.platforms_label, 0, 0, inner, ROW, A::TOP_STRETCH);
        for (i, c) in self.platforms.iter().enumerate() {
            put(
                c,
                0,
                ROW + 8 + i as i32 * (ROW + 2),
                inner,
                ROW,
                A::TOP_STRETCH,
            );
        }
        // Oberfläche: der Hinweis nimmt den Platz bis zum Häkchen ein.
        put(&self.backend, fx, 0, fw, ROW, A::TOP_STRETCH);
        let notice_h = page_h - (ROW + 10) - ROW - 20;
        put(&self.notice, 0, ROW + 10, inner, notice_h, A::ALL);
        let y = ROW + 10 + notice_h + 10;
        put(&self.accept, 0, y, inner, ROW, A::BOTTOM_STRETCH);
        // Komponenten
        put(&self.components_label, 0, 0, inner, ROW, A::TOP_STRETCH);
        put(&self.database, 0, ROW + 6, LABEL_W + 40, ROW, A::TOP_LEFT);
        put(&self.driver, fx + 40, ROW + 6, fw - 40, ROW, A::TOP_STRETCH);
        put(
            &self.db_url,
            fx + 40,
            2 * ROW + 10,
            fw - 40,
            ROW,
            A::TOP_STRETCH,
        );
        put(&self.redis, 0, 3 * ROW + 20, LABEL_W + 40, ROW, A::TOP_LEFT);
        put(
            &self.redis_url,
            fx + 40,
            3 * ROW + 20,
            fw - 40,
            ROW,
            A::TOP_STRETCH,
        );
        let row = |i: i32| ROW + 6 + i * (ROW + 6);
        put(&self.web, 0, row(3), inner, ROW, A::TOP_STRETCH);
        put(
            &self.ws_endpoint,
            24,
            row(4),
            LABEL_W + 16,
            ROW,
            A::TOP_LEFT,
        );
        put(&self.ws_path, fx + 40, row(4), fw - 40, ROW, A::TOP_STRETCH);
        put(&self.socket, 0, row(5), LABEL_W + 40, ROW, A::TOP_LEFT);
        put(
            &self.socket_url,
            fx + 40,
            row(5),
            fw - 40,
            ROW,
            A::TOP_STRETCH,
        );
        put(&self.http, 0, row(6), LABEL_W + 40, ROW, A::TOP_LEFT);
        put(
            &self.http_url,
            fx + 40,
            row(6),
            fw - 40,
            ROW,
            A::TOP_STRETCH,
        );
        put(&self.runtime, 0, row(7), inner, ROW, A::TOP_STRETCH);
        // Git und Zusammenfassung
        put(&self.git, 0, 0, inner, ROW, A::TOP_STRETCH);
        put(&self.commit, 24, ROW + 2, inner - 24, ROW, A::TOP_STRETCH);
        let y = 2 * ROW + 12;
        put(&self.summary, 0, y, inner, page_h - y, A::ALL);
        // Leiste
        let y = H - BAR + 8;
        put(&self.cancel, M, y, 110, ROW, A::BOTTOM_LEFT);
        put(
            &self.back,
            W - M - 3 * 110 - 16,
            y,
            110,
            ROW,
            A::BOTTOM_RIGHT,
        );
        put(
            &self.next,
            W - M - 2 * 110 - 8,
            y,
            110,
            ROW,
            A::BOTTOM_RIGHT,
        );
        put(&self.finish, W - M - 110, y, 110, ROW, A::BOTTOM_RIGHT);
    }

    fn library(&self) -> bool {
        self.kind.current_index() == 1
    }

    /// The pages shown for the chosen kind.
    fn visible_pages(&self) -> Vec<usize> {
        (0..PAGES.len())
            .filter(|&i| !(self.library() && PAGES[i] == Page::Ui))
            .collect()
    }

    /// The request as the pages describe it.
    pub fn request(&self) -> NewProject {
        let parent = PathBuf::from(self.parent.text().trim());
        let name = self.name.text().trim().to_owned();
        let mut request = if self.library() {
            NewProject::library(&name, &parent)
        } else {
            let backends = self.backends.borrow();
            let backend = usize::try_from(self.backend.current_index())
                .ok()
                .and_then(|i| backends.get(i))
                .cloned()
                .unwrap_or_else(|| NO_BACKEND.to_owned());
            NewProject::program(&name, &parent, &backend)
        };
        request.rust_version = self.rust.text().trim().to_owned();
        request.platforms = PLATFORMS
            .iter()
            .zip(&self.platforms)
            .filter(|(_, c)| c.is_checked())
            .map(|((p, _), _)| p.clone())
            .collect();
        if self.database.is_checked() {
            let driver = usize::try_from(self.driver.current_index())
                .ok()
                .and_then(|i| DRIVERS.get(i))
                .map_or(Driver::Postgres, |d| d.0);
            request.starters.push(Starter::Database {
                driver,
                url: self.db_url.text().trim().to_owned(),
            });
        }
        if self.redis.is_checked() {
            request.starters.push(Starter::Redis {
                url: self.redis_url.text().trim().to_owned(),
            });
        }
        if self.web.is_checked() {
            request.starters.push(Starter::WebServer);
            if self.ws_endpoint.is_checked() {
                request.starters.push(Starter::WebSocketEndpoint {
                    path: self.ws_path.text().trim().to_owned(),
                });
            }
        }
        if self.socket.is_checked() {
            request.starters.push(Starter::WebSocket {
                url: self.socket_url.text().trim().to_owned(),
            });
        }
        if self.http.is_checked() {
            request.starters.push(Starter::HttpClient {
                base_url: self.http_url.text().trim().to_owned(),
            });
        }
        if self.runtime.is_checked() {
            request.starters.push(Starter::Runtime);
        }
        request.git = self.git.is_checked();
        request.initial_commit = request.git && self.commit.is_checked();
        request.license_accepted = self.accept.is_checked();
        request
    }

    /// Fills the pages from `request` (automation, tests).
    pub fn set_request(&self, request: &NewProject) {
        self.kind
            .set_current_index(i32::from(request.kind == ProjectKind::Library));
        self.name.set_text(&request.name);
        self.parent.set_text(&request.parent.to_string_lossy());
        self.rust.set_text(&request.rust_version);
        for ((platform, _), check) in PLATFORMS.iter().zip(&self.platforms) {
            check.set_checked(request.platforms.contains(platform));
        }
        if let Some(i) = self
            .backends
            .borrow()
            .iter()
            .position(|b| *b == request.backend)
        {
            self.backend.set_current_index(i as i32);
        }
        self.database.set_checked(false);
        self.redis.set_checked(false);
        self.web.set_checked(false);
        self.ws_endpoint.set_checked(false);
        self.socket.set_checked(false);
        self.http.set_checked(false);
        self.runtime.set_checked(false);
        for starter in &request.starters {
            match starter {
                Starter::Database { driver, url } => {
                    self.database.set_checked(true);
                    if let Some(i) = driver_index(*driver, url) {
                        self.driver.set_current_index(i as i32);
                    }
                    self.db_url.set_text(url);
                }
                Starter::Redis { url } => {
                    self.redis.set_checked(true);
                    self.redis_url.set_text(url);
                }
                Starter::WebServer => self.web.set_checked(true),
                Starter::WebSocketEndpoint { path } => {
                    self.ws_endpoint.set_checked(true);
                    self.ws_path.set_text(path);
                }
                Starter::WebSocket { url } => {
                    self.socket.set_checked(true);
                    self.socket_url.set_text(url);
                }
                Starter::HttpClient { base_url } => {
                    self.http.set_checked(true);
                    self.http_url.set_text(base_url);
                }
                Starter::Runtime => self.runtime.set_checked(true),
            }
        }
        self.git.set_checked(request.git);
        self.commit.set_checked(request.initial_commit);
        self.accept.set_checked(request.license_accepted);
    }

    /// Starts over: defaults, first page, installed backends.
    fn reset(&self, ide: &Ide) {
        let registry = super::full_registry(&ide.pack_dirs).0;
        *self.registry.borrow_mut() = registry.clone();
        let mut names: Vec<String> = registry.backends().map(|b| b.name.clone()).collect();
        names.sort_by_key(|n| {
            // Reihenfolge wie beschlossen: GTK 4, egui, iced, Slint, Flutter, WebView, freya, dann der Rest.
            [
                "gtk4",
                "egui",
                "iced",
                "slint",
                "flutter",
                "webview",
                "freya-gui",
            ]
            .iter()
            .position(|k| k == n)
            .unwrap_or(99)
        });
        let labels: Vec<String> = names
            .iter()
            .map(|n| match registry.backend(n) {
                // Angezeigt wird der Titel des Packs (`freya-gui` als „freya“).
                Some(b) if b.license_notice.is_some() => {
                    tr!("wizard.license_notice", name = b.display_name())
                }
                Some(b) => b.display_name().to_owned(),
                None => n.clone(),
            })
            .chain(std::iter::once(tr!("wizard.no_ui")))
            .collect();
        names.push(NO_BACKEND.to_owned());
        self.backend.set_items(&labels);
        self.backend.set_current_index(0);
        *self.backends.borrow_mut() = names;
        // Arbeitsverzeichnis aus den Einstellungen, sonst neben dem Projekt.
        let settings = ide.settings();
        let parent = settings
            .base_dir
            .clone()
            .filter(|d| d.is_dir())
            .or_else(|| {
                ide.session()
                    .project_dir()
                    .and_then(|d| d.parent().map(PathBuf::from))
            })
            .or_else(|| settings.start_folder())
            .unwrap_or_default();
        let request = NewProject::program("", &parent, &self.backends.borrow()[0]);
        self.set_request(&NewProject {
            platforms: vec![this_platform()],
            git: true,
            initial_commit: true,
            ..request
        });
        self.page.set(0);
    }

    /// Shows the current page and updates hints, notice and summary.
    fn refresh(&self, _ide: &Ide) {
        let visible = self.visible_pages();
        let position = visible
            .iter()
            .position(|&p| p == self.page.get())
            .unwrap_or(0);
        let page = visible[position];
        self.page.set(page);
        for (i, panel) in self.pages.iter().enumerate() {
            panel.widget().set_visible(i == page);
        }
        self.title.set_text(&tr!(
            "wizard.step",
            step = position + 1,
            count = visible.len(),
            title = PAGES[page].title()
        ));
        self.back.widget().set_enabled(position > 0);
        self.next.widget().set_enabled(position + 1 < visible.len());

        let request = self.request();
        let plan = wizard::plan(&request, &self.registry.borrow());
        self.kind_hint.set_text(&if self.library() {
            tr!("wizard.kind_library_hint")
        } else {
            tr!("wizard.kind_binary_hint")
        });
        self.place_hint
            .set_text(&tr!("wizard.project_dir", path = plan.dir.display()));
        match &plan.license_notice {
            Some(text) => {
                self.notice.set_text(text);
                self.notice.widget().set_visible(true);
                self.accept.widget().set_visible(true);
            }
            None => {
                self.notice.set_text(&tr!("wizard.more_toolkits"));
                self.accept.widget().set_visible(false);
            }
        }
        self.driver.widget().set_enabled(self.database.is_checked());
        self.db_url.widget().set_enabled(self.database.is_checked());
        self.redis_url.widget().set_enabled(self.redis.is_checked());
        self.ws_endpoint.widget().set_enabled(self.web.is_checked());
        self.ws_path
            .widget()
            .set_enabled(self.web.is_checked() && self.ws_endpoint.is_checked());
        self.socket_url
            .widget()
            .set_enabled(self.socket.is_checked());
        self.http_url.widget().set_enabled(self.http.is_checked());
        self.commit.widget().set_enabled(self.git.is_checked());
        self.summary.set_text(&summary(&request, &plan));
        self.finish.widget().set_enabled(plan.is_ok());
    }
}

/// The text of the summary page.
fn summary(request: &NewProject, plan: &wizard::Plan) -> String {
    let mut text = String::new();
    if !plan.errors.is_empty() {
        text.push_str(&tr!("wizard.open_points"));
        for e in &plan.errors {
            text.push_str(&format!("  ✗ {} ({})\n", e.detail, e.code));
        }
        text.push('\n');
    }
    let kind = match request.kind {
        ProjectKind::Binary => tr!("wizard.kind_binary_summary", backend = request.backend),
        ProjectKind::Library => tr!("wizard.library"),
    };
    text.push_str(&format!(
        "{} ({kind}, Rust {})\n{}\n\n",
        request.name,
        request.rust_version,
        plan.dir.display()
    ));
    if !plan.components.is_empty() {
        text.push_str(&tr!("wizard.components_in"));
        for c in &plan.components {
            text.push_str(&format!("  {c}\n"));
        }
        text.push('\n');
    }
    text.push_str(&tr!("wizard.files"));
    for f in &plan.files {
        text.push_str(&format!("  {f}\n"));
    }
    text
}

impl Ide {
    /// Shows the new-project wizard (File → New project).
    pub fn show_wizard(&self) {
        self.wizard.reset(self);
        self.wizard.refresh(self);
        self.wizard.window.show();
    }

    /// The wizard's current request (automation).
    pub fn wizard_request(&self) -> NewProject {
        self.wizard.request()
    }

    /// Fills the wizard with `request` (automation).
    pub fn set_wizard_request(&self, request: &NewProject) {
        self.wizard.set_request(request);
        self.wizard.refresh(self);
    }

    /// The wizard window (screenshots, tests).
    pub fn wizard_window(&self) -> &RnclWindow {
        &self.wizard.window
    }

    /// Size of the license notice field; it grows with the window (tests).
    pub fn wizard_notice_size(&self) -> (i32, i32) {
        let size = self.wizard.notice.widget().size();
        (size.width, size.height)
    }

    /// Goes to the next (`true`) or previous page of the wizard.
    pub fn wizard_step(&self, forward: bool) {
        let visible = self.wizard.visible_pages();
        let position = visible
            .iter()
            .position(|&p| p == self.wizard.page.get())
            .unwrap_or(0);
        let target = if forward {
            (position + 1).min(visible.len() - 1)
        } else {
            position.saturating_sub(1)
        };
        self.wizard.page.set(visible[target]);
        self.wizard.refresh(self);
    }

    /// Creates the project described by `request`, adds it to the project
    /// list and opens it.
    pub fn create_project(
        &self,
        request: &NewProject,
    ) -> Result<wizard::Created, Vec<wizard::WizardIssue>> {
        if !self.confirm_discard() {
            return Err(vec![wizard::WizardIssue {
                code: "cancelled".to_owned(),
                detail: tr!("wizard.keep_changes"),
            }]);
        }
        let registry = super::full_registry(&self.pack_dirs).0;
        let created = wizard::create(request, &registry)?;
        if self.projects.borrow().get(&created.ptdr).is_none() {
            let _ = self.projects.borrow_mut().add(&created.ptdr, None);
            self.save_projects();
        }
        self.open_path(&created.ptdr);
        let mut status = tr!("wizard.created", name = request.name);
        for w in &created.warnings {
            status.push_str(&format!(" {} ({})", w.detail, w.code));
        }
        self.set_status(&status);
        let show_ai = {
            let ai = &self.settings.borrow().ai;
            ai.connected() && (ai.show_on_new_project || ai.show_always)
        };
        if show_ai {
            self.show_ai();
        }
        Ok(created)
    }

    /// &tr!("wizard.finish") in the wizard.
    fn wizard_finish(&self) {
        let request = self.wizard.request();
        match self.create_project(&request) {
            Ok(_) => {
                self.wizard.window.hide();
                if let Some(ide) = self.me.upgrade() {
                    self.main.build_palette(&ide);
                }
            }
            Err(errors) => {
                let text: Vec<String> = errors
                    .iter()
                    .map(|e| format!("{} ({})", e.detail, e.code))
                    .collect();
                dialog::error(
                    Some(self.wizard.window.widget()),
                    &tr!("wizard.title"),
                    &text.join("\n"),
                );
            }
        }
    }
}

pub fn connect(ide: &Rc<Ide>) {
    let w = &ide.wizard;
    w.cancel
        .on_clicked(with0(ide, |ide| ide.wizard.window.hide()));
    w.back.on_clicked(with0(ide, |ide| ide.wizard_step(false)));
    w.next.on_clicked(with0(ide, |ide| ide.wizard_step(true)));
    w.finish.on_clicked(with0(ide, |ide| ide.wizard_finish()));
    w.browse.on_clicked(with0(ide, |ide| {
        if let Some(dir) = dialog::choose_folder(
            Some(ide.wizard.window.widget()),
            &tr!("wizard.choose_parent"),
        ) {
            ide.wizard.parent.set_text(&dir.to_string_lossy());
            ide.wizard.refresh(ide);
        }
    }));
    // Jede Eingabe aktualisiert Hinweise und Zusammenfassung.
    for field in [
        &w.name,
        &w.parent,
        &w.rust,
        &w.db_url,
        &w.redis_url,
        &w.ws_path,
        &w.socket_url,
        &w.http_url,
    ] {
        field.on_text_changed(with(ide, |ide, _: String| ide.wizard.refresh(ide)));
    }
    for combo in [&w.kind, &w.backend] {
        combo.on_current_index_changed(with(ide, |ide, _: i32| ide.wizard.refresh(ide)));
    }
    w.driver
        .on_current_index_changed(with(ide, |ide, index: i32| {
            // Beispiel-URL zum Treiber, solange die alte unverändert ist.
            let url = ide.wizard.db_url.text();
            if DRIVERS.iter().any(|d| d.2 == url)
                && let Some(d) = usize::try_from(index).ok().and_then(|i| DRIVERS.get(i))
            {
                ide.wizard.db_url.set_text(d.2);
            }
            ide.wizard.refresh(ide);
        }));
    let checks: Vec<&RnclCheckBox> = [
        &w.accept,
        &w.database,
        &w.redis,
        &w.web,
        &w.ws_endpoint,
        &w.socket,
        &w.http,
        &w.runtime,
        &w.git,
        &w.commit,
    ]
    .into_iter()
    .chain(&w.platforms)
    .collect();
    for check in checks {
        check.on_toggled(with(ide, |ide, _: bool| ide.wizard.refresh(ide)));
    }
}

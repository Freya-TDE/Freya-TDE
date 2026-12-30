//! The IDE windows with real (simulated) mouse and keyboard input.
//!
//! GTK allows one application per process in the main thread, hence
//! `harness = false`. Linux without display: `xvfb-run cargo test`.

mod support;

use rncl::prelude::*;
use ruf::{Key, Modifiers};
use tdr_core::{ComponentName, ComponentPath, PropertyValue, TypeRef, Value, builtin};

fn name(n: &str) -> ComponentName {
    ComponentName::new(n).unwrap()
}

fn mouse(surface: &Widget, action: MouseAction, at: tdr_designer::Point) {
    surface.simulate_mouse(MouseEvent {
        action,
        x: at.x,
        y: at.y,
        button: 1,
        modifiers: Modifiers::default(),
    });
}

/// Runs the event loop until `done` holds or `seconds` have passed.
fn pump_until(seconds: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    while std::time::Instant::now() < end {
        Application::process_events();
        if done() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// A tiny OpenAI-compatible server: answers each POST with the next JSON
/// and hands the request bodies over.
fn ai_server(
    answers: Vec<serde_json::Value>,
) -> (String, std::sync::mpsc::Receiver<serde_json::Value>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for answer in answers {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut len = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':')
                    && k.eq_ignore_ascii_case("content-length")
                {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let _ = tx.send(serde_json::from_slice(&body).unwrap_or_default());
            // Text = Server-Sent Events (gestreamte Antwort), sonst JSON.
            let (content_type, text) = match answer {
                serde_json::Value::String(events) => ("text/event-stream", events),
                other => ("application/json", other.to_string()),
            };
            let mut out = stream;
            let _ = write!(
                out,
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    (addr, rx)
}

/// Tests named in `FREYA_TDE_UI_SKIP` (comma-separated, e.g. `lsp_marks,debugger`) are
/// skipped – for machines where a tool is missing or too slow.
fn skipped(name: &str) -> bool {
    let skip = std::env::var("FREYA_TDE_UI_SKIP").unwrap_or_default();
    let hit = skip.split(',').any(|s| s.trim() == name);
    if hit {
        println!("test {name} ... übersprungen (FREYA_TDE_UI_SKIP)");
    }
    hit
}

fn main() {
    // Eigene Konfiguration, damit die Fensteranordnung des Nutzers unberührt bleibt.
    let home = std::env::temp_dir().join(format!("freya-ui-{}", std::process::id()));
    // SAFETY: am Programmanfang, vor weiteren Threads.
    unsafe {
        // rustup und cargo suchen ihre Toolchains unter HOME: vorher festhalten,
        // sonst findet z. B. rust-analyzer (rustup-Platzhalter) keine.
        // (Windows nimmt USERPROFILE, das bleibt.)
        #[cfg(not(windows))]
        if let Some(old) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
            if std::env::var_os("RUSTUP_HOME").is_none() {
                std::env::set_var("RUSTUP_HOME", old.join(".rustup"));
            }
            if std::env::var_os("CARGO_HOME").is_none() {
                std::env::set_var("CARGO_HOME", old.join(".cargo"));
            }
        }
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", home.join("config"));
        // Windows liest die Konfiguration aus %APPDATA% – ohne das schrieb
        // der Test Projektliste, Sprache und Fensteranordnung des Nutzers.
        std::env::set_var("APPDATA", home.join("config"));
        // Die Prüfungen erwarten die deutschen Texte.
        std::env::set_var("FREYA_TDE_LANG", "de");
        // Git ohne die Konfiguration des Nutzers.
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        std::env::set_var("GIT_CONFIG_GLOBAL", home.join("gitconfig"));
        std::env::set_var("GIT_AUTHOR_NAME", "Test");
        std::env::set_var("GIT_AUTHOR_EMAIL", "test@example.com");
        std::env::set_var("GIT_COMMITTER_NAME", "Test");
        std::env::set_var("GIT_COMMITTER_EMAIL", "test@example.com");
        // Ein installiertes Skill-Paket ohne gültige Signatur (abgelehnt).
        std::env::set_var("FREYA_TDE_SKILL_PACK", home.join("skill-pack"));
        // Ohne Bildschirm (Xvfb) ist Software-Vulkan unzuverlässig.
        if std::env::var_os("GSK_RENDERER").is_none() {
            std::env::set_var("GSK_RENDERER", "cairo");
        }
    }
    std::fs::create_dir_all(home.join("skill-pack")).unwrap();
    std::fs::write(home.join("skill-pack/pack.json"), "{}").unwrap();
    let _app = Application::new();
    // Unter Xvfb sind Dialoge unsichtbar und warteten ewig: automatisch mit
    // „Ja“ beantworten (die Frage steht dann in stderr).
    ruf::dialog::set_automatic(Some(true));
    let ide = freya_tde::Ide::start(None);
    let surface = ide.design_surface();

    // Ein abgelehntes Skill-Paket steht unter „Probleme“ (Quelle KI).
    assert!(
        ide.problems().iter().any(|p| {
            p.source == freya_tde::problems::ProblemSource::Ai
                && p.code.as_deref() == Some("skill_pack_signature")
        }),
        "{:?}",
        ide.problems()
    );
    println!("test skill_pack_problem ... ok");

    // Palette bewaffnen und in das Formular klicken: Button wird platziert.
    ide.arm(Some(builtin::button()));
    let client = {
        let session = ide.session();
        let layout = session.layout().unwrap();
        layout.item(&name("window")).unwrap().content.unwrap()
    };
    let spot = tdr_designer::Point::new(client.center().x, client.bottom() - 5);
    mouse(&surface, MouseAction::Pressed, spot);
    mouse(&surface, MouseAction::Released, spot);
    assert_eq!(ide.session().selection(), [name("button1")]);
    assert_eq!(
        ide.inspected().map(|p| p.to_string()).as_deref(),
        Some("main_form::button1"),
        "Objektinspektor folgt der Auswahl"
    );
    println!("test place_from_palette ... ok");

    // Klick ins Leere hebt die Auswahl auf, Klick auf den Button wählt ihn.
    mouse(
        &surface,
        MouseAction::Pressed,
        tdr_designer::Point::new(2, 2),
    );
    assert!(ide.session().selection().is_empty());
    let button = ide
        .session()
        .layout()
        .unwrap()
        .rect(&name("button1"))
        .unwrap();
    mouse(&surface, MouseAction::Pressed, button.center());
    mouse(&surface, MouseAction::Released, button.center());
    assert_eq!(ide.session().selection(), [name("button1")]);
    println!("test click_selects ... ok");

    // Entf löscht, Strg+Z holt zurück.
    surface.simulate_key(KeyEvent {
        key: Key::Delete,
        modifiers: Modifiers::default(),
        text: None,
    });
    assert!(!ide.session().form().unwrap().contains(&name("button1")));
    surface.simulate_key(KeyEvent {
        key: Key::Char('z'),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
        text: None,
    });
    assert!(ide.session().form().unwrap().contains(&name("button1")));
    println!("test delete_and_undo ... ok");

    // Neue Projekte nutzen GTK 4: die Palette hat dessen Widgets, ein
    // Schalter lässt sich platzieren und erscheint mit Symbol im Designer.
    let switch = TypeRef::backend("gtk4", "Switch");
    {
        let session = ide.session();
        assert_eq!(session.document().project().backend, "gtk4");
        let items = tdr_designer::palette(session.document().registry(), "gtk4");
        assert!(
            items
                .iter()
                .any(|i| i.type_ref == switch && i.icon.as_deref() == Some("switch"))
        );
    }
    ide.arm(Some(switch.clone()));
    mouse(&surface, MouseAction::Pressed, spot);
    mouse(&surface, MouseAction::Released, spot);
    assert_eq!(ide.session().selection(), [name("switch1")]);
    // Gezeichnet wie ein Schalter: Spur und Knopf (look = "switch").
    {
        let session = ide.session();
        let (layout, primitives) = session.picture().unwrap();
        let area = layout.rect(&name("switch1")).unwrap();
        let parts = primitives
            .iter()
            .filter(|p| matches!(p, tdr_designer::Primitive::Rect { rect, radius, .. } if *radius > 4 && area.contains(rect.center())))
            .count();
        assert!(parts >= 2, "Schalter im Designer");
    }
    surface.simulate_key(KeyEvent {
        key: Key::Delete,
        modifiers: Modifiers::default(),
        text: None,
    });
    assert!(!ide.session().form().unwrap().contains(&name("switch1")));
    println!("test gtk4_palette ... ok");

    // Reiter: ein Klick auf den zweiten zeigt dessen Seite (rückgängig machbar).
    ide.run_commands(
        r#"[
        {"command": "add_widget", "form": "main_form", "parent": "window", "type": "backend:gtk4/Notebook", "name": "pages"},
        {"command": "set_property", "form": "main_form", "element": "pages", "property": "pages", "value": {"List": [{"Text": "Eins"}, {"Text": "Zwei"}]}},
        {"command": "add_widget", "form": "main_form", "parent": "pages", "type": "core/Label", "name": "first"},
        {"command": "add_widget", "form": "main_form", "parent": "pages", "type": "core/Label", "name": "second"}
    ]"#,
    )
    .unwrap();
    let visible = |n: &str| ide.session().layout().unwrap().rect(&name(n)).is_some();
    assert!(visible("first") && !visible("second"));
    let notebook = ide
        .session()
        .layout()
        .unwrap()
        .rect(&name("pages"))
        .unwrap();
    let theme = ide.session().theme().clone();
    let second_tab = tdr_designer::Point::new(
        notebook.x + theme.text_width("Eins") + 24 + 10,
        notebook.y + 10,
    );
    mouse(&surface, MouseAction::Pressed, second_tab);
    mouse(&surface, MouseAction::Released, second_tab);
    assert!(
        !visible("first") && visible("second"),
        "zweite Seite sichtbar"
    );
    assert_eq!(ide.session().selection(), [name("pages")]);
    ide.undo();
    assert!(visible("first"));
    ide.run_commands(r#"[{"command": "remove", "form": "main_form", "element": "pages"}]"#)
        .unwrap();
    println!("test notebook_tabs ... ok");

    // Größe ziehen: Formular unten rechts, Widget in absolutem Layout oben links.
    let size_of = |ide: &freya_tde::Ide| match ide
        .session()
        .form()
        .unwrap()
        .widget(&name("window"))
        .unwrap()
        .component
        .get("size")
        .map(|v| v.value.clone())
    {
        Some(tdr_core::Value::Size(s)) => (s.width, s.height),
        _ => (640, 480),
    };
    let before = size_of(&ide);
    ide.select(vec![name("window")]);
    let window = ide
        .session()
        .layout()
        .unwrap()
        .rect(&name("window"))
        .unwrap();
    let corner = tdr_designer::Point::new(window.right(), window.bottom());
    mouse(&surface, MouseAction::Pressed, corner);
    mouse(
        &surface,
        MouseAction::Moved,
        tdr_designer::Point::new(corner.x + 40, corner.y + 30),
    );
    mouse(
        &surface,
        MouseAction::Released,
        tdr_designer::Point::new(corner.x + 40, corner.y + 30),
    );
    assert_eq!(size_of(&ide), (before.0 + 40, before.1 + 30));
    ide.undo();
    assert_eq!(size_of(&ide), before);
    ide.run_commands(
        r#"[
        {"command": "add_widget", "form": "main_form", "parent": "window", "type": "core/Container", "name": "free"},
        {"command": "set_layout", "form": "main_form", "element": "free", "layout": {"kind": "Absolute", "spacing": 0, "padding": {"left": 0, "top": 0, "right": 0, "bottom": 0}}},
        {"command": "add_widget", "form": "main_form", "parent": "free", "type": "core/Button", "name": "moved"},
        {"command": "set_placement", "form": "main_form", "element": "moved", "placement": {"Absolute": {"position": {"x": 20, "y": 10}, "size": {"width": 100, "height": 30}}}}
    ]"#,
    )
    .unwrap();
    ide.select(vec![name("moved")]);
    let button = ide
        .session()
        .layout()
        .unwrap()
        .rect(&name("moved"))
        .unwrap();
    let top_left = tdr_designer::Point::new(button.x, button.y);
    mouse(&surface, MouseAction::Pressed, top_left);
    mouse(
        &surface,
        MouseAction::Moved,
        tdr_designer::Point::new(top_left.x - 10, top_left.y - 5),
    );
    mouse(
        &surface,
        MouseAction::Released,
        tdr_designer::Point::new(top_left.x - 10, top_left.y - 5),
    );
    let placement = ide
        .session()
        .form()
        .unwrap()
        .widget(&name("moved"))
        .unwrap()
        .visual
        .placement
        .clone();
    assert_eq!(placement, tdr_core::Placement::absolute(10, 5, 110, 35));
    ide.run_commands(r#"[{"command": "remove", "form": "main_form", "element": "free"}]"#)
        .unwrap();
    println!("test resize ... ok");

    // Aus der Palette ziehen und im Designer ablegen; danach im Layout die
    // Größe über den Anfasser rechts unten ändern.
    let drop_at = {
        let session = ide.session();
        let window = session
            .layout()
            .unwrap()
            .item(&name("window"))
            .unwrap()
            .content
            .unwrap();
        tdr_designer::Point::new(window.center().x, window.bottom() - 4)
    };
    let before: Vec<_> = ide
        .session()
        .form()
        .unwrap()
        .widget(&name("window"))
        .unwrap()
        .children
        .iter()
        .map(|c| c.component.name.clone())
        .collect();
    for action in [ruf::DropAction::Motion, ruf::DropAction::Drop] {
        surface.simulate_drop(ruf::DropEvent {
            action,
            x: drop_at.x,
            y: drop_at.y,
            text: Some("core/CheckBox".into()),
        });
    }
    let dropped = ide.session().selection().to_vec();
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert!(!before.contains(&dropped[0]));
    assert_eq!(
        ide.session()
            .form()
            .unwrap()
            .widget(&dropped[0])
            .unwrap()
            .component
            .type_ref,
        builtin::check_box()
    );
    let r = ide.session().layout().unwrap().rect(&dropped[0]).unwrap();
    let corner = tdr_designer::Point::new(r.right() - 1, r.bottom() - 1);
    let to = tdr_designer::Point::new(corner.x - 60, corner.y + 10);
    mouse(&surface, MouseAction::Pressed, corner);
    mouse(&surface, MouseAction::Moved, to);
    mouse(&surface, MouseAction::Released, to);
    let after = ide.session().layout().unwrap().rect(&dropped[0]).unwrap();
    assert_eq!((after.width, after.height), (r.width - 60, r.height + 10));
    // Objektinspektor: Breite in Prozent (Zeile „width_percent“ der Gruppe Platzierung).
    ide.set_layout_row(
        &dropped[0],
        "placement.width_percent",
        Some(tdr_core::Value::Int(50)),
    );
    let content = ide
        .session()
        .layout()
        .unwrap()
        .item(&name("window"))
        .unwrap()
        .content
        .unwrap();
    let half = ide.session().layout().unwrap().rect(&dropped[0]).unwrap();
    assert_eq!(half.width, content.width / 2);
    pump_until(1, || false);
    if let Some(dir) = std::env::var_os("FREYA_TDE_SHOT") {
        ide.screenshots(&std::path::Path::new(&dir).join("layout-rows"));
    }
    ide.undo();
    ide.undo();
    ide.undo();
    assert!(ide.session().form().unwrap().widget(&dropped[0]).is_none());
    println!("test palette_drop_and_layout_resize ... ok");

    // Nicht-visuelle Komponente: auf die Komponentenleiste gezogen, dort
    // per Klick gewählt (Objektinspektor), nicht auf der Formularfläche.
    let bar = ide.component_bar();
    bar.simulate_drop(ruf::DropEvent {
        action: ruf::DropAction::Drop,
        x: 10,
        y: 10,
        text: Some("pack:ws/Client".into()),
    });
    let socket = ide.session().selection().to_vec();
    assert_eq!(socket.len(), 1, "{socket:?}");
    assert!(
        ide.session()
            .form()
            .unwrap()
            .component(&socket[0])
            .is_some()
    );
    assert!(ide.session().layout().unwrap().item(&socket[0]).is_none());
    let icon = ide.session().tray().unwrap().rect(&socket[0]).unwrap();
    ide.select(Vec::new());
    mouse(&bar, MouseAction::Pressed, icon.center());
    mouse(&bar, MouseAction::Released, icon.center());
    assert_eq!(ide.session().selection(), socket.as_slice());
    pump_until(1, || false);
    if let Some(dir) = std::env::var_os("FREYA_TDE_SHOT") {
        ide.screenshots(&std::path::Path::new(&dir).join("component-bar"));
    }
    ide.undo();
    assert!(
        ide.session()
            .form()
            .unwrap()
            .component(&socket[0])
            .is_none()
    );
    println!("test component_bar ... ok");

    // Befehle als JSON (Skripte, KI).
    let count = ide
        .run_commands(
            r#"[{"command": "add_widget", "form": "main_form", "parent": "window", "type": "core/Label", "name": "hint"}]"#,
        )
        .unwrap();
    assert_eq!(count, 1);
    assert!(ide.session().form().unwrap().contains(&name("hint")));
    println!("test run_commands ... ok");

    // Hilfe → Über.
    ide.show_about();
    assert!(ide.about_window().widget().is_visible());
    assert!(freya_tde::ui::about::AboutWindow::lines()[0] == "Freya TDE");
    ide.about_window().hide();
    println!("test about ... ok");

    // Doppelklick im Designer: Handler anlegen, Code erzeugen, hinspringen.
    let project_dir = home.join("shop");
    let session = freya_tde::Session::create(
        &project_dir,
        "shop",
        "none",
        tdr_core::TypeRegistry::with_builtins(),
    )
    .unwrap();
    drop(session);
    let ide = freya_tde::Ide::start(Some(&project_dir.join("shop.ptdr")));
    let surface = ide.design_surface();
    ide.arm(Some(builtin::button()));
    let client = {
        let session = ide.session();
        let layout = session.layout().unwrap();
        layout.item(&name("window")).unwrap().content.unwrap()
    };
    let spot = tdr_designer::Point::new(client.center().x, client.bottom() - 5);
    mouse(&surface, MouseAction::Pressed, spot);
    mouse(&surface, MouseAction::Released, spot);
    let button = ide
        .session()
        .layout()
        .unwrap()
        .rect(&name("button1"))
        .unwrap();
    mouse(&surface, MouseAction::DoubleClicked, button.center());
    assert_eq!(
        ide.code_file(),
        Some(freya_tde::files::canonical(
            &project_dir.join("src/main_form.rs")
        )),
        "Code-Editor zeigt die Formulardatei"
    );
    let source = std::fs::read_to_string(project_dir.join("src/main_form.rs")).unwrap();
    assert!(source.contains("pub fn button1_click(&mut self)"));
    println!("test double_click_opens_handler ... ok");

    let mut passed = 6;

    // Projektfenster: Dateibaum und Dateioperationen (wie über das Kontextmenü).
    use freya_tde::files::{Entry, FileOp};
    fn paths(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .flat_map(|e| std::iter::once(e.path.clone()).chain(paths(&e.children)))
            .collect()
    }
    let tree = paths(&ide.project_files());
    for path in [
        "src",
        "src/main_form.rs",
        "src/main_form.ftdr",
        "Cargo.toml",
        "shop.ptdr",
    ] {
        assert!(tree.contains(&path.to_owned()), "{path} fehlt in {tree:?}");
    }
    assert!(
        !tree
            .iter()
            .any(|p| p.ends_with(".gen.rs") || p.starts_with("target"))
    );
    ide.file_op(&FileOp::NewFile {
        path: "src/util.rs".into(),
        text: "pub fn util() {}\n".into(),
    })
    .unwrap();
    assert!(paths(&ide.project_files()).contains(&"src/util.rs".to_owned()));
    ide.open_project_file("src/util.rs");
    let util = freya_tde::files::canonical(&project_dir.join("src/util.rs"));
    assert_eq!(ide.code_file().as_ref(), Some(&util));
    // Umbenennen: der offene Reiter zieht mit.
    ide.file_op(&FileOp::Rename {
        from: "src/util.rs".into(),
        to: "src/helpers.rs".into(),
    })
    .unwrap();
    let helpers = freya_tde::files::canonical(&project_dir.join("src/helpers.rs"));
    assert_eq!(ide.code_file().as_ref(), Some(&helpers));
    assert_eq!(ide.code_text(&helpers).unwrap(), "pub fn util() {}\n");
    // Projektdatei und Formulare sind geschützt.
    let refused = ide.file_op(&FileOp::Delete {
        path: "shop.ptdr".into(),
        permanent: true,
    });
    assert!(refused.is_err());
    assert!(project_dir.join("shop.ptdr").is_file());
    ide.file_op(&FileOp::Delete {
        path: "src/helpers.rs".into(),
        permanent: true,
    })
    .unwrap();
    assert_ne!(ide.code_file().as_ref(), Some(&helpers));
    assert!(!project_dir.join("src/helpers.rs").exists());
    // Eine .ftdr öffnet das Formular samt seiner .rs.
    ide.open_project_file("src/main_form.ftdr");
    assert_eq!(
        ide.code_file(),
        Some(freya_tde::files::canonical(
            &project_dir.join("src/main_form.rs")
        ))
    );
    println!("test project_files ... ok");

    // Code-Reiter: „x“ schließt, herausgezogen wird ein eigenes Fenster,
    // dessen Griff auf der Reiterleiste holt es zurück.
    for name in ["a", "b"] {
        ide.file_op(&FileOp::NewFile {
            path: format!("src/{name}.rs"),
            text: format!("pub fn {name}() {{}}\n"),
        })
        .unwrap();
        ide.open_project_file(&format!("src/{name}.rs"));
    }
    let a = freya_tde::files::canonical(&project_dir.join("src/a.rs"));
    if let Some(dir) = std::env::var_os("FREYA_TDE_SHOT").map(std::path::PathBuf::from) {
        pump_until(1, || false);
        ide.screenshots(&dir.join("code-tabs"));
    }
    let tabs = ide.code_tabs();
    let index = |tabs: &[String], name: &str| tabs.iter().position(|t| t == name).unwrap() as i32;
    let bar = ide.code_tabs_widget();
    bar.simulate_tab_detach(index(&tabs, "a.rs"));
    assert_eq!(ide.code_detached(), std::slice::from_ref(&a));
    assert!(!ide.code_tabs().contains(&"a.rs".to_owned()));
    // Der herausgelöste gilt als aktuelle Datei.
    assert_eq!(ide.code_file().as_ref(), Some(&a));
    bar.simulate_drop(ruf::DropEvent {
        action: ruf::DropAction::Drop,
        x: 10,
        y: 10,
        text: Some(format!("freya-code:{}", a.display())),
    });
    assert!(ide.code_detached().is_empty());
    assert_eq!(ide.code_tabs().last().map(String::as_str), Some("a.rs"));
    assert_eq!(ide.code_file().as_ref(), Some(&a));
    // Sortieren: a.rs auf den ersten Reiter gezogen; Reiter und Dateiliste
    // folgen, a.rs bleibt die aktuelle Datei.
    let last = ide.code_tabs().len() as i32 - 1;
    bar.simulate_tab_move(last, 0);
    assert_eq!(ide.code_tabs().first().map(String::as_str), Some("a.rs"));
    assert_eq!(ide.code_file().as_ref(), Some(&a));
    let before = ide.code_tabs().len();
    bar.simulate_tab_close(index(&ide.code_tabs(), "b.rs"));
    assert_eq!(ide.code_tabs().len(), before - 1);
    assert!(!ide.code_tabs().contains(&"b.rs".to_owned()));
    println!("test code_tabs ... ok");

    // Git: Repository anlegen, Status mit Markierungen, stagen, Commit.
    use freya_tde::git::{After, Change, GitOp};
    if std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_ok()
    {
        assert!(ide.repo().is_none());
        ide.git_init();
        assert!(ide.repo().is_some());
        let changes = ide.git_changes();
        assert_eq!(changes.get("src/main_form.rs"), Some(&Change::Untracked));
        assert!(!changes.contains_key("target"));
        ide.git_run(&GitOp::Stage { paths: vec![] }).unwrap();
        ide.git_run(&GitOp::Commit {
            message: "Initial commit".into(),
            amend: false,
            then: After::Nothing,
        })
        .unwrap();
        let status = ide.git_status().unwrap();
        // rust-analyzer legt im Hintergrund jederzeit eine Cargo.lock an.
        assert!(
            status.files.iter().all(|f| f.path == "Cargo.lock"),
            "{:?}",
            status.files
        );
        assert!(status.head.is_some());
        let log = ide.repo().unwrap().log(10).unwrap();
        assert_eq!(log[0].subject, "Initial commit");
        // Änderungsmarken im Editor: verglichen mit dem Git-Index.
        use freya_tde::git::LineChangeKind;
        let form_rs = project_dir.join("src/main_form.rs");
        ide.open_source(&form_rs, 1);
        let open = ide.code_file().unwrap();
        assert!(ide.code_line_changes(&open).is_empty());
        let text = ide.code_text(&open).unwrap();
        let mut lines: Vec<&str> = text.lines().collect();
        // Neue Zeile oben, unveränderte Zeile, dann eine geänderte Zeile.
        lines[1] = "//! geändert";
        lines.insert(0, "// neu");
        let changed = lines.join("\n") + "\n";
        assert!(ide.set_code_text(&open, &changed));
        assert!(pump_until(5, || !ide.code_line_changes(&open).is_empty()));
        let kinds: Vec<(LineChangeKind, usize)> = ide
            .code_line_changes(&open)
            .iter()
            .map(|c| (c.kind, c.line))
            .collect();
        assert_eq!(
            kinds,
            [(LineChangeKind::Added, 1), (LineChangeKind::Modified, 3)],
            "{:?}",
            ide.code_line_changes(&open)
        );
        assert!(ide.set_code_text(&open, &text));
        assert!(pump_until(5, || ide.code_line_changes(&open).is_empty()));
        println!("test git_line_changes ... ok");
        passed += 1;
        std::fs::write(project_dir.join("README.md"), "# Shop\n").unwrap();
        ide.git_refresh(false);
        assert_eq!(ide.git_changes().get("README.md"), Some(&Change::Untracked));
        ide.git_show_diff("README.md", false);
        assert!(
            ide.code_file()
                .is_some_and(|p| p.to_string_lossy().contains("diff:u:README.md"))
        );
        ide.set_graph_refs(freya_tde::git::LogRefs::All);
        assert!(
            ide.git_output().contains("> git commit -F -"),
            "{}",
            ide.git_output()
        );
        assert_eq!(
            ide.git_output(),
            ide.output().text(freya_tde::output::channel::GIT)
        );
        ide.git_show_output();
        ide.open_project_file("src/main_form.ftdr");
        println!("test git ... ok");
        passed += 1;
    } else {
        println!("test git ... übersprungen (kein git)");
    }

    // rust-analyzer: ein Fehler im Editor erscheint als Marke am Rand.
    if skipped("lsp_marks") {
    } else if std::process::Command::new(freya_tde::lsp::program())
        .arg("--version")
        .output()
        .is_ok()
    {
        let file = ide.code_file().unwrap();
        assert!(
            pump_until(120, || ide.lsp_ready()),
            "rust-analyzer startet nicht; Ausgabe:\n{}",
            ide.output().text(freya_tde::output::channel::RUST_ANALYZER)
        );
        let text = ide.code_text(&file).unwrap();
        let broken = format!("{text}\nfn broken() {{\n    let _x = ;\n}}\n");
        let line = broken.lines().count() - 1;
        let indexed_before = ide.lsp_indexed();
        assert!(ide.set_code_text(&file, &broken));
        assert!(
            pump_until(180, || ide
                .code_marks(&file)
                .iter()
                .any(|m| m.line == line && m.kind == MarkKind::Error)),
            "Fehlermarke in Zeile {line}; indiziert vor der Änderung: {indexed_before}, jetzt: {}; \
             Editor mit Fehler: {:?}; rust-analyzer hat den Fehler: {:?}; Datei: {}; \
             Marken: {:?}; Probleme: {:?}; rust-analyzer: {}",
            ide.lsp_indexed(),
            ide.code_text(&file).map(|t| t.contains("fn broken")),
            ide.lsp_document(&file).map(|t| t.contains("fn broken")),
            file.display(),
            ide.code_marks(&file)
                .iter()
                .map(|m| (m.line, m.kind))
                .collect::<Vec<_>>(),
            ide.problems(),
            ide.output()
                .text(freya_tde::output::channel::RUST_ANALYZER)
                .lines()
                .rev()
                .take(15)
                .collect::<Vec<_>>()
                .join(" | ")
        );
        // Dieselben Fehler stehen in den Problemen (Panel „Probleme“).
        let problems = ide.problems();
        assert!(
            problems.iter().any(|p| p.line == Some(line)
                && p.source == freya_tde::problems::ProblemSource::RustAnalyzer
                && p.file.as_deref() == Some(file.as_path())),
            "{problems:?}"
        );
        assert!(
            serde_json::to_string(&problems)
                .unwrap()
                .contains("rust_analyzer")
        );
        println!("test lsp_marks ... ok");
        passed += 1;
    } else {
        println!("test lsp_marks ... übersprungen (kein rust-analyzer)");
    }

    // Projekt-Manager: Unterprojekt aus Cargo.toml, öffnen, aktivieren, schließen.
    let shop = ide.active_project().expect("shop ist gespeichert");
    assert_eq!(ide.main_project().as_ref(), Some(&shop));
    let helper_dir = project_dir.join("tools/helper");
    std::fs::create_dir_all(&helper_dir).unwrap();
    std::fs::write(
        helper_dir.join("Cargo.toml"),
        "[package]\nname = \"helper\"\nrust-version = \"1.95\"\n",
    )
    .unwrap();
    let plan = ide.plan_projects_from_cargo(&helper_dir, false).unwrap();
    assert_eq!(plan[0].name, "helper");
    let written = ide.create_projects_from_cargo(&plan).unwrap();
    let helper = written[0].clone();
    ide.edit_projects(|list| list.set_parent(&helper, Some(&shop)))
        .unwrap();
    ide.open_project(&helper);
    assert_eq!(ide.active_project().as_ref(), Some(&helper));
    assert_eq!(ide.main_project().as_ref(), Some(&shop));
    let tree = ide.project_tree();
    let shop_node = tree.iter().find(|n| n.path == shop).expect("shop im Baum");
    assert!(shop_node.open);
    let helper_node = shop_node
        .children
        .iter()
        .find(|n| n.path == helper)
        .expect("helper unter shop");
    assert!(helper_node.open);
    // Nur verwaltet: Code erzeugen verweigert, die Projektdatei bleibt ohne Code.
    assert!(ide.generate_code().is_none());
    assert!(!helper_dir.join("src/main.rs").exists());
    ide.activate_project(&shop);
    assert_eq!(ide.active_project().as_ref(), Some(&shop));
    assert!(ide.open_projects().contains(&helper));
    ide.close_project(&helper);
    assert_eq!(ide.open_projects(), std::slice::from_ref(&shop));
    assert!(ide.session().document().project().generate);
    println!("test project_manager ... ok");
    passed += 1;

    // Terminal im Panel: Befehl schicken, Ergebnis lesen. Die Shell rechnet
    // bzw. ersetzt selbst – steht das Ergebnis da, lief der Befehl (nicht nur
    // das Echo der Eingabe). Windows: cmd (System-Shell, %ComSpec%).
    {
        ide.terminal_run(if cfg!(windows) {
            "echo freya-4%COMSPEC:~0,0%2"
        } else {
            "echo freya-$((40+2))"
        });
        assert!(
            pump_until(20, || ide.terminal_text().contains("freya-42")),
            "{}",
            ide.terminal_text()
        );
        println!("test terminal ... ok");
        passed += 1;

        // Zweites Terminal: eigene Shell, eigener Bildschirm.
        assert_eq!(ide.terminal_count(), 1);
        assert_eq!(ide.new_terminal(), 1);
        ide.terminal_run(if cfg!(windows) {
            "echo zwei-%COMSPEC:~0,0%2"
        } else {
            "echo zwei-$((1+1))"
        });
        assert!(
            pump_until(20, || ide.terminal_text().contains("zwei-2")),
            "{}",
            ide.terminal_text()
        );
        assert!(!ide.terminal_text().contains("freya-42"));
        assert!(ide.select_terminal(0));
        assert!(ide.terminal_text().contains("freya-42"));
        assert!(!ide.select_terminal(5));
        ide.close_terminal();
        assert_eq!(ide.terminal_count(), 1);
        assert!(ide.terminal_text().contains("zwei-2"));
        println!("test terminals ... ok");
        passed += 1;
    }

    // Debugger: Haltepunkt per Klick in den Rand, F9, Schritt, Ausdruck, Ende.
    if skipped("debugger") {
    } else if freya_tde::debug::Adapter::find().is_ok() {
        use freya_tde::debug::State;
        let demo_dir = project_dir.join("tools/dbgdemo");
        std::fs::create_dir_all(demo_dir.join("src")).unwrap();
        std::fs::write(
            demo_dir.join("Cargo.toml"),
            "[package]\nname = \"dbgdemo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        let main_rs = demo_dir.join("src/main.rs");
        std::fs::write(
            &main_rs,
            "fn main() {\n    let x = 41;\n    let y = x + 1;\n    println!(\"y = {y}\");\n}\n",
        )
        .unwrap();
        let main_rs = freya_tde::files::canonical(&main_rs);
        let plan = ide.plan_projects_from_cargo(&demo_dir, false).unwrap();
        let demo = ide.create_projects_from_cargo(&plan).unwrap()[0].clone();
        ide.open_project(&demo);
        ide.open_source(&main_rs, 1);
        ide.click_gutter(&main_rs, 3, 1);
        assert_eq!(ide.debug_settings().breakpoints.len(), 1);
        assert_eq!(ide.code_breakpoint_marks(&main_rs)[0].line, 3);
        // Zeile davor einfügen: der Haltepunkt wandert mit.
        let text = ide.code_text(&main_rs).unwrap();
        ide.set_code_text(
            &main_rs,
            &text.replacen("fn main() {\n", "fn main() {\n    // neu\n", 1),
        );
        assert_eq!(ide.debug_settings().breakpoints[0].line, 4);
        ide.set_code_text(&main_rs, &text);
        assert_eq!(ide.debug_settings().breakpoints[0].line, 3);
        ide.add_watch("x");
        ide.debug_menu("start.run");
        let stopped_at = |line| {
            ide.debug_snapshot()
                .is_some_and(|s| s.is_stopped() && s.location().is_some_and(|(_, l)| l == line))
        };
        assert!(
            pump_until(180, || stopped_at(3)),
            "{:?}\nBuild:\n{}\nProgramm:\n{}",
            ide.debug_snapshot(),
            ide.output().text(freya_tde::output::channel::BUILD),
            ide.output().text(freya_tde::output::channel::PROGRAM)
        );
        assert!(pump_until(20, || ide.code_execution_line(&main_rs) == Some(3)));
        assert!(pump_until(20, || ide.debug_snapshot().is_some_and(|s| s
            .watches[0]
            .value
            .as_deref()
            == Some("41"))));
        ide.debug_menu("start.step_over");
        assert!(
            pump_until(30, || stopped_at(4)),
            "{:?}",
            ide.debug_snapshot()
        );
        assert!(pump_until(20, || ide.code_execution_line(&main_rs) == Some(4)));
        ide.debug_evaluate("y");
        assert!(
            pump_until(20, || ide.debug_console().contains("42")),
            "{}",
            ide.debug_console()
        );
        // Bildschirmfotos zum Ansehen: FREYA_UI_SHOTS=<ordner>.
        if let Some(dir) = std::env::var_os("FREYA_UI_SHOTS") {
            ide.show_shortcuts();
            ide.show_about();
            pump_until(1, || false);
            ide.screenshots(std::path::Path::new(&dir));
            ide.about_window()
                .widget()
                .save_screenshot(std::path::Path::new(&dir).join("about.png"));
        }
        ide.debug_menu("start.run");
        assert!(pump_until(30, || ide
            .debug_snapshot()
            .is_some_and(|s| s.is_ended())));
        assert_eq!(
            ide.debug_snapshot().map(|s| s.state),
            Some(State::Ended { exit_code: Some(0) })
        );
        assert!(pump_until(20, || ide.debug_console().contains("y = 42")));
        assert!(pump_until(10, || ide
            .code_execution_line(&main_rs)
            .is_none()));
        // Die Haltepunkte bleiben für das Projekt gespeichert.
        let store = freya_tde::debug::DebugStore::load(
            &freya_tde::debug::DebugStore::default_path().unwrap(),
        );
        assert_eq!(store.get(&demo).breakpoints.len(), 1);
        // Der Editor gilt nach set_code_text als geändert; ohne Speichern
        // fragte das nächste neue Projekt (unsichtbar unter Xvfb) nach.
        ide.save_all_code().unwrap();
        println!("test debugger ... ok");
        passed += 1;
    } else {
        println!("test debugger ... übersprungen (kein lldb-dap/gdb)");
    }

    // Neues Projekt mit egui: Palette mit dessen Widgets, Platzieren klappt.
    ide.new_project_with("egui");
    {
        let session = ide.session();
        assert_eq!(session.document().project().backend, "egui");
        let items = tdr_designer::palette(session.document().registry(), "egui");
        assert!(
            items
                .iter()
                .any(|i| i.type_ref == TypeRef::backend("egui", "Slider"))
        );
        assert!(
            !items
                .iter()
                .any(|i| i.type_ref == TypeRef::backend("gtk4", "Switch"))
        );
    }
    ide.run_commands(
        r#"[{"command": "add_widget", "form": "main_form", "parent": "window", "type": "backend:egui/Slider", "name": "level"}]"#,
    )
    .unwrap();
    assert!(
        ide.session()
            .layout()
            .unwrap()
            .rect(&name("level"))
            .is_some()
    );
    ide.new_project_with("iced");
    assert_eq!(ide.session().document().project().backend, "iced");
    assert!(
        tdr_designer::palette(ide.session().document().registry(), "iced")
            .iter()
            .any(|i| i.type_ref == TypeRef::backend("iced", "PickList"))
    );
    // Slint: erst der Lizenzhinweis (die Oberfläche fragt), dann das Projekt.
    let notice = ide
        .backend_notice("slint")
        .expect("Slint hat einen Lizenzhinweis");
    assert!(
        notice.contains("Royalty-free") && notice.contains("GPLv3"),
        "{notice}"
    );
    assert_eq!(ide.backend_notice("gtk4"), None);
    ide.new_project_with_notice_accepted("slint");
    assert_eq!(ide.session().document().project().backend, "slint");
    assert!(
        tdr_designer::palette(ide.session().document().registry(), "slint")
            .iter()
            .any(|i| i.type_ref == TypeRef::backend("slint", "AboutSlint"))
    );
    ide.new_project_with_notice_accepted("iced");
    ide.new_project_with("kein_backend");
    assert_eq!(
        ide.session().document().project().backend,
        "iced",
        "unbekanntes Backend ändert nichts"
    );
    println!("test egui_iced_slint_projects ... ok");
    passed += 1;

    // Datenbank: Spalten aus der Datenbank, Verbindung testen, Fenster
    // „Datenbank“ – mit dem echten Helfer und einer SQLite-Datei.
    let helper = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target/debug")
        .join(format!("freya-tde-db{}", std::env::consts::EXE_SUFFIX));
    let lager = home.join("lager");
    let created = helper.is_file() && {
        drop(
            freya_tde::Session::create(
                &lager,
                "lager",
                "none",
                tdr_core::TypeRegistry::with_builtins(),
            )
            .unwrap(),
        );
        // Ein SQLx-Projekt: das Pack steht in der Projektdatei.
        let ptdr = lager.join("lager.ptdr");
        let mut project =
            tdr_core::ProjectFile::from_ron(&std::fs::read_to_string(&ptdr).unwrap()).unwrap();
        project.packs = vec!["tokio".into(), "sqlx".into()];
        std::fs::write(&ptdr, project.to_ron().unwrap()).unwrap();
        std::process::Command::new("sqlite3")
            .arg(lager.join("lager.db"))
            .arg(
                "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, price REAL);\
                     CREATE VIEW cheap AS SELECT id, name FROM items WHERE price < 10;",
            )
            .status()
            .is_ok_and(|s| s.success())
    };
    if created {
        use tdr_core::schema::codes;
        use tdr_designer::Command;
        let ide = freya_tde::Ide::start(Some(&lager.join("lager.ptdr")));
        let form = name("main_form");
        let set = |element: &str, property: &str, value: Value| Command::SetProperty {
            form: form.clone(),
            element: name(element),
            property: property.into(),
            value: Some(PropertyValue::new(value)),
        };
        for (type_name, element) in [("Pool", "db"), ("Query", "items")] {
            ide.apply(Command::AddComponent {
                form: form.clone(),
                type_ref: TypeRef::pack("sqlx", type_name),
                name: Some(name(element)),
            });
        }
        ide.apply(set("db", "driver", Value::Enum("Sqlite".into())));
        ide.apply(set("db", "url", Value::Text("sqlite://lager.db".into())));
        ide.apply(set("items", "pool", Value::reference(name("db"))));
        ide.apply(set(
            "items",
            "sql",
            Value::Code("\"SELECT id, name, price FROM items\"".into()),
        ));
        let pool: ComponentPath = "main_form::db".parse().unwrap();
        let items: ComponentPath = "main_form::items".parse().unwrap();
        let columns = |ide: &freya_tde::Ide| {
            ide.session()
                .document()
                .form(&form)
                .unwrap()
                .element(&name("items"))
                .unwrap()
                .component()
                .get(tdr_core::data::COLUMNS)
                .map(|v| v.value.clone())
        };

        assert!(ide.database_test(&pool).unwrap().starts_with("SQLite "));
        let (_, described) = ide.query_columns_preview(&items).unwrap();
        assert_eq!(columns(&ide), None, "Vorschau ändert nichts");
        assert_eq!(described.columns.len(), 3);
        ide.take_query_columns(&items).unwrap();
        let expected = Value::List(
            ["id: i64", "name: String", "price: Option<f64>"]
                .map(|t| Value::Text(t.into()))
                .to_vec(),
        );
        assert_eq!(columns(&ide), Some(expected.clone()));
        ide.undo();
        assert_eq!(columns(&ide), None, "rückgängig machbar");

        // Wie der Knopf im Objektinspektor: im Hintergrund.
        ide.database_job(freya_tde::ui::database_window::DbJob::Columns, &items);
        assert!(
            pump_until(20, || columns(&ide) == Some(expected.clone())),
            "Spalten im Hintergrund übernommen"
        );

        ide.show_database();
        let has = |ide: &freya_tde::Ide, id: &str| {
            fn find(items: &[TreeItem], id: &str) -> bool {
                items.iter().any(|i| i.id == id || find(&i.children, id))
            }
            find(&ide.database_tree(), id)
        };
        assert!(
            pump_until(20, || has(&ide, "table:main_form::db:main.items")),
            "{:#?}",
            ide.database_tree()
        );
        assert!(has(&ide, "table:main_form::db:main.cheap"));
        assert!(has(&ide, "table:main_form::db:main.items:price"));
        if let Some(dir) = std::env::var_os("FREYA_TDE_SHOT") {
            ide.select(vec![name("items")]);
            ide.show_window(freya_tde::desktop::window::INSPECTOR);
            pump_until(1, || false);
            ide.screenshots(std::path::Path::new(&dir));
        }

        // Fehler mit stabilem Code: Datei fehlt.
        ide.apply(set("db", "url", Value::Text("sqlite://fehlt.db".into())));
        assert_eq!(
            ide.database_test(&pool).unwrap_err().code,
            codes::CONNECT_FAILED
        );
        assert!(!lager.join("fehlt.db").exists());
        println!("test database ... ok");
        passed += 1;
    } else {
        println!("test database ... übersprungen (freya-tde-db nicht gebaut oder kein sqlite3)");
    }

    // Firebird-Server: Verbindung testen, Schema, Spalten aus der Datenbank
    // (FREYA_TDE_TEST_FIREBIRD=user:password@host:port/database).
    if let Ok(spec) = std::env::var("FREYA_TDE_TEST_FIREBIRD")
        && created
    {
        use rsfbclient::Execute;
        use tdr_designer::Command;
        let (auth, rest) = spec.split_once('@').unwrap();
        let (user, password) = auth.split_once(':').unwrap();
        let (address, database) = rest.split_once('/').unwrap();
        let (host, port) = address.split_once(':').unwrap();
        let mut builder = rsfbclient::builder_pure_rust();
        builder
            .host(host)
            .port(port.parse().unwrap())
            .db_name(database)
            .user(user)
            .pass(password);
        let mut conn = builder.connect().unwrap();
        let _ = conn.execute("DROP TABLE freya_lager", ());
        conn.execute(
            "CREATE TABLE freya_lager (id BIGINT NOT NULL PRIMARY KEY, name VARCHAR(60) NOT NULL, price NUMERIC(10, 2))",
            (),
        )
        .unwrap();
        drop(conn);
        let ptdr = lager.join("lager.ptdr");
        let mut project =
            tdr_core::ProjectFile::from_ron(&std::fs::read_to_string(&ptdr).unwrap()).unwrap();
        project.packs = vec!["tokio".into(), "sqlx".into(), "firebird".into()];
        std::fs::write(&ptdr, project.to_ron().unwrap()).unwrap();
        let ide = freya_tde::Ide::start(Some(&ptdr));
        let form = name("main_form");
        let set = |element: &str, property: &str, value: Value| Command::SetProperty {
            form: form.clone(),
            element: name(element),
            property: property.into(),
            value: Some(PropertyValue::new(value)),
        };
        for (type_name, element) in [("Connection", "fb"), ("Query", "stock")] {
            ide.apply(Command::AddComponent {
                form: form.clone(),
                type_ref: TypeRef::pack("firebird", type_name),
                name: Some(name(element)),
            });
        }
        ide.apply(set("fb", "host", Value::Text(host.into())));
        ide.apply(set("fb", "port", Value::Int(port.parse().unwrap())));
        ide.apply(set("fb", "database", Value::Text(database.into())));
        ide.apply(set("fb", "user", Value::Text(user.into())));
        ide.apply(set("fb", "password", Value::Text(password.into())));
        ide.apply(set("stock", "connection", Value::reference(name("fb"))));
        ide.apply(set(
            "stock",
            "sql",
            Value::Code("\"SELECT id, name, price FROM freya_lager\"".into()),
        ));
        let fb: ComponentPath = "main_form::fb".parse().unwrap();
        let stock: ComponentPath = "main_form::stock".parse().unwrap();
        assert!(ide.database_test(&fb).unwrap().starts_with("Firebird 5."));
        let schema = ide.database_schema(&fb).unwrap();
        let table = schema.table("freya_lager").expect("table");
        assert!(table.columns[0].primary_key);
        ide.take_query_columns(&stock).unwrap();
        let columns = ide
            .session()
            .document()
            .form(&form)
            .unwrap()
            .element(&name("stock"))
            .unwrap()
            .component()
            .get(tdr_core::data::COLUMNS)
            .map(|v| v.value.clone());
        assert_eq!(
            columns,
            Some(Value::List(
                ["id: i64", "name: String", "price: Option<f64>"]
                    .map(|t| Value::Text(t.into()))
                    .to_vec()
            ))
        );
        ide.apply(set("fb", "password", Value::Text("falsch".into())));
        assert_eq!(
            ide.database_test(&fb).unwrap_err().code,
            tdr_core::schema::codes::AUTH_FAILED
        );
        println!("test firebird ... ok");
        passed += 1;
    }

    // Redis: Schlüssel im Fenster „Datenbank“, Spalten aus der Art.
    let redis_url = std::env::var("FREYA_TDE_TEST_REDIS").ok();
    let cli = |url: &str, args: &[&str]| {
        std::process::Command::new("redis-cli")
            .arg("-u")
            .arg(url)
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    match redis_url {
        Some(url) if helper.is_file() && cli(&url, &["HSET", "freya:ui:user", "name", "Freya"]) => {
            use tdr_designer::Command;
            let dir = home.join("cache");
            drop(
                freya_tde::Session::create(
                    &dir,
                    "cache",
                    "none",
                    tdr_core::TypeRegistry::with_builtins(),
                )
                .unwrap(),
            );
            let ptdr = dir.join("cache.ptdr");
            let mut project =
                tdr_core::ProjectFile::from_ron(&std::fs::read_to_string(&ptdr).unwrap()).unwrap();
            project.packs = vec!["tokio".into(), "redis".into()];
            std::fs::write(&ptdr, project.to_ron().unwrap()).unwrap();
            let ide = freya_tde::Ide::start(Some(&ptdr));
            let form = name("main_form");
            let set = |element: &str, property: &str, value: Value| Command::SetProperty {
                form: form.clone(),
                element: name(element),
                property: property.into(),
                value: Some(PropertyValue::new(value)),
            };
            for (type_name, element) in [("Client", "redis"), ("Read", "user")] {
                ide.apply(Command::AddComponent {
                    form: form.clone(),
                    type_ref: TypeRef::pack("redis", type_name),
                    name: Some(name(element)),
                });
            }
            ide.apply(set("redis", "url", Value::Text(url.clone())));
            ide.apply(set("user", "client", Value::reference(name("redis"))));
            ide.apply(set("user", "kind", Value::Enum("Hash".into())));
            ide.apply(set("user", "key", Value::Text("freya:ui:user".into())));
            let client: ComponentPath = "main_form::redis".parse().unwrap();
            let read: ComponentPath = "main_form::user".parse().unwrap();
            let server = ide.database_test(&read).unwrap();
            assert!(
                server.starts_with("Redis ") || server.starts_with("Valkey "),
                "{server}"
            );
            let keys = ide.database_keys(&client, "freya:ui:*", 10).unwrap();
            assert_eq!(keys.keys[0].key, "freya:ui:user");
            assert_eq!(keys.keys[0].preview, ["name = Freya"]);
            ide.take_query_columns(&read).unwrap();
            let columns = ide
                .session()
                .document()
                .form(&form)
                .unwrap()
                .element(&name("user"))
                .unwrap()
                .component()
                .get(tdr_core::data::COLUMNS)
                .map(|v| v.value.clone());
            assert_eq!(
                columns,
                Some(Value::List(vec![
                    Value::Text("field: String".into()),
                    Value::Text("value: String".into())
                ]))
            );
            ide.show_database();
            let has = |ide: &freya_tde::Ide, id: &str| {
                fn find(items: &[TreeItem], id: &str) -> bool {
                    items.iter().any(|i| i.id == id || find(&i.children, id))
                }
                find(&ide.database_tree(), id)
            };
            assert!(
                pump_until(20, || has(&ide, "key:main_form::redis:freya:ui:user")),
                "{:#?}",
                ide.database_tree()
            );
            if let Some(dir) = std::env::var_os("FREYA_TDE_SHOT") {
                ide.screenshots(std::path::Path::new(&dir).join("redis").as_path());
            }
            cli(&url, &["DEL", "freya:ui:user"]);
            println!("test redis ... ok");
            passed += 1;
        }
        _ => {
            println!("test redis ... übersprungen (FREYA_TDE_TEST_REDIS, freya-tde-db, redis-cli)")
        }
    }

    // Neu-Assistent: Seiten, Vorschau, Anlegen (Programm mit SQLite und Git).
    {
        use freya_tde::wizard::{NewProject, Starter};
        let ide = freya_tde::Ide::start(None);
        ide.show_wizard();
        assert!(ide.wizard_window().widget().is_visible());
        let mut request = NewProject::program("werkstatt", &home, "gtk4");
        request.starters = vec![Starter::Database {
            driver: tdr_core::schema::Driver::Sqlite,
            url: "sqlite://werkstatt.db".into(),
        }];
        request.git = true;
        request.initial_commit = true;
        request.platforms = vec![tdr_core::Platform::Linux];
        ide.set_wizard_request(&request);
        assert_eq!(
            ide.wizard_request(),
            request,
            "Seiten geben die Beschreibung wieder"
        );
        let shots = std::env::var_os("FREYA_TDE_SHOT").map(std::path::PathBuf::from);
        for page in 0..6 {
            if let Some(dir) = &shots {
                pump_until(1, || false);
                let _ = std::fs::create_dir_all(dir);
                ide.wizard_window()
                    .widget()
                    .save_screenshot(dir.join(format!("wizard-{page}.png")));
            }
            ide.wizard_step(true);
        }
        // Größeres Fenster: der Lizenzhinweis (Seite „Oberfläche“) wächst mit.
        ide.wizard_step(false);
        ide.wizard_step(false);
        pump_until(1, || false);
        let before = ide.wizard_notice_size();
        ide.wizard_window().widget().set_size(900, 700);
        assert!(
            pump_until(5, || {
                let now = ide.wizard_notice_size();
                now.0 > before.0 + 200 && now.1 > before.1 + 150
            }),
            "Hinweis wächst mit dem Fenster: {before:?} → {:?} (Bildschirm zu klein? \
             xvfb-run -s \"-screen 0 1920x1080x24\")",
            ide.wizard_notice_size()
        );
        if let Some(dir) = &shots {
            ide.wizard_window()
                .widget()
                .save_screenshot(dir.join("wizard-large.png"));
        }
        // Firebird 5: Server und Embedded kommen unverändert aus den Seiten zurück.
        for url in [
            "firebird-embedded://data/werkstatt.fdb?user=SYSDBA",
            "firebird://SYSDBA:masterkey@localhost:3050/werkstatt",
        ] {
            let mut firebird = request.clone();
            firebird.starters = vec![Starter::Database {
                driver: tdr_core::schema::Driver::Firebird,
                url: url.into(),
            }];
            ide.set_wizard_request(&firebird);
            assert_eq!(ide.wizard_request(), firebird, "{url}");
        }
        // Bibliothek: die Seite „Oberfläche“ entfällt.
        let mut library = NewProject::library("werkzeug", &home);
        library.rust_version = request.rust_version.clone();
        ide.set_wizard_request(&library);
        assert_eq!(ide.wizard_request().kind, tdr_core::ProjectKind::Library);
        ide.set_wizard_request(&request);

        let created = ide.create_project(&ide.wizard_request()).unwrap();
        assert_eq!(created.ptdr, home.join("werkstatt/werkstatt.ptdr"));
        assert_eq!(
            freya_tde::files::canonical(&ide.session().project_dir().unwrap()),
            freya_tde::files::canonical(&home.join("werkstatt"))
        );
        let forms: Vec<String> = ide
            .session()
            .document()
            .forms()
            .iter()
            .map(|f| f.name.to_string())
            .collect();
        assert_eq!(forms, ["main_form", "services"]);
        assert!(home.join("werkstatt/.git").is_dir());
        assert!(home.join("werkstatt/src/main.rs").is_file());
        // Code vervollständigen: ein eigenes Feld kommt ins Formular (state) und ins Struct.
        let form_rs = home.join("werkstatt/src/main_form.rs");
        ide.add_state_field(&form_rs, "zaehler: i32").unwrap();
        let gen_rs = std::fs::read_to_string(home.join("werkstatt/src/main_form.gen.rs")).unwrap();
        assert!(gen_rs.contains("pub zaehler: i32"), "{gen_rs}");
        assert_eq!(
            ide.add_state_field(&form_rs, "zaehler: u8")
                .unwrap_err()
                .code,
            "form_state",
            "derselbe Name zweimal"
        );
        // Snippets: anlegen, auf dem Reiter ablegen, am Cursor einfügen (use-Zeile oben).
        ide.put_snippet(
            None,
            freya_tde::snippets::Snippet::new(
                "Gruss",
                "Sagt Hallo",
                "use std::fmt::Write;",
                "// Hallo",
            ),
        )
        .unwrap();
        ide.toggle_snippet_pinned("Gruss");
        assert_eq!(ide.snippets().pinned, ["Gruss"]);
        let lines = std::fs::read_to_string(&form_rs).unwrap().lines().count();
        ide.open_source(&form_rs, lines);
        ide.insert_snippet("Gruss").unwrap();
        let text = ide.code_text(&form_rs).unwrap();
        assert!(
            text.contains("use std::fmt::Write;") && text.contains("// Hallo"),
            "{text}"
        );
        // Werkzeug: formatieren im Hintergrund (generierte Dateien bleiben).
        ide.run_tool(freya_tde::tools::Tool::Fmt);
        assert!(pump_until(60, || !ide.tool_running()), "rustfmt läuft noch");
        if let Some(dir) = std::env::var_os("FREYA_TDE_SHOT").map(std::path::PathBuf::from) {
            pump_until(1, || false);
            ide.screenshots(&dir.join("tools"));
        }
        ide.wizard_window().hide();
        println!("test wizard ... ok");
        passed += 1;
    }

    // Einstellungen: Arbeitsverzeichnis, Darstellung, KI-Profil mit Key
    // (Schlüsselbund im Speicher); der Assistent beginnt im Arbeitsverzeichnis.
    {
        use freya_tde::settings::{MemoryStore, Settings, Theme, codes};
        let ide = freya_tde::Ide::start(None);
        ide.set_secret_store(Box::new(MemoryStore::default()));
        ide.show_settings();
        assert!(ide.settings_window().widget().is_visible());
        let work = home.join("arbeit");
        std::fs::create_dir_all(&work).unwrap();
        let mut edit = ide.settings_edit();
        edit.settings.base_dir = Some(work.clone());
        edit.settings.theme = Theme::Dark;
        edit.settings.language = freya_tde::settings::Language::English;
        ide.set_settings_edit(edit.clone());
        assert_eq!(ide.settings_edit(), edit, "Füllen ändert nichts");
        ide.settings_add_profile();
        let mut edit = ide.settings_edit();
        assert_eq!(
            edit.settings.ai.default_profile.as_deref(),
            Some("Profil 1")
        );
        edit.rename("Profil 1", "Claude").unwrap();
        edit.keys.insert("Claude".into(), Some("sk-test".into()));
        ide.set_settings_edit(edit.clone());
        let shots = std::env::var_os("FREYA_TDE_SHOT").map(std::path::PathBuf::from);
        if let Some(dir) = &shots {
            for tab in 0..2 {
                ide.settings_tab(tab);
                pump_until(1, || false);
                let _ = std::fs::create_dir_all(dir);
                ide.settings_window()
                    .widget()
                    .save_screenshot(dir.join(format!("settings-{tab}.png")));
            }
        }
        // „Abrufen“ nutzt Adresse und Key, wie sie gerade bearbeitet werden.
        let (addr, _seen) = ai_server(vec![serde_json::json!({"data": [
            {"id": "claude-b", "display_name": "Claude B"},
            {"id": "claude-a"}
        ]})]);
        let mut probe = edit.clone();
        probe.settings.ai.profiles[0].endpoint = Some(addr);
        ide.set_settings_edit(probe.clone());
        ide.settings_fetch_models();
        assert!(
            pump_until(10, || !ide.settings_models().0.is_empty()),
            "Modelle kommen an: {:?}",
            ide.settings_models()
        );
        let (models, notice) = ide.settings_models();
        assert_eq!(models, ["claude-a", "claude-b"]);
        assert!(notice.contains("2 Modelle"), "{notice}");
        // Key über http:// an einen anderen Rechner: Warnung im Fenster.
        probe.settings.ai.profiles[0].endpoint = Some("http://192.168.1.20:8000".into());
        ide.set_settings_edit(probe);
        assert!(
            ide.settings_models().1.starts_with('⚠'),
            "{:?}",
            ide.settings_models()
        );
        if let Some(dir) = &shots {
            ide.settings_tab(1);
            pump_until(1, || false);
            ide.settings_window()
                .widget()
                .save_screenshot(dir.join("settings-models.png"));
        }
        ide.set_settings_edit(edit.clone());

        // Fehlendes Arbeitsverzeichnis blockiert.
        let mut wrong = edit.clone();
        wrong.settings.base_dir = Some(home.join("gibt-es-nicht"));
        let errors = ide.update_settings(&wrong).unwrap_err();
        assert_eq!(errors[0].code, codes::BASE_DIR_MISSING);

        let settings = ide.update_settings(&edit).unwrap();
        assert_eq!(ide.settings(), settings);
        assert!(settings.ai.profile("Claude").unwrap().key_in_keyring);
        assert_eq!(ide.ai_key().as_deref(), Some("sk-test"));
        let file = Settings::file().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("sk-test"), "Key nicht in der Datei: {text}");
        assert_eq!(Settings::load_from(&file), settings);
        assert_eq!(
            ruf::dialog::default_folder().as_deref(),
            Some(work.as_path())
        );
        ide.settings_window().hide();
        ide.show_wizard();
        assert_eq!(ide.wizard_request().parent, work);
        ide.wizard_window().hide();
        let mut back = freya_tde::settings::SettingsEdit::new(&ide.settings());
        back.settings.theme = Theme::System;
        ide.update_settings(&back).unwrap();
        println!("test settings ... ok");
        passed += 1;
    }

    // Struktur und Objektinspektor als Reiter zusammenlegen und wieder trennen.
    {
        use freya_tde::desktop::window;
        let ide = freya_tde::Ide::start(None);
        // Wie früher: Projekt-Manager als Reiter im Fenster „Dateien“.
        assert_eq!(
            ide.docked()
                .get(window::PROJECT_MANAGER)
                .map(String::as_str),
            Some(window::PROJECT)
        );
        ide.show_window(window::STRUCTURE);
        ide.show_window(window::INSPECTOR);
        ide.dock_view(window::STRUCTURE, window::INSPECTOR).unwrap();
        assert_eq!(
            ide.docked().get(window::STRUCTURE).map(String::as_str),
            Some(window::INSPECTOR)
        );
        // „Struktur“ im Fenster-Menü zeigt jetzt den Reiter im Objektinspektor.
        ide.show_window(window::STRUCTURE);
        pump_until(1, || false);
        let visible: Vec<String> = ide
            .screenshots(&home.join("dock-shots"))
            .iter()
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        assert!(
            visible.contains(&window::INSPECTOR.to_owned()),
            "{visible:?}"
        );
        assert!(
            !visible.contains(&window::STRUCTURE.to_owned()),
            "{visible:?}"
        );
        if let Some(dir) = std::env::var_os("FREYA_TDE_SHOT").map(std::path::PathBuf::from) {
            ide.screenshots(&dir.join("dock"));
        }
        // Ein Fenster, das Reiter enthält, wird nicht selbst angedockt.
        assert!(ide.dock_view(window::INSPECTOR, window::STRUCTURE).is_ok());
        ide.undock_view(window::STRUCTURE);
        assert!(!ide.docked().contains_key(window::STRUCTURE));
        // Alle Werkzeugfenster: Projekt-Manager lösen, Git in den Debugger,
        // Datenbank zur Struktur; Code-Editor und Designer nicht.
        ide.undock_view(window::PROJECT_MANAGER);
        assert!(ide.docked().is_empty());
        ide.dock_view(window::GIT, window::DEBUGGER).unwrap();
        ide.dock_view(window::DATABASE, window::STRUCTURE).unwrap();
        ide.dock_view(window::PROJECT, window::AI).unwrap();
        assert_eq!(ide.docked().len(), 3);
        assert!(ide.dock_view(window::CODE, window::STRUCTURE).is_err());
        for guest in [window::GIT, window::DATABASE, window::PROJECT] {
            ide.undock_view(guest);
        }
        assert!(ide.docked().is_empty());
        pump_until(1, || false);
        let visible: Vec<String> = ide
            .screenshots(&home.join("dock-shots-2"))
            .iter()
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        assert!(
            visible.contains(&window::STRUCTURE.to_owned()),
            "{visible:?}"
        );
        println!("test dock ... ok");
        passed += 1;
    }

    // KI-Fenster: Profil per Drop-down wählen, Gespräch mit Vorschlag und
    // Übernehmen gegen einen kleinen OpenAI-kompatiblen Server.
    {
        use freya_tde::settings::{AiPermission, AiProfile, AiProvider, MemoryStore, SettingsEdit};
        use serde_json::json;
        let ide = freya_tde::Ide::start(None);
        ide.set_secret_store(Box::new(MemoryStore::default()));
        let unused = ai_server(Vec::new());
        let (addr, seen) = ai_server(vec![
            json!({"choices": [{"message": {"content": "Ich lege ihn an.", "tool_calls": [
                {"id": "r1", "type": "function", "function": {"name": "project_info", "arguments": "{}"}},
                {"id": "w1", "type": "function", "function": {"name": "designer", "arguments":
                    "{\"commands\":[{\"command\":\"add_widget\",\"form\":\"main_form\",\"parent\":\"window\",\"type\":\"core/Button\",\"name\":\"ok_button\"}]}"}}
            ]}, "finish_reason": "tool_calls"}]}),
            // Die zweite Antwort kommt gestreamt in zwei Stücken.
            json!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Erle\"}}]}\n\n\
                 data: {\"choices\":[{\"delta\":{\"content\":\"digt.\"},\"finish_reason\":\"stop\"}]}\n\n\
                 data: [DONE]\n\n"
            ),
        ]);
        let mut edit = SettingsEdit::new(&ide.settings());
        // Profile früherer Blöcke entfernen.
        for old in ide.settings().ai.profiles.iter().map(|p| p.name.clone()) {
            edit.remove(&old);
        }
        for (name, endpoint) in [("Lokal A", &unused.0), ("Lokal B", &addr)] {
            let mut p = AiProfile::new(name, AiProvider::LmStudio);
            p.endpoint = Some(format!("{endpoint}/v1"));
            p.model = "test-model".into();
            edit.settings.ai.profiles.push(p);
        }
        edit.settings.ai.show_on_new_project = false;
        ide.update_settings(&edit).unwrap();
        let parent = home.join("ki");
        std::fs::create_dir_all(&parent).unwrap();
        let created = ide
            .create_project(&freya_tde::wizard::NewProject::program(
                "kitest", &parent, "none",
            ))
            .unwrap();
        ide.show_ai();
        pump_until(1, || false);
        let (items, current) = ide.ai_profile_choices();
        assert_eq!(items.len(), 2, "{items:?}");
        assert_eq!(current.as_deref(), Some("Lokal A"));
        ide.ai_choose_profile(1);
        assert_eq!(ide.ai_profile().as_deref(), Some("Lokal B"));
        assert_eq!(
            ide.settings()
                .ai
                .projects
                .get(&created.ptdr)
                .map(String::as_str),
            Some("Lokal B"),
            "für das Projekt gemerkt"
        );
        assert_eq!(ide.ai_permission(), AiPermission::Preview);

        ide.ai_send("Füge einen OK-Knopf hinzu").unwrap();
        assert!(
            pump_until(20, || !ide.ai_pending().is_empty()),
            "Vorschlag kommt: {}",
            ide.ai_transcript()
        );
        let request = seen.recv().unwrap();
        assert_eq!(request["model"], "test-model");
        assert!(
            request["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("kitest")
        );
        assert!(ide.ai_pending()[0].summary.contains("add_widget"));
        let has_button = |ide: &freya_tde::Ide| {
            ide.session().document().forms()[0]
                .widget(&name("ok_button"))
                .is_some()
        };
        assert!(!has_button(&ide), "erst nach Übernehmen");
        if let Some(dir) = std::env::var_os("FREYA_TDE_SHOT").map(std::path::PathBuf::from) {
            ide.screenshots(&dir.join("ai"));
        }
        ide.ai_decide_all(true);
        assert!(
            pump_until(20, || ide.ai_transcript().contains("KI: Erledigt.")),
            "{}",
            ide.ai_transcript()
        );
        assert!(has_button(&ide));
        let transcript = ide.ai_transcript();
        assert!(
            transcript.contains("Du: Füge einen OK-Knopf hinzu"),
            "{transcript}"
        );
        assert!(
            transcript.contains("✓ Designer: add_widget"),
            "{transcript}"
        );
        assert_eq!(
            transcript.matches("Erledigt.").count(),
            1,
            "gestreamt, nicht doppelt: {transcript}"
        );
        let second = seen.recv().unwrap();
        let tools: Vec<&serde_json::Value> = second["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .collect();
        assert_eq!(tools.len(), 2);
        assert!(unused.1.try_recv().is_err(), "Profil A wurde nicht gefragt");

        ide.set_ai_permission(AiPermission::ReadOnly);
        assert_eq!(
            ide.settings().ai.permissions.get(&created.ptdr),
            Some(&AiPermission::ReadOnly)
        );

        // Jede KI hat ihren Verlauf, nur lokal im Projekt gespeichert.
        let project_dir = created.ptdr.parent().unwrap().to_path_buf();
        let history = freya_tde::ai::History::new(&project_dir);
        let saved = history.load("Lokal B").unwrap().expect("gespeichert");
        assert_eq!(saved.title, "Füge einen OK-Knopf hinzu");
        assert!(saved.messages.len() >= 4, "{}", saved.messages.len());
        assert!(
            saved.transcript.contains("KI: Erledigt."),
            "{}",
            saved.transcript
        );
        let ignore = std::fs::read_to_string(project_dir.join(".freya-tde/.gitignore")).unwrap();
        assert!(ignore.lines().any(|l| l == "*"));
        ide.ai_choose_profile(0);
        assert_eq!(ide.ai_profile().as_deref(), Some("Lokal A"));
        assert!(
            !ide.ai_transcript().contains("Erledigt."),
            "eigenes Gespräch: {}",
            ide.ai_transcript()
        );
        ide.ai_choose_profile(1);
        assert!(ide.ai_transcript().contains("KI: Erledigt."));

        // Übergeben: A macht mit dem Gespräch von B weiter.
        ide.ai_hand_over("Lokal A").unwrap();
        assert_eq!(ide.ai_profile().as_deref(), Some("Lokal A"));
        let transcript = ide.ai_transcript();
        assert!(
            transcript.contains("KI: Erledigt.") && transcript.contains("Lokal B —"),
            "{transcript}"
        );
        assert_eq!(
            history.load("Lokal A").unwrap().unwrap().messages,
            history.load("Lokal B").unwrap().unwrap().messages
        );
        // Neues Gespräch: das alte kommt ins Archiv und lässt sich zurückholen.
        ide.ai_new_conversation();
        assert!(
            ide.ai_transcript().trim().is_empty(),
            "{}",
            ide.ai_transcript()
        );
        let archived = ide.ai_archived();
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0].title, "Füge einen OK-Knopf hinzu");
        ide.ai_restore(&archived[0].path).unwrap();
        assert!(ide.ai_transcript().contains("Lokal B —"));
        assert!(ide.ai_archived().is_empty());
        drop(ide);

        // Projekt neu geöffnet: jede KI macht mit ihrem Kontext weiter.
        let again = freya_tde::Ide::start(None);
        again.open_project(&created.ptdr);
        again.show_ai();
        pump_until(1, || false);
        assert_eq!(again.ai_profile().as_deref(), Some("Lokal A"));
        assert!(
            again.ai_transcript().contains("Lokal B —"),
            "{}",
            again.ai_transcript()
        );
        again.ai_choose_profile(1);
        assert!(
            again
                .ai_transcript()
                .contains("Du: Füge einen OK-Knopf hinzu"),
            "{}",
            again.ai_transcript()
        );

        // Wird der Kontext knapp, fasst Freya die älteren Runden vorher zusammen.
        let (addr, seen) = ai_server(vec![
            json!({"choices": [{"message": {"content": "Gut."}, "finish_reason": "stop"}]}),
            json!({"choices": [{"message": {"content": "Ein OK-Knopf wurde angelegt."}, "finish_reason": "stop"}]}),
            json!({"choices": [{"message": {"content": "Fertig."}, "finish_reason": "stop"}]}),
        ]);
        let mut edit = SettingsEdit::new(&again.settings());
        let b = edit
            .settings
            .ai
            .profiles
            .iter_mut()
            .find(|p| p.name == "Lokal B")
            .unwrap();
        b.endpoint = Some(format!("{addr}/v1"));
        again.update_settings(&edit).unwrap();
        again.ai_send("Zweite Frage").unwrap();
        assert!(
            pump_until(20, || again.ai_transcript().contains("KI: Gut.")),
            "{}",
            again.ai_transcript()
        );
        let _ = seen.recv().unwrap();
        let mut edit = SettingsEdit::new(&again.settings());
        for p in edit.settings.ai.profiles.iter_mut() {
            p.context_tokens = Some(100);
        }
        again.update_settings(&edit).unwrap();
        again.ai_send("Dritte Frage").unwrap();
        assert!(
            pump_until(20, || again.ai_transcript().contains("KI: Fertig.")),
            "{}",
            again.ai_transcript()
        );
        let summary = seen.recv().unwrap();
        assert!(
            summary
                .get("tools")
                .is_none_or(|t| t.as_array().is_none_or(Vec::is_empty))
        );
        assert!(
            summary["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains("Developer: Füge einen OK-Knopf hinzu"),
            "{}",
            summary["messages"]
        );
        let next = seen.recv().unwrap();
        assert!(
            next["messages"][1]["content"]
                .as_str()
                .unwrap()
                .starts_with(freya_tde::ai::conversation::SUMMARY_HEADER),
            "{}",
            next["messages"]
        );
        let stored = freya_tde::ai::History::new(&project_dir)
            .load("Lokal B")
            .unwrap()
            .unwrap();
        assert!(
            stored.messages[0]
                .text()
                .contains("Ein OK-Knopf wurde angelegt.")
        );
        assert!(
            stored.transcript.contains("Du: Füge einen OK-Knopf hinzu"),
            "Fenstertext bleibt vollständig"
        );
        println!("test ai window ... ok");
        passed += 1;
    }

    // MCP: eine KI-Kommandozeile startet `freya-tde --mcp` und nutzt die
    // Werkzeuge des laufenden Freya TDE – Lesen sofort, Ändern mit Freigabe.
    {
        use serde_json::{Value, json};
        use std::io::{BufRead, BufReader, Write};
        let ide = freya_tde::Ide::start(None);
        let parent = home.join("mcp");
        std::fs::create_dir_all(&parent).unwrap();
        let created = ide
            .create_project(&freya_tde::wizard::NewProject::program(
                "mcptest", &parent, "none",
            ))
            .unwrap();
        let dir = created.ptdr.parent().unwrap().to_path_buf();
        pump_until(1, || dir.join(".freya-tde/mcp.json").exists());
        assert!(
            dir.join(".freya-tde/mcp.json").exists(),
            "Endpunkt veröffentlicht"
        );
        // Gefunden über die Datei im Projekt (Arbeitsordner = Unterordner).
        let mut helper = std::process::Command::new(env!("CARGO_BIN_EXE_freya-tde"))
            .arg("--mcp")
            .current_dir(dir.join("src"))
            .env_remove(freya_tde::mcp::ENV)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = helper.stdin.take().unwrap();
        let (tx, answers) = std::sync::mpsc::channel::<Value>();
        let stdout = helper.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx.send(serde_json::from_str(&line).unwrap());
            }
        });
        let mut send = |m: Value| writeln!(stdin, "{m}").unwrap();
        let answer = |id: i64| -> Value {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while std::time::Instant::now() < end {
                Application::process_events();
                if let Ok(a) = answers.recv_timeout(std::time::Duration::from_millis(20)) {
                    assert_eq!(a["id"], id, "{a}");
                    return a;
                }
            }
            panic!("keine Antwort auf {id}");
        };
        send(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test-cli", "version": "1"}}}),
        );
        assert_eq!(answer(1)["result"]["serverInfo"]["name"], "freya-tde");
        send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
        let tools = answer(2);
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(
            names.contains(&"project_info") && names.contains(&"designer"),
            "{names:?}"
        );
        send(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "project_info", "arguments": {}}}));
        let info = answer(3);
        assert_eq!(info["result"]["isError"], false, "{info}");
        assert!(
            info["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("mcptest")
        );
        // Ändern wartet auf die Freigabe im KI-Fenster.
        send(
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {
            "name": "designer", "arguments": {"commands": [{"command": "add_widget",
            "form": "main_form", "parent": "window", "type": "core/Button", "name": "mcp_button"}]}}}),
        );
        assert!(
            pump_until(20, || !ide.ai_pending().is_empty()),
            "{}",
            ide.ai_transcript()
        );
        assert!(ide.ai_pending()[0].summary.contains("[test-cli]"));
        assert!(
            answers.try_recv().is_err(),
            "noch keine Antwort vor der Freigabe"
        );
        let has_button = |ide: &freya_tde::Ide| {
            ide.session().document().forms()[0]
                .widget(&name("mcp_button"))
                .is_some()
        };
        assert!(!has_button(&ide));
        ide.ai_decide(Some(0), true);
        let done = answer(4);
        assert_eq!(done["result"]["isError"], false, "{done}");
        assert!(has_button(&ide));
        assert!(
            ide.ai_transcript().contains("✓ [test-cli]"),
            "{}",
            ide.ai_transcript()
        );
        // Abgelehnt: die KI bekommt einen Fehler mit Grund.
        send(
            json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
            "name": "designer", "arguments": {"commands": [{"command": "add_widget",
            "form": "main_form", "parent": "window", "type": "core/Button", "name": "nein"}]}}}),
        );
        assert!(pump_until(20, || !ide.ai_pending().is_empty()));
        ide.ai_decide(Some(0), false);
        let rejected = answer(5);
        assert_eq!(rejected["result"]["isError"], true);
        drop(send);
        // stdin zu: der Helfer endet.
        drop(stdin);
        let _ = helper.wait();
        // Ohne laufendes Freya TDE: klare Meldung.
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_freya-tde"))
            .arg("--mcp")
            .current_dir(&parent)
            .env_remove(freya_tde::mcp::ENV)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("does not run"));
        println!("test mcp ... ok");
        passed += 1;
    }

    // Claude Code als Anbieter: eine Ersatz-Kommandozeile (Python; unter
    // Windows als .cmd wie die von npm, also über `cmd /C`) spielt
    // Login-Prüfung und Ereignisstrom; die Sitzung wird gespeichert und fortgesetzt.
    if support::python().is_some() {
        use freya_tde::settings::{AiProfile, AiProvider, SettingsEdit};
        let ide = freya_tde::Ide::start(None);
        let parent = home.join("cli");
        std::fs::create_dir_all(&parent).unwrap();
        let logged_out = parent.join("logged-out");
        let source = r#"import json, os, sys
args = sys.argv[1:]
if args[:1] == ["auth"]:
    if os.path.exists(@OUT@):
        print(json.dumps({"loggedIn": False}))
    else:
        print(json.dumps({"loggedIn": True, "authMethod": "claude.ai", "email": "x@y"}))
    sys.exit(0)
prompt = sys.stdin.read().rstrip("\r\n")
resume = args[args.index("--resume") + 1] if "--resume" in args else "none"
mcp = "yes" if os.environ.get("FREYA_TDE_MCP") else "no"
def send(m):
    print(json.dumps(m), flush=True)
send({"type": "system", "subtype": "init", "session_id": "s-fake", "tools": []})
send({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t1", "name": "Read", "input": {"path": "src/main.rs"}}]}})
send({"type": "assistant", "message": {"content": [{"type": "text", "text": "Echo: %s (resume %s, mcp %s)" % (prompt, resume, mcp)}]}})
send({"type": "result", "subtype": "success", "is_error": False, "result": "ok", "session_id": "s-fake", "usage": {"input_tokens": 3, "output_tokens": 4}})
"#
        .replace("@OUT@", &support::py_str(&logged_out));
        let fake = support::fake_program(&parent, "fake-claude", &source);
        let mut edit = SettingsEdit::new(&ide.settings());
        for old in ide.settings().ai.profiles.iter().map(|p| p.name.clone()) {
            edit.remove(&old);
        }
        let mut p = AiProfile::new("Claude Code", AiProvider::ClaudeCode);
        p.endpoint = Some(fake.display().to_string());
        edit.settings.ai.profiles.push(p);
        edit.settings.ai.show_on_new_project = false;
        ide.update_settings(&edit).unwrap();
        let created = ide
            .create_project(&freya_tde::wizard::NewProject::program(
                "clitest", &parent, "none",
            ))
            .unwrap();
        ide.show_ai();
        ide.ai_send("Hallo").unwrap();
        assert!(
            pump_until(20, || ide.ai_transcript().contains("KI: Echo:")),
            "{}",
            ide.ai_transcript()
        );
        let transcript = ide.ai_transcript();
        assert!(
            transcript.contains("KI: Echo: Hallo (resume none, mcp yes)"),
            "{transcript}"
        );
        assert!(transcript.contains("· Read src/main.rs"), "{transcript}");
        assert!(pump_until(5, || !ide.ai_busy()));
        let dir = created.ptdr.parent().unwrap().to_path_buf();
        let saved = freya_tde::ai::History::new(&dir)
            .load("Claude Code")
            .unwrap()
            .unwrap();
        assert_eq!(saved.cli_session.as_deref(), Some("s-fake"));
        assert!(
            saved.messages.is_empty(),
            "den Verlauf hält die Kommandozeile"
        );
        ide.ai_send("Weiter").unwrap();
        assert!(
            pump_until(20, || ide
                .ai_transcript()
                .contains("Echo: Weiter (resume s-fake")),
            "{}",
            ide.ai_transcript()
        );
        assert!(pump_until(5, || !ide.ai_busy()));
        // Nicht angemeldet: klare Meldung, nichts gestartet.
        std::fs::write(&logged_out, "").unwrap();
        ide.ai_send("Noch etwas").unwrap();
        assert!(
            pump_until(20, || ide.ai_transcript().contains("cli_not_logged_in")),
            "{}",
            ide.ai_transcript()
        );
        assert!(!ide.ai_transcript().contains("Echo: Noch etwas"));
        // Die Anmeldung startet gleich im Terminal, die Nachricht ist wieder in der Eingabe.
        assert!(
            ide.ai_transcript()
                .contains(&format!("▶ {} auth login", fake.display())),
            "{}",
            ide.ai_transcript()
        );
        assert_eq!(ide.ai_input(), "Noch etwas");
        assert!(ide.terminal_count() >= 1);
        println!("test claude code cli ... ok");
        passed += 1;
    }

    // ACP-Agent als Anbieter: ein Ersatz-Agent (Python) antwortet gestreamt,
    // seine eigene Schreib-Anfrage lehnt Freya ab; nach einem Neustart wird
    // die Sitzung geladen.
    if let Some(python) = support::python() {
        use freya_tde::settings::{AiProfile, AiProvider, SettingsEdit};
        let parent = home.join("acp");
        std::fs::create_dir_all(&parent).unwrap();
        let agent = parent.join("fake_agent.py");
        let log = parent.join("agent.log");
        std::fs::write(
            &agent,
            format!(
                r#"import json, os, sys
log = open({log}, "a")
def send(m):
    sys.stdout.write(json.dumps(m) + "\n"); sys.stdout.flush()
for line in sys.stdin:
    m = json.loads(line); log.write(line); log.flush()
    method, i = m.get("method"), m.get("id")
    if method == "initialize":
        send({{"jsonrpc": "2.0", "id": i, "result": {{"protocolVersion": 1, "agentCapabilities": {{"loadSession": True}}, "authMethods": [{{"id": "key", "name": "API key"}}, {{"id": "term", "name": "Log in", "type": "terminal", "args": ["--login"]}}]}}}})
    elif method == "session/prompt" and os.path.exists({out}):
        send({{"jsonrpc": "2.0", "id": i, "error": {{"code": -32000, "message": "Authentication required"}}}})
    elif method == "session/new":
        send({{"jsonrpc": "2.0", "id": i, "result": {{"sessionId": "acp-1"}}}})
    elif method == "session/load":
        send({{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": "acp-1", "update": {{"sessionUpdate": "agent_message_chunk", "content": {{"type": "text", "text": "REPLAY"}}}}}}}})
        send({{"jsonrpc": "2.0", "id": i, "result": {{}}}})
    elif method == "session/prompt":
        text = m["params"]["prompt"][0]["text"]
        up = lambda u: send({{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": "acp-1", "update": u}}}})
        up({{"sessionUpdate": "agent_message_chunk", "content": {{"type": "text", "text": "Ant"}}}})
        up({{"sessionUpdate": "agent_message_chunk", "content": {{"type": "text", "text": "wort: " + text}}}})
        send({{"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": {{"sessionId": "acp-1", "toolCall": {{"toolCallId": "w", "title": "Write notes.txt", "kind": "edit"}}, "options": [{{"optionId": "y", "kind": "allow_once"}}, {{"optionId": "n", "kind": "reject_once"}}]}}}})
        log.write(sys.stdin.readline()); log.flush()
        send({{"jsonrpc": "2.0", "id": i, "result": {{"stopReason": "end_turn", "usage": {{"inputTokens": 5, "outputTokens": 6}}}}}})
"#,
                log = support::py_str(&log),
                out = support::py_str(&parent.join("logged-out"))
            ),
        )
        .unwrap();
        let ide = freya_tde::Ide::start(None);
        let mut edit = SettingsEdit::new(&ide.settings());
        for old in ide.settings().ai.profiles.iter().map(|p| p.name.clone()) {
            edit.remove(&old);
        }
        let mut p = AiProfile::new("Agent", AiProvider::Acp);
        p.endpoint = Some(format!("{python} \"{}\"", agent.display()));
        edit.settings.ai.profiles.push(p);
        edit.settings.ai.show_on_new_project = false;
        ide.update_settings(&edit).unwrap();
        let created = ide
            .create_project(&freya_tde::wizard::NewProject::program(
                "acptest", &parent, "none",
            ))
            .unwrap();
        ide.show_ai();
        ide.ai_send("Hallo").unwrap();
        assert!(
            pump_until(20, || !ide.ai_busy()
                && ide.ai_transcript().contains("Antwort")),
            "{}",
            ide.ai_transcript()
        );
        let transcript = ide.ai_transcript();
        assert!(
            transcript.contains("KI: Antwort: Hallo"),
            "gestreamt in einer Zeile: {transcript}"
        );
        assert!(transcript.contains("✗ Write notes.txt"), "{transcript}");
        let sent = std::fs::read_to_string(&log).unwrap();
        assert!(sent.contains(r#""optionId":"n""#), "abgelehnt: {sent}");
        assert!(
            sent.contains(r#""name":"freya""#),
            "Freyas MCP-Server: {sent}"
        );
        let dir = created.ptdr.parent().unwrap().to_path_buf();
        let saved = freya_tde::ai::History::new(&dir)
            .load("Agent")
            .unwrap()
            .unwrap();
        assert_eq!(saved.cli_session.as_deref(), Some("acp-1"));
        drop(ide);
        // Neu gestartet: dieselbe Sitzung wird geladen, die Wiederholung nicht gezeigt.
        let again = freya_tde::Ide::start(None);
        again.open_project(&created.ptdr);
        again.show_ai();
        again.ai_send("Weiter").unwrap();
        assert!(
            pump_until(20, || !again.ai_busy()
                && again.ai_transcript().contains("Antwort: Weiter")),
            "{}",
            again.ai_transcript()
        );
        assert!(!again.ai_transcript().contains("REPLAY"));
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .contains("session/load")
        );
        // Abgemeldet: Freya startet die Anmeldung des Agenten im Terminal (nicht den API-Key).
        std::fs::write(parent.join("logged-out"), "").unwrap();
        again.ai_send("Noch einmal").unwrap();
        assert!(
            pump_until(20, || !again.ai_busy()
                && again.ai_transcript().contains("--login")),
            "{}",
            again.ai_transcript()
        );
        assert!(
            again
                .ai_transcript()
                .contains(&format!("▶ {python} {} --login", agent.display())),
            "{}",
            again.ai_transcript()
        );
        assert_eq!(again.ai_input(), "Noch einmal");
        println!("test acp agent ... ok");
        passed += 1;
    }

    Application::process_events();
    let _ = std::fs::remove_dir_all(&home);
    println!("\ntest result: ok. {passed} passed");
}

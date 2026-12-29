//! The Firebird pack (Firebird 5 and newer): code generation for server and
//! embedded mode always; against real databases a generated egui project
//! edits a table through a data set, a data grid and a bound field (like
//! `write_back.rs`) and reads it back.
//!
//! - Server: `FREYA_TDE_TEST_FIREBIRD=user:password@host:port/database`
//!   (e.g. a `firebirdsql/firebird:5` container).
//! - Embedded: `FREYA_TDE_TEST_FIREBIRD_RUNTIME=<folder>` with the official
//!   Firebird 5 runtime (lib/libfbclient.so, plugins/, firebird.msg …); the
//!   database file is created in the temp folder.
//!
//! The first run builds egui and rsfbclient.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use tdr_core::codegen::{generate, write};
use tdr_core::data::{COLUMNS, DATA_SOURCE};
use tdr_core::pack::load_all;
use tdr_core::*;

fn name(n: &str) -> ComponentName {
    ComponentName::new(n).unwrap()
}

fn registry() -> TypeRegistry {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut registry = TypeRegistry::with_builtins();
    for dir in ["components", "widgets"] {
        let (packs, errors) = load_all(&root.join(dir));
        assert!(errors.is_empty(), "{errors:#?}");
        for pack in packs {
            pack.register(&mut registry).unwrap();
        }
    }
    registry
}

fn texts(items: &[&str]) -> Value {
    Value::List(items.iter().map(|t| Value::Text((*t).into())).collect())
}

/// How the connection is made.
enum Mode {
    Server {
        host: String,
        port: i64,
        database: String,
        user: String,
        password: String,
    },
    Embedded {
        file: PathBuf,
    },
}

/// `services` (runtime, connection, writable query on `freya_edit`) and
/// `main_form` with a data set, an editable egui grid and a bound field.
fn forms(mode: &Mode) -> Vec<Form> {
    let mut services = Form::data_module(name("services"), "egui");
    services
        .add_component(Component::new(
            name("runtime"),
            TypeRef::pack("tokio", "Runtime"),
        ))
        .unwrap();
    let connection = match mode {
        Mode::Server {
            host,
            port,
            database,
            user,
            password,
        } => Component::new(name("db"), TypeRef::pack("firebird", "Connection"))
            .with("mode", Value::Enum("Server".into()))
            .with("host", host.as_str())
            .with("port", Value::Int(*port))
            .with("database", database.as_str())
            .with("user", user.as_str())
            .with("password", password.as_str()),
        Mode::Embedded { file } => {
            Component::new(name("db"), TypeRef::pack("firebird", "Connection"))
                .with("mode", Value::Enum("Embedded".into()))
                .with("database", file.display().to_string().as_str())
                .with("create_if_missing", true)
        }
    };
    services.add_component(connection).unwrap();
    services
        .add_component(
            Component::new(name("rows"), TypeRef::pack("firebird", "Query"))
                .with("connection", Value::reference(name("db")))
                .with(
                    "sql",
                    Value::Code("\"SELECT id, name, note FROM freya_edit ORDER BY id\"".into()),
                )
                .with(
                    COLUMNS,
                    texts(&["id: i64", "name: String", "note: Option<String>"]),
                )
                .with(data::TABLE, "freya_edit")
                .with(data::KEY, "id"),
        )
        .unwrap();
    let mut main = Form::new(
        name("main_form"),
        "egui",
        Widget::new(name("window"), builtin::form()),
    );
    main.add_component(
        Component::new(name("records"), builtin::data_set())
            .with(
                data::SOURCE,
                Value::reference_on(name("services"), name("rows")),
            )
            .with(data::LOAD, Value::Enum("Manual".into()))
            .on(data::ON_POST_ERROR, HandlerName::new("failed").unwrap()),
    )
    .unwrap();
    main.add_widget(
        &name("window"),
        Widget::from_component(
            Component::new(name("grid"), TypeRef::backend("egui", "DataGrid"))
                .with(DATA_SOURCE, Value::reference(name("records")))
                .with(data::FIELDS, texts(&["name", "note"]))
                .with(data::EDITABLE, true),
        ),
    )
    .unwrap();
    main.add_widget(
        &name("window"),
        Widget::from_component(
            Component::new(name("name_edit"), builtin::edit())
                .with(data::DATA_SET, Value::reference(name("records")))
                .with(data::DATA_FIELD, "name"),
        ),
    )
    .unwrap();
    vec![services, main]
}

/// The program: create the table, then edit through the grid and print the
/// table after every step.
const MAIN_RS: &str = r#"
#[path = "app.gen.rs"]
mod app;

#[allow(dead_code)]
fn started(_app: &mut app::App) -> Result<(), app::Error> {
    Ok(())
}

/// Waits until something arrives in the form (a load or a write).
fn settle(app: &mut app::App) {
    for _ in 0..400 {
        if app.main_form.freya_take_data() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("nothing arrived");
}

fn table(runtime: &tokio::runtime::Runtime, app: &app::App) -> String {
    let rows = runtime
        .block_on(app.services.db.query("SELECT name, note FROM freya_edit ORDER BY id", vec![]))
        .unwrap();
    rows.iter()
        .map(|row| {
            let name: String = app::firebird_get(row, "name").unwrap();
            let note: Option<String> = app::firebird_get(row, "NOTE").unwrap();
            format!("{name}/{}", note.as_deref().unwrap_or("-"))
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn main() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut app = runtime.block_on(app::App::init()).unwrap();
    println!("version={}", app.services.db.engine_version().unwrap());
    let db = app.services.db.clone();
    let _ = runtime.block_on(db.execute("DROP TABLE freya_edit", vec![]));
    for statement in [
        "CREATE TABLE freya_edit (id BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, name VARCHAR(100) NOT NULL, note VARCHAR(100))",
        "INSERT INTO freya_edit (name, note) VALUES ('Apfel', 'rot')",
        "INSERT INTO freya_edit (name, note) VALUES ('Birne', 'saftig')",
    ] {
        runtime.block_on(db.execute(statement, vec![])).unwrap();
    }
    app.main_form.records_reload();
    settle(&mut app);
    println!("loaded={} field={}", app.main_form.records_rows.len(), app.main_form.name_edit.value);

    // Ändern: Name und Notiz der ersten Zeile, Enter.
    app.main_form.grid_edit_cell(0, 0, "Apfelbaum").unwrap();
    app.main_form.grid_edit_cell(0, 1, "").unwrap();
    assert!(app.main_form.grid_post());
    settle(&mut app);
    println!("updated={}", table(&runtime, &app));

    // Neu: eine Zeile anfügen, füllen, speichern (danach wird neu geladen).
    assert!(app.main_form.grid_insert());
    let last = app.main_form.records_rows.len() - 1;
    app.main_form.grid_edit_cell(last, 0, "Quitte").unwrap();
    app.main_form.grid_edit_cell(last, 1, "neu").unwrap();
    assert!(app.main_form.grid_post());
    settle(&mut app);
    settle(&mut app);
    println!("inserted={} rows={}", table(&runtime, &app), app.main_form.records_rows.len());

    // Löschen: die zweite Zeile.
    assert!(app.main_form.records_goto(Some(1)));
    println!("field={}", app.main_form.name_edit.value);
    assert!(app.main_form.grid_delete());
    settle(&mut app);
    println!("deleted={}", table(&runtime, &app));

    // Über das gebundene Feld: der Nutzer tippt in den ersten Datensatz.
    assert!(app.main_form.records_first());
    app.main_form.freya_field_name_edit("Apfel");
    assert!(app.main_form.records_post());
    settle(&mut app);
    println!("typed={}", table(&runtime, &app));
}
"#;

const FORM_RS: &str = r#"
include!("main_form.gen.rs");

impl MainForm {
    pub fn failed(&mut self, error: &str) {
        println!("error={error}");
    }
}
"#;

/// Generates the project for `mode` into a temp folder.
fn project(mode: &Mode, label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("freya-firebird-{}-{label}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let project = ProjectFile::new("firebird_test", "1.95", "egui").unwrap();
    let generation = generate(
        &project,
        &forms(mode),
        &registry(),
        &BTreeMap::<String, String>::new(),
    );
    assert!(!generation.has_errors(), "{:#?}", generation.diagnostics);
    write(&dir, &generation).unwrap();
    std::fs::write(dir.join("src/main.rs"), MAIN_RS).unwrap();
    std::fs::write(dir.join("src/main_form.rs"), FORM_RS).unwrap();
    dir
}

fn run(mode: &Mode, label: &str, env: &[(&str, PathBuf)]) {
    let dir = project(mode, label);
    let mut command = Command::new("cargo");
    command.args(["run", "--quiet"]).current_dir(&dir).env(
        "CARGO_TARGET_DIR",
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("firebird-target"),
    );
    for (key, value) in env {
        command.env(key, value);
    }
    if std::env::var_os("FREYA_TDE_CHECK_OFFLINE").is_some() {
        command.arg("--offline");
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{label}:\n{stdout}\n{stderr}");
    assert!(stdout.contains("version=5."), "{label}: {stdout}");
    for line in [
        "loaded=2 field=Apfel",
        "updated=Apfelbaum/-,Birne/saftig",
        "inserted=Apfelbaum/-,Birne/saftig,Quitte/neu rows=3",
        "field=Birne",
        "deleted=Apfelbaum/-,Quitte/neu",
        "typed=Apfel/-,Quitte/neu",
    ] {
        assert!(stdout.contains(line), "{label}: {line}\n{stdout}\n{stderr}");
    }
    assert!(!stdout.contains("error="), "{label}: {stdout}");
    println!("{label}:\n{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn generates_server_and_embedded() {
    for (mode, label) in [
        (
            Mode::Server {
                host: "localhost".into(),
                port: 3050,
                database: "employee".into(),
                user: "SYSDBA".into(),
                password: "masterkey".into(),
            },
            "gen-server",
        ),
        (
            Mode::Embedded {
                file: "data/app.fdb".into(),
            },
            "gen-embedded",
        ),
    ] {
        let dir = project(&mode, label);
        let app = std::fs::read_to_string(dir.join("src/app.gen.rs")).unwrap();
        assert!(app.contains("pub enum FirebirdPool"), "{label}");
        assert!(app.contains("firebird_version_unsupported"), "{label}");
        let call = match mode {
            Mode::Server { .. } => "FirebirdPool::server(",
            Mode::Embedded { .. } => "FirebirdPool::embedded(",
        };
        assert!(app.contains(call), "{label}");
        let cargo = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("rsfbclient"), "{cargo}");
        assert!(cargo.contains("default-features = false"), "{cargo}");
        let form = std::fs::read_to_string(dir.join("src/main_form.gen.rs")).unwrap();
        assert!(
            form.contains("UPDATE freya_edit SET name = ?, note = ? WHERE id = ?"),
            "{label}: write back with ? placeholders"
        );
        assert!(form.contains("firebird_get::<i64>"), "{label}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `user:password@host:port/database`.
fn server_from(spec: &str) -> Mode {
    let (auth, rest) = spec
        .split_once('@')
        .expect("user:password@host:port/database");
    let (user, password) = auth.split_once(':').expect("user:password");
    let (address, database) = rest.split_once('/').expect("host:port/database");
    let (host, port) = address.split_once(':').unwrap_or((address, "3050"));
    Mode::Server {
        host: host.into(),
        port: port.parse().unwrap(),
        database: database.into(),
        user: user.into(),
        password: password.into(),
    }
}

#[test]
fn server() {
    let Ok(spec) = std::env::var("FREYA_TDE_TEST_FIREBIRD") else {
        eprintln!("FREYA_TDE_TEST_FIREBIRD not set, skipped");
        return;
    };
    run(&server_from(&spec), "server", &[]);
}

#[test]
fn embedded() {
    let Some(runtime) = std::env::var_os("FREYA_TDE_TEST_FIREBIRD_RUNTIME").map(PathBuf::from)
    else {
        eprintln!("FREYA_TDE_TEST_FIREBIRD_RUNTIME not set, skipped");
        return;
    };
    let file = std::env::temp_dir().join(format!("freya-firebird-{}.fdb", std::process::id()));
    let _ = std::fs::remove_file(&file);
    run(
        &Mode::Embedded { file: file.clone() },
        "embedded",
        &[("FREYA_TDE_FIREBIRD", runtime)],
    );
    assert!(file.is_file(), "the database file was created");
    let _ = std::fs::remove_file(&file);
}

/// Firebird 4 or older is refused with `firebird_version_unsupported`
/// (`FREYA_TDE_TEST_FIREBIRD_OLD=user:password@host:port/database`).
#[test]
fn older_than_5_is_refused() {
    let Ok(spec) = std::env::var("FREYA_TDE_TEST_FIREBIRD_OLD") else {
        eprintln!("FREYA_TDE_TEST_FIREBIRD_OLD not set, skipped");
        return;
    };
    let dir = project(&server_from(&spec), "old");
    let output = Command::new("cargo")
        .args(["run", "--quiet"])
        .current_dir(&dir)
        .env(
            "CARGO_TARGET_DIR",
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("firebird-target"),
        )
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("firebird_version_unsupported: Firebird 4."),
        "{stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

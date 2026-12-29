//! The Firebird runtime end to end (`FREYA_TDE_TEST_FIREBIRD_DOWNLOAD=1`):
//! a generated program with an embedded database is built, Freya TDE puts
//! the downloaded runtime next to it, and the program runs without any
//! environment variable – it finds `<program>/firebird` itself, creates its
//! database file and works with it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use tdr_core::codegen::{generate, write};
use tdr_core::pack::load_all;
use tdr_core::*;

fn name(n: &str) -> ComponentName {
    ComponentName::new(n).unwrap()
}

fn registry() -> TypeRegistry {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut registry = TypeRegistry::with_builtins();
    let (packs, errors) = load_all(&root.join("components"));
    assert!(errors.is_empty(), "{errors:#?}");
    for pack in packs {
        pack.register(&mut registry).unwrap();
    }
    registry
}

const MAIN_RS: &str = r#"
#[path = "app.gen.rs"]
mod app;

#[allow(dead_code)]
async fn started(_app: &mut app::App) -> Result<(), app::Error> {
    Ok(())
}

fn main() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let app = runtime.block_on(app::App::init()).unwrap();
    let db = app.services.db.clone();
    println!("version={}", db.engine_version().unwrap());
    runtime
        .block_on(db.execute("CREATE TABLE note (id INTEGER, text VARCHAR(50))", vec![]))
        .unwrap();
    runtime
        .block_on(db.execute(
            "INSERT INTO note (id, text) VALUES (?, ?)",
            vec![
                rsfbclient::IntoParam::into_param(1i64),
                rsfbclient::IntoParam::into_param("Grüße".to_owned()),
            ],
        ))
        .unwrap();
    let rows = runtime
        .block_on(db.query("SELECT text FROM note", vec![]))
        .unwrap();
    let text: String = app::firebird_get(&rows[0], "text").unwrap();
    println!("text={text}");
}
"#;

#[test]
fn embedded_program_finds_its_runtime() {
    if std::env::var_os("FREYA_TDE_TEST_FIREBIRD_DOWNLOAD").is_none() {
        eprintln!("FREYA_TDE_TEST_FIREBIRD_DOWNLOAD not set, skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("freya-fb-runtime-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut services = Form::data_module(name("services"), "none");
    services
        .add_component(Component::new(
            name("runtime"),
            TypeRef::pack("tokio", "Runtime"),
        ))
        .unwrap();
    services
        .add_component(
            Component::new(name("db"), TypeRef::pack("firebird", "Connection"))
                .with("mode", Value::Enum("Embedded".into()))
                .with("database", "data/notes.fdb")
                .with("create_if_missing", true),
        )
        .unwrap();
    let forms = vec![services];
    assert!(freya_tde::firebird::needs_embedded(&forms));
    let project = ProjectFile::new("fbapp", "1.95", "none").unwrap();
    let generation = generate(&project, &forms, &registry(), &BTreeMap::new());
    assert!(!generation.has_errors(), "{:#?}", generation.diagnostics);
    write(&dir, &generation).unwrap();
    std::fs::write(dir.join("src/main.rs"), MAIN_RS).unwrap();

    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("firebird-runtime-target");
    let build = Command::new("cargo")
        .args(["build", "--quiet"])
        .current_dir(&dir)
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let exe = target
        .join("debug")
        .join(format!("fbapp{}", std::env::consts::EXE_SUFFIX));
    let pack = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../components/firebird");
    let table = freya_tde::firebird::RuntimeTable::load(&pack).unwrap();
    let installed =
        freya_tde::firebird::provide(&table, &exe, &mut freya_tde::firebird::download).unwrap();
    println!(
        "installed {} files, warnings {:?}",
        installed.files.len(),
        installed.warnings
    );
    let _ = std::fs::remove_dir_all(exe.parent().unwrap().join("data"));
    // Ohne FIREBIRD und FREYA_TDE_FIREBIRD: das Programm findet seine Laufzeit selbst.
    let run = Command::new(&exe)
        .current_dir(&dir)
        .env_remove("FIREBIRD")
        .env_remove("FREYA_TDE_FIREBIRD")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("version=5."), "{stdout}");
    assert!(stdout.contains("text=Grüße"), "{stdout}");
    assert!(
        exe.parent().unwrap().join("data/notes.fdb").is_file(),
        "database next to the program"
    );
    println!("{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

//! Data binding without building: list widgets filled from the SQLx query –
//! the generated loader, typed values, and the errors for wrong bindings.
//!
//! With `FREYA_TDE_CHECK_SQLX=1` the generated project is also checked with
//! `cargo check` (downloads SQLx; no database needed).

use std::collections::BTreeMap;
use std::path::PathBuf;

use tdr_core::codegen::{CodegenIssue, Generation, generate, write};
use tdr_core::data::{COLUMNS, DATA_SOURCE, DISPLAY_FIELD, LOAD, VALUE_FIELD};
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

/// `services`: runtime, pool, query `customers` (id, name); `main_form`: a
/// GTK drop-down bound to it.
fn forms(bind: impl Fn(Component) -> Component, with_runtime: bool) -> Vec<Form> {
    let mut services = Form::data_module(name("services"), "gtk4");
    if with_runtime {
        services
            .add_component(Component::new(
                name("runtime"),
                TypeRef::pack("tokio", "Runtime"),
            ))
            .unwrap();
    }
    services
        .add_component(
            Component::new(name("db"), TypeRef::pack("sqlx", "Pool"))
                .with("url", "postgres://localhost/shop"),
        )
        .unwrap();
    services
        .add_component(
            Component::new(name("customers"), TypeRef::pack("sqlx", "Query"))
                .with("pool", Value::reference(name("db")))
                .with(
                    "sql",
                    Value::Code("\"SELECT id, name FROM customers WHERE active = $1\"".into()),
                )
                .with("params", Value::List(vec![Value::Code("true".into())]))
                .with(
                    COLUMNS,
                    texts(&["id: i64", "name: String", "note: Option<String>"]),
                ),
        )
        .unwrap();
    let mut main = Form::new(
        name("main_form"),
        "gtk4",
        Widget::new(name("window"), builtin::form()),
    );
    main.add_widget(
        &name("window"),
        Widget::from_component(bind(
            Component::new(name("customer"), TypeRef::backend("gtk4", "DropDown")).with(
                DATA_SOURCE,
                Value::reference_on(name("services"), name("customers")),
            ),
        )),
    )
    .unwrap();
    vec![services, main]
}

fn generation(forms: &[Form]) -> Generation {
    let project = ProjectFile::new("shop", "1.99", "gtk4").unwrap();
    generate(
        &project,
        forms,
        &registry(),
        &BTreeMap::<String, String>::new(),
    )
}

fn binding_errors(generation: &Generation) -> Vec<String> {
    generation
        .diagnostics
        .iter()
        .filter_map(|d| match &d.issue {
            CodegenIssue::DataBinding { message } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn file<'g>(generation: &'g Generation, path: &str) -> &'g str {
    &generation
        .files
        .iter()
        .find(|f| f.path == path)
        .unwrap()
        .content
}

#[test]
fn list_widgets_get_binding_properties() {
    let registry = registry();
    let ty = registry.get(&TypeRef::backend("gtk4", "DropDown")).unwrap();
    for p in [DATA_SOURCE, DISPLAY_FIELD, VALUE_FIELD, LOAD] {
        assert!(ty.property(p).is_some(), "{p}");
    }
    let query = registry.get(&TypeRef::pack("sqlx", "Query")).unwrap();
    assert!(query.property(COLUMNS).is_some());
    assert!(
        query
            .provides
            .iter()
            .any(|p| p.capability.as_str() == data::ROWS)
    );
    // Widgets ohne Listen-Haken bekommen nichts.
    assert!(
        registry
            .get(&builtin::button())
            .unwrap()
            .property(DATA_SOURCE)
            .is_none()
    );
}

#[test]
fn generates_loader_with_typed_values() {
    let forms = forms(
        |c| c.with(DISPLAY_FIELD, "name").with(VALUE_FIELD, "id"),
        true,
    );
    let generation = generation(&forms);
    assert!(!generation.has_errors(), "{:#?}", generation.diagnostics);
    let form = file(&generation, "src/main_form.gen.rs");
    assert!(form.contains("pub fn customer_reload(&self)"), "{form}");
    assert!(
        form.contains("pub fn customer_selected_value(&self) -> Option<i64>"),
        "{form}"
    );
    assert!(form.contains(".bind(true)"), "{form}");
    assert!(
        form.contains("sqlx::Row::try_get::<i64, _>(row, \"id\")?"),
        "{form}"
    );
    assert!(form.contains("pub customer_values: Vec<i64>"), "{form}");
    assert!(
        form.contains("self.customer_reload();"),
        "load = Start: {form}"
    );
    let app = file(&generation, "src/app.gen.rs");
    assert!(app.contains("pub fn freya_spawn_load"), "{app}");
    assert!(
        app.contains("let main_form__customer__source = services__customers.clone();"),
        "{app}"
    );
    assert!(
        app.contains("let _runtime_guard = runtime.enter();"),
        "{app}"
    );

    // Optionale Spalte als Text; ohne Wertspalte ist der Wert der Text.
    let forms = self::forms(
        |c| {
            c.with(DISPLAY_FIELD, "note")
                .with(LOAD, Value::Enum("Manual".into()))
        },
        true,
    );
    let generation = self::generation(&forms);
    assert!(!generation.has_errors(), "{:#?}", generation.diagnostics);
    let form = file(&generation, "src/main_form.gen.rs");
    assert!(form.contains("unwrap_or_default()"), "{form}");
    assert!(form.contains("-> Option<String>"), "{form}");
    assert!(
        !form.contains("self.customer_reload();"),
        "load = Manual: {form}"
    );

    if std::env::var_os("FREYA_TDE_CHECK_SQLX").is_some() {
        // Jeder Treiber: Pool-, Query- und Zeilentyp müssen zu SQLx passen.
        for driver in ["Postgres", "MySql", "Sqlite"] {
            let dir = std::env::temp_dir()
                .join(format!("freya-sqlx-check-{driver}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let mut checked = self::forms(
                |c| c.with(DISPLAY_FIELD, "name").with(VALUE_FIELD, "id"),
                true,
            );
            checked[1]
                .add_widget(
                    &name("window"),
                    Widget::from_component(
                        Component::new(name("grid"), TypeRef::backend("gtk4", "DataGrid"))
                            .with(
                                DATA_SOURCE,
                                Value::reference_on(name("services"), name("customers")),
                            )
                            .with(VALUE_FIELD, "id"),
                    ),
                )
                .unwrap();
            checked[0]
                .component_mut(&name("db"))
                .unwrap()
                .set("driver", Value::Enum(driver.into()));
            // Typen aus anderen Crates: SQLx-Features und Crates kommen von selbst
            // dazu; Listen und Tabelle müssen sie als Text zeigen können.
            let mut columns = vec![
                "id: i64",
                "name: String",
                "note: Option<String>",
                "born: Option<chrono::NaiveDate>",
                "meta: serde_json::Value",
                "key: uuid::Uuid",
                "photo: Option<Vec<u8>>",
            ];
            if driver != "Sqlite" {
                columns.push("price: rust_decimal::Decimal");
            }
            checked[0]
                .component_mut(&name("customers"))
                .unwrap()
                .set(COLUMNS, texts(&columns));
            let generation = self::generation(&checked);
            let cargo = generation
                .files
                .iter()
                .find(|f| f.path == "Cargo.toml")
                .unwrap()
                .content
                .clone();
            for needed in ["chrono", "serde_json", "uuid", "\"json\""] {
                assert!(cargo.contains(needed), "{needed}: {cargo}");
            }
            write(&dir, &generation).unwrap();
            let status = std::process::Command::new("cargo")
                .arg("check")
                .current_dir(&dir)
                .env(
                    "CARGO_TARGET_DIR",
                    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sqlx-check-target"),
                )
                .status()
                .unwrap();
            assert!(
                status.success(),
                "cargo check of the SQLx project failed ({driver})"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[test]
fn wrong_bindings_are_reported() {
    let check = |bind: &dyn Fn(Component) -> Component, runtime: bool, expected: &str| {
        let generation = generation(&forms(bind, runtime));
        let errors = binding_errors(&generation);
        assert!(
            errors.iter().any(|e| e.contains(expected)),
            "expected {expected:?} in {errors:#?}"
        );
    };
    check(&|c| c, true, "`display_field` is empty");
    check(
        &|c| c.with(DISPLAY_FIELD, "titel"),
        true,
        "has no column `titel` (columns: id, name, note)",
    );
    check(
        &|c| c.with(DISPLAY_FIELD, "name").with(VALUE_FIELD, "key"),
        true,
        "no column `key`",
    );
    check(
        &|c| {
            c.with(DISPLAY_FIELD, "name").with(
                DATA_SOURCE,
                Value::reference_on(name("services"), name("db")),
            )
        },
        true,
        "not a data source",
    );
}

/// `main_form` gets the data set `customer_set` on `services::customers`.
fn add_set(forms: &mut [Form]) {
    forms[1]
        .add_component(
            Component::new(name("customer_set"), builtin::data_set()).with(
                data::SOURCE,
                Value::reference_on(name("services"), name("customers")),
            ),
        )
        .unwrap();
}

#[test]
fn data_grid_shows_a_data_set() {
    let mut forms = forms(|c| c.with(DISPLAY_FIELD, "name"), true);
    add_set(&mut forms);
    forms[1]
        .add_widget(
            &name("window"),
            Widget::from_component(
                Component::new(name("customer_grid"), TypeRef::backend("gtk4", "DataGrid"))
                    .with(DATA_SOURCE, Value::reference(name("customer_set")))
                    .with(data::FIELDS, texts(&["name", "note"]))
                    .with(data::HEADERS, texts(&["Kunde"]))
                    .with(VALUE_FIELD, "id"),
            ),
        )
        .unwrap();
    let generation = generation(&forms);
    assert!(!generation.has_errors(), "{:#?}", generation.diagnostics);
    let form = file(&generation, "src/main_form.gen.rs");
    assert!(form.contains("pub struct CustomerSetRow"), "{form}");
    assert!(form.contains("pub note: Option<String>"), "{form}");
    let flat: String = form.split_whitespace().collect();
    for item in [
        "pubfncustomer_set_reload(&self)",
        "pubfncustomer_set_current(&self)->Option<&CustomerSetRow>",
        "pubfncustomer_set_goto(&mutself,index:Option<usize>)->bool",
        "pubfncustomer_set_next(&mutself)->bool",
        "pubfncustomer_grid_selected_row(&self)->Option<&CustomerSetRow>",
        "pubfncustomer_grid_selected_value(&self)->Option<i64>",
        "pubfncustomer_grid_row_changed(&mutself,index:Option<usize>)",
        // Gezeigt: name und note; Titel „Kunde“, dann der Spaltenname.
        r#"vec!["Kunde".to_string(),"note".to_string()]"#,
        "row.note.as_ref().map(|v|v.to_string()).unwrap_or_default()",
        // Das DataSet lädt beim Start, nicht das Grid.
        "self.customer_set_reload();",
    ] {
        assert!(flat.contains(item), "{item}: {form}");
    }
    assert!(!flat.contains("customer_grid_reload"), "{form}");

    // Unbekannte Spalte in `fields`.
    forms[1].root.as_mut().unwrap().children[1]
        .component
        .set(data::FIELDS, texts(&["name", "plz"]));
    let errors = binding_errors(&self::generation(&forms));
    assert!(
        errors.iter().any(|e| e.contains("no column `plz`")),
        "{errors:#?}"
    );
}

#[test]
fn fields_and_navigator_follow_the_current_record() {
    let mut forms = forms(|c| c.with(DISPLAY_FIELD, "name"), true);
    add_set(&mut forms);
    let set = Value::reference(name("customer_set"));
    forms[1]
        .add_widget(
            &name("window"),
            Widget::from_component(
                Component::new(name("name_edit"), builtin::edit())
                    .with(data::DATA_SET, set.clone())
                    .with(data::DATA_FIELD, "name")
                    .on("on_change", HandlerName::new("name_typed").unwrap()),
            ),
        )
        .unwrap();
    forms[1]
        .add_widget(
            &name("window"),
            Widget::from_component(
                Component::new(name("note_label"), builtin::label())
                    .with(data::DATA_SET, set.clone())
                    .with(data::DATA_FIELD, "note"),
            ),
        )
        .unwrap();
    forms[1]
        .add_widget(
            &name("window"),
            Widget::from_component(
                Component::new(name("nav"), builtin::data_navigator())
                    .with(data::DATA_SET, set.clone())
                    .with(data::BUTTONS, texts(&["prior", "next", "post"])),
            ),
        )
        .unwrap();
    let generation = generation(&forms);
    assert!(!generation.has_errors(), "{:#?}", generation.diagnostics);
    let form = file(&generation, "src/main_form.gen.rs");
    let flat: String = form.split_whitespace().collect();
    for item in [
        // Das Feld meldet sich beim Kern, der danach den Handler des Nutzers ruft.
        "pubfnfreya_field_name_edit(&mutself,text:&str)",
        "self.customer_set_edit_field(\"name\",value.as_str())",
        "self.name_typed(text);",
        // Anzeige des aktuellen Datensatzes.
        "ifexcept!=Some(\"name_edit\")",
        "ifexcept!=Some(\"note_label\")",
        // Der Navigator wird zu Kern-Buttons mit erzeugten Handlern.
        "pubfnfreya_nav_nav_next(&mutself)",
        "let_=self.customer_set_next();",
    ] {
        assert!(flat.contains(item), "{item}: {form}");
    }
    // Nur die gewählten Knöpfe; kein Stub für die Knöpfe, aber für den Handler des Nutzers.
    assert!(form.contains("pub nav_next: gtk4::Button"), "{form}");
    assert!(form.contains("pub nav_prior: gtk4::Button"), "{form}");
    assert!(!form.contains("nav_first:"), "{form}");
    let user = file(&generation, "src/main_form.rs");
    assert!(!user.contains("freya_nav_"), "{user}");
    assert!(!user.contains("freya_field_"), "{user}");
    assert!(
        user.contains("pub fn name_typed(&mut self, text: &str)"),
        "{user}"
    );

    // Falsche Spalte, falscher Werttyp.
    let mut wrong = forms.clone();
    wrong[1].root.as_mut().unwrap().children[1]
        .component
        .set(data::DATA_FIELD, "plz");
    let errors = binding_errors(&self::generation(&wrong));
    assert!(
        errors.iter().any(|e| e.contains("no column `plz`")),
        "{errors:#?}"
    );
    let mut wrong = forms.clone();
    wrong[1]
        .add_widget(
            &name("window"),
            Widget::from_component(
                Component::new(name("active"), builtin::check_box())
                    .with(data::DATA_SET, set.clone())
                    .with(data::DATA_FIELD, "name"),
            ),
        )
        .unwrap();
    let errors = binding_errors(&self::generation(&wrong));
    assert!(
        errors.iter().any(|e| e.contains("shows bool values")),
        "{errors:#?}"
    );
}

#[test]
fn views_need_a_data_set_on_their_form() {
    let mut forms = forms(|c| c.with(DISPLAY_FIELD, "name"), true);
    // Data set in the data module, grid on the form: not yet.
    forms[0]
        .add_component(
            Component::new(name("customer_set"), builtin::data_set())
                .with(data::SOURCE, Value::reference(name("customers"))),
        )
        .unwrap();
    forms[1]
        .add_widget(
            &name("window"),
            Widget::from_component(
                Component::new(name("customer_grid"), TypeRef::backend("gtk4", "DataGrid")).with(
                    DATA_SOURCE,
                    Value::reference_on(name("services"), name("customer_set")),
                ),
            ),
        )
        .unwrap();
    let errors = binding_errors(&generation(&forms));
    assert!(
        errors.iter().any(|e| e.contains("is on another form")),
        "{errors:#?}"
    );
    // A data set without a source.
    let mut forms = self::forms(|c| c.with(DISPLAY_FIELD, "name"), true);
    forms[1]
        .add_component(Component::new(name("empty_set"), builtin::data_set()))
        .unwrap();
    let errors = binding_errors(&generation(&forms));
    assert!(
        errors.iter().any(|e| e.contains("has no `source`")),
        "{errors:#?}"
    );
}

/// `services` with `customers` writable (`table`, `key`) and `main_form` with
/// an editable grid on it; handlers for all three events.
fn editable_forms(driver: &str) -> Vec<Form> {
    let mut forms = forms(|c| c.with(DISPLAY_FIELD, "name"), true);
    forms[0]
        .component_mut(&name("db"))
        .unwrap()
        .set("driver", Value::Enum(driver.into()));
    let customers = forms[0].component_mut(&name("customers")).unwrap();
    customers.set(data::TABLE, "customers");
    customers.set(data::KEY, "id");
    customers.set(
        "sql",
        Value::Code("\"SELECT id, name, note FROM customers\"".into()),
    );
    customers.set("params", Value::List(Vec::new()));
    forms[1]
        .add_component(
            Component::new(name("customer_set"), builtin::data_set())
                .with(
                    data::SOURCE,
                    Value::reference_on(name("services"), name("customers")),
                )
                .on(data::ON_POST, HandlerName::new("customer_saving").unwrap())
                .on(
                    data::ON_DELETE,
                    HandlerName::new("customer_deleting").unwrap(),
                )
                .on(
                    data::ON_POST_ERROR,
                    HandlerName::new("customer_failed").unwrap(),
                ),
        )
        .unwrap();
    let grid = Component::new(name("customer_grid"), TypeRef::backend("gtk4", "DataGrid"))
        .with(DATA_SOURCE, Value::reference(name("customer_set")))
        .with(data::FIELDS, texts(&["name", "note"]))
        .with(data::EDITABLE, true);
    forms[1]
        .add_widget(&name("window"), Widget::from_component(grid))
        .unwrap();
    forms
}

#[test]
fn editable_data_grid_writes_back() {
    let generation = generation(&editable_forms("Postgres"));
    assert!(!generation.has_errors(), "{:#?}", generation.diagnostics);
    let form = file(&generation, "src/main_form.gen.rs");
    for method in [
        "pub fn customer_grid_edit_cell(&mut self, index: usize, column: usize, text: &str",
        "pub fn customer_grid_post(&mut self) -> bool",
        "pub fn customer_grid_cancel(&mut self)",
        "pub fn customer_grid_insert(&mut self) -> bool",
        "pub fn customer_grid_delete(&mut self) -> bool",
        "pub fn customer_grid_row_changed(&mut self, index: Option<usize>)",
    ] {
        let flat: String = form.split_whitespace().collect();
        let method: String = method.split_whitespace().collect();
        assert!(flat.contains(&method), "{method}: {form}");
    }
    assert!(form.contains("#[derive(Debug, Clone, Default)]"), "{form}");
    let flat: String = form.split_whitespace().collect();
    for sql in [
        r#""UPDATEcustomersSETname=$1,note=$2WHEREid=$3""#,
        r#""INSERTINTOcustomers(name,note)VALUES($1,$2)""#,
        r#""DELETEFROMcustomersWHEREid=$1""#,
        "self.customer_saving(&editing.row,editing.inserted)",
        "self.customer_deleting(&old)",
        "self.customer_failed(&error)",
        // Optional<String>: leer = None.
        "\"note\"=>{(iftext.is_empty(){Ok(None)}else{Ok::<String,String>(text.to_owned()).map(Some)}).map(|value|editing.row.note=value)}",
    ] {
        assert!(flat.contains(sql), "{sql}: {form}");
    }
    // Handler-Stubs mit dem Zeilentyp.
    let user: String = file(&generation, "src/main_form.rs")
        .split_whitespace()
        .collect();
    assert!(
        user.contains("pubfncustomer_saving(&mutself,row:&CustomerSetRow,inserted:bool)->bool"),
        "{user}"
    );
    assert!(
        user.contains("pubfncustomer_deleting(&mutself,row:&CustomerSetRow)->bool"),
        "{user}"
    );

    // MySQL/SQLite: `?`; ohne erzeugten Schlüssel kommt `id` ins INSERT.
    let mut forms = editable_forms("Sqlite");
    forms[0]
        .component_mut(&name("customers"))
        .unwrap()
        .set(data::GENERATED_KEY, false);
    let generation = self::generation(&forms);
    let flat: String = file(&generation, "src/main_form.gen.rs")
        .split_whitespace()
        .collect();
    assert!(
        flat.contains(r#""INSERTINTOcustomers(id,name,note)VALUES(?,?,?)""#),
        "{flat}"
    );
    assert!(
        flat.contains(r#""UPDATEcustomersSETname=?,note=?WHEREid=?""#),
        "{flat}"
    );

    // `table` ohne `key` bzw. mit unbekannter Schlüsselspalte.
    let mut forms = editable_forms("Postgres");
    forms[0]
        .component_mut(&name("customers"))
        .unwrap()
        .set(data::KEY, "");
    let errors = binding_errors(&self::generation(&forms));
    assert!(errors.iter().any(|e| e.contains("no `key`")), "{errors:#?}");
    forms[0]
        .component_mut(&name("customers"))
        .unwrap()
        .set(data::KEY, "nr");
    let errors = binding_errors(&self::generation(&forms));
    assert!(
        errors.iter().any(|e| e.contains("key column `nr`")),
        "{errors:#?}"
    );

    // Kompiliert das (mit FREYA_TDE_CHECK_SQLX=1): je Treiber, GTK-Oberfläche.
    if std::env::var_os("FREYA_TDE_CHECK_SQLX").is_some() {
        for driver in ["Postgres", "Sqlite"] {
            let dir = std::env::temp_dir()
                .join(format!("freya-edit-check-{}-{driver}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let generation = self::generation(&editable_forms(driver));
            assert!(!generation.has_errors(), "{:#?}", generation.diagnostics);
            write(&dir, &generation).unwrap();
            let mut check = std::process::Command::new("cargo");
            check.arg("check").current_dir(&dir).env(
                "CARGO_TARGET_DIR",
                PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sqlx-check-target"),
            );
            if std::env::var_os("FREYA_TDE_CHECK_OFFLINE").is_some() {
                check.arg("--offline");
            }
            let output = check.output().unwrap();
            assert!(
                output.status.success(),
                "cargo check of the editable grid failed ({driver}):\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            // Erzeugter Code ohne Warnungen (leere Handler-Stubs dürfen warnen).
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                !stderr.contains(".gen.rs"),
                "warnings in generated code ({driver}):\n{stderr}"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

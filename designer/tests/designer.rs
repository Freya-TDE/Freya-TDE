//! The designer without UI: commands, undo/redo, layout, display list, hit
//! testing, palette, inspector, saving and opening.

use std::path::PathBuf;

use tdr_core::{
    Align, ComponentName, ContainerLayout, LayoutKind, Placement, Platform, ProjectFile,
    PropertyValue, TypeRegistry, Value, builtin,
};
use tdr_designer::layout::drop_target;
use tdr_designer::*;

fn name(n: &str) -> ComponentName {
    ComponentName::new(n).unwrap()
}

fn document() -> Document {
    Document::new(
        ProjectFile::new("demo", "1.99", "plain").unwrap(),
        TypeRegistry::with_builtins(),
    )
}

/// A form "main" with a label and a button (caption "OK").
fn sample() -> Document {
    let mut doc = document();
    doc.apply(Command::AddForm {
        name: name("main"),
        data_module: false,
    })
    .unwrap();
    for type_ref in [builtin::label(), builtin::button()] {
        doc.apply(Command::AddWidget {
            form: name("main"),
            parent: name("window"),
            type_ref,
            name: None,
            index: None,
            placement: None,
        })
        .unwrap();
    }
    doc.apply(Command::SetProperty {
        form: name("main"),
        element: name("button1"),
        property: "caption".into(),
        value: Some(PropertyValue::new("OK")),
    })
    .unwrap();
    doc
}

#[test]
fn commands_choose_names_and_check_types() {
    let mut doc = sample();
    let form = doc.form(&name("main")).unwrap();
    let names: Vec<&str> = form
        .widgets()
        .iter()
        .map(|w| w.component.name.as_str())
        .collect();
    assert_eq!(names, ["window", "label1", "button1"]);
    assert_eq!(
        form.widget(&name("button1"))
            .unwrap()
            .component
            .get("caption"),
        Some(&PropertyValue::new("OK"))
    );

    // Wrong type, unknown property, unknown event, leaf as parent.
    let set = |property: &str, value: Value| Command::SetProperty {
        form: name("main"),
        element: name("button1"),
        property: property.into(),
        value: Some(PropertyValue::new(value)),
    };
    assert!(matches!(
        doc.apply(set("caption", Value::Int(1))),
        Err(CommandError::TypeMismatch { .. })
    ));
    assert!(matches!(
        doc.apply(set("nope", Value::Int(1))),
        Err(CommandError::UnknownProperty { .. })
    ));
    assert!(matches!(
        doc.apply(Command::SetEvent {
            form: name("main"),
            element: name("label1"),
            event: "on_click".into(),
            handler: None,
        }),
        Err(CommandError::UnknownEvent { .. })
    ));
    assert!(matches!(
        doc.apply(Command::AddWidget {
            form: name("main"),
            parent: name("button1"),
            type_ref: builtin::label(),
            name: None,
            index: None,
            placement: None,
        }),
        Err(CommandError::NotAContainer(_))
    ));
}

#[test]
fn undo_redo_and_atomic_batches() {
    let mut doc = sample();
    assert!(doc.is_dirty());
    let before = doc.forms().to_vec();

    // A batch that fails halfway changes nothing.
    let result = doc.apply(Command::Batch {
        commands: vec![
            Command::Rename {
                form: name("main"),
                element: name("button1"),
                new_name: name("ok_button"),
            },
            Command::Remove {
                form: name("main"),
                element: name("missing"),
            },
        ],
    });
    assert!(result.is_err());
    assert_eq!(doc.forms(), before.as_slice());

    doc.apply(Command::Rename {
        form: name("main"),
        element: name("button1"),
        new_name: name("ok_button"),
    })
    .unwrap();
    assert!(
        doc.form(&name("main"))
            .unwrap()
            .contains(&name("ok_button"))
    );
    assert!(doc.undo());
    assert_eq!(doc.forms(), before.as_slice());
    assert!(doc.redo());
    assert!(
        doc.form(&name("main"))
            .unwrap()
            .contains(&name("ok_button"))
    );
    assert!(!doc.redo());
}

#[test]
fn commands_from_json() {
    let mut doc = document();
    let script = r#"[
        {"command": "add_form", "name": "main"},
        {"command": "add_widget", "form": "main", "parent": "window", "type": "core/Edit", "name": "customer"},
        {"command": "set_property", "form": "main", "element": "customer", "property": "placeholder", "value": {"Text": "Name"}},
        {"command": "add_widget", "form": "main", "parent": "window", "type": "core/Button"},
        {"command": "set_event", "form": "main", "element": "button1", "event": "on_click", "handler": "save_clicked"},
        {"command": "move", "form": "main", "element": "button1", "parent": "window", "index": 0}
    ]"#;
    let commands: Vec<Command> = serde_json::from_str(script).unwrap();
    for command in commands {
        doc.apply(command).unwrap();
    }
    let form = doc.form(&name("main")).unwrap();
    let window = form.widget(&name("window")).unwrap();
    assert_eq!(window.children[0].component.name.as_str(), "button1");
    assert!(doc.findings().is_empty(), "{:#?}", doc.findings());

    // Errors serialize with a stable code.
    let error = doc
        .apply(serde_json::from_str(r#"{"command": "remove_form", "form": "nope"}"#).unwrap())
        .unwrap_err();
    let json = serde_json::to_value(&error).unwrap();
    assert_eq!(json["code"], "unknown_form");
}

#[test]
fn layout_stacks_children_and_stretches() {
    let mut doc = sample();
    let theme = Theme::for_platform(&Platform::Linux);
    let form = doc.form(&name("main")).unwrap();
    let layout = layout(form, doc.registry(), &theme);

    let window = layout.item(&name("window")).unwrap();
    assert_eq!(window.kind, ItemKind::Window);
    assert_eq!(
        window.rect,
        Rect::new(24, 24, 640, 480 + theme.title_bar_height)
    );
    let label = layout.rect(&name("label1")).unwrap();
    let button = layout.rect(&name("button1")).unwrap();
    // Vertical layout, theme padding and spacing, full width.
    assert_eq!(label.x, 24 + theme.padding);
    assert_eq!(label.y, 24 + theme.title_bar_height + theme.padding);
    assert_eq!(button.y, label.bottom() + theme.spacing);
    assert_eq!(label.width, 640 - 2 * theme.padding);
    assert_eq!(button.height, theme.metrics(&builtin::button()).height);

    // Stretch: the button takes the remaining height; centered alignment.
    doc.apply(Command::SetPlacement {
        form: name("main"),
        element: name("button1"),
        placement: Placement::Layout {
            stretch: 1,
            align: Align::Center,
            cell: None,
            size: tdr_core::Size::default(),
            percent: tdr_core::Size::default(),
        },
    })
    .unwrap();
    let layout = tdr_designer::layout(doc.form(&name("main")).unwrap(), doc.registry(), &theme);
    let window = layout.item(&name("window")).unwrap().content.unwrap();
    let button = layout.rect(&name("button1")).unwrap();
    assert_eq!(button.bottom(), window.bottom());
    assert!(button.width < window.width);
    assert_eq!(button.center().x, window.center().x);
}

#[test]
fn horizontal_and_grid_layouts() {
    let mut doc = sample();
    doc.apply(Command::SetLayout {
        form: name("main"),
        element: name("window"),
        layout: Some(ContainerLayout {
            kind: LayoutKind::Horizontal,
            spacing: 4,
            padding: tdr_core::Insets::all(0),
        }),
    })
    .unwrap();
    let theme = Theme::for_platform(&Platform::Windows);
    let layout = tdr_designer::layout(doc.form(&name("main")).unwrap(), doc.registry(), &theme);
    let label = layout.rect(&name("label1")).unwrap();
    let button = layout.rect(&name("button1")).unwrap();
    assert_eq!(button.x, label.right() + 4);
    assert_eq!(label.y, button.y);

    doc.apply(Command::SetLayout {
        form: name("main"),
        element: name("window"),
        layout: Some(ContainerLayout {
            kind: LayoutKind::Grid { columns: 2 },
            spacing: 0,
            padding: tdr_core::Insets::all(0),
        }),
    })
    .unwrap();
    let layout = tdr_designer::layout(doc.form(&name("main")).unwrap(), doc.registry(), &theme);
    let label = layout.rect(&name("label1")).unwrap();
    let button = layout.rect(&name("button1")).unwrap();
    // Two columns share the width.
    assert_eq!(label.width + button.width, 640);
    assert_eq!(button.x, label.right());
}

#[test]
fn display_list_hit_test_and_drop_target() {
    let doc = sample();
    let theme = Theme::for_platform(&Platform::Linux);
    let form = doc.form(&name("main")).unwrap();
    let layout = layout(form, doc.registry(), &theme);
    let primitives = render(form, &layout, doc.registry(), &theme);
    let texts: Vec<&str> = primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["main", "OK"]);
    // The display list is data an AI can read.
    let json = serde_json::to_value(&primitives).unwrap();
    assert_eq!(json[0]["kind"], "rect");

    let button = layout.rect(&name("button1")).unwrap();
    let hit = hit_test(&layout, button.center(), &[]).unwrap();
    assert_eq!(hit.element.as_str(), "button1");
    assert_eq!(hit.handle, None);
    // Handles of the selected widget win.
    let corner = Point::new(button.right(), button.bottom());
    let hit = hit_test(&layout, corner, &[name("button1")]).unwrap();
    assert_eq!(hit.handle, Some(Handle::BottomRight));
    assert_eq!(
        render_selection(&layout, &[name("button1")], &theme).len(),
        9
    );

    // Dropping between label and button inserts at index 1.
    let label = layout.rect(&name("label1")).unwrap();
    let between = Point::new(label.center().x, (label.bottom() + button.y) / 2);
    assert_eq!(
        drop_target(form, doc.registry(), &layout, between),
        Some((name("window"), 1))
    );
    assert_eq!(
        drop_target(form, doc.registry(), &layout, Point::new(1, 1)),
        None
    );
}

#[test]
fn tray_palette_and_inspector() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../components");
    let (packs, errors) = tdr_core::pack::load_all(&dir);
    assert!(errors.is_empty());
    let mut doc = sample();
    for pack in &packs {
        pack.register(doc.registry_mut()).unwrap();
    }
    let created = doc
        .apply(Command::AddComponent {
            form: name("main"),
            type_ref: tdr_core::TypeRef::pack("sqlx", "Pool"),
            name: None,
        })
        .unwrap();
    assert_eq!(created.created[0].to_string(), "main::sqlx_pool1");

    let theme = Theme::for_platform(&Platform::Linux);
    let form = doc.form(&name("main")).unwrap();
    // Nicht auf der Formularfläche, sondern in der eigenen Komponentenleiste.
    let surface = layout(form, doc.registry(), &theme);
    assert!(surface.item(&name("sqlx_pool1")).is_none());
    let bar = tray(form, &theme);
    let pool = bar.item(&name("sqlx_pool1")).unwrap();
    assert_eq!(pool.kind, ItemKind::Component);
    assert_eq!((pool.rect.y, bar.height), (0, theme.tray_height));
    assert!(
        render(form, &bar, doc.registry(), &theme)
            .iter()
            .any(|p| matches!(p, Primitive::Icon { name, .. } if name == "database"))
    );
    assert_eq!(
        hit_test(&bar, pool.rect.center(), &[]).map(|h| h.element),
        Some(name("sqlx_pool1"))
    );
    // Ein Datenmodul zeigt seine Komponenten auf der Fläche.
    doc.apply(Command::AddForm {
        name: name("data"),
        data_module: true,
    })
    .unwrap();
    doc.apply(Command::AddComponent {
        form: name("data"),
        type_ref: tdr_core::TypeRef::pack("sqlx", "Pool"),
        name: None,
    })
    .unwrap();
    let module = doc.form(&name("data")).unwrap();
    assert!(
        layout(module, doc.registry(), &theme)
            .item(&name("sqlx_pool1"))
            .is_some()
    );
    assert!(tray(module, &theme).items.is_empty());
    let form = doc.form(&name("main")).unwrap();

    let items = palette(doc.registry(), "plain");
    assert!(items.iter().all(|i| i.type_ref != builtin::form()));
    assert!(
        items
            .iter()
            .any(|i| i.type_ref.to_string() == "pack:sqlx/Pool" && !i.visual)
    );

    let rows = properties(form, &name("sqlx_pool1"), doc.registry()).unwrap();
    let url = rows.iter().find(|r| r.name == "url").unwrap();
    assert!(url.default.is_none() && url.value.is_none());
    let rows = properties(form, &name("button1"), doc.registry()).unwrap();
    let caption = rows.iter().find(|r| r.name == "caption").unwrap();
    assert_eq!(caption.effective(), Some(&Value::Text("OK".into())));
    let events = events(doc.forms(), form, &name("button1"), doc.registry()).unwrap();
    assert_eq!(events[0].name, "on_click");
    assert_eq!(
        suggest_handler(&name("button1"), "on_click").as_str(),
        "button1_click"
    );
}

#[test]
fn save_and_open() {
    let dir = std::env::temp_dir().join(format!("tdr-designer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut doc = sample();
    // Dry run first: what would be written.
    let files: Vec<String> = doc.files().unwrap().into_iter().map(|(p, _)| p).collect();
    assert_eq!(files, ["demo.ptdr", "src/main.ftdr"]);
    assert_eq!(doc.save(Some(&dir)).unwrap(), files);
    assert!(!doc.is_dirty());
    assert!(doc.save(None).unwrap().is_empty());

    let (opened, report) = Document::open(&dir.join("demo.ptdr"), &[]).unwrap();
    assert_eq!(opened.forms(), doc.forms());
    // The backend "plain" is not installed anywhere.
    assert_eq!(report.missing_packs, ["plain"]);

    // Renaming a form removes its old file on save.
    doc.apply(Command::RenameForm {
        form: name("main"),
        new_name: name("start"),
    })
    .unwrap();
    doc.save(None).unwrap();
    assert!(dir.join("src/start.ftdr").exists());
    assert!(!dir.join("src/main.ftdr").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn layout_rows_percent_and_absolute_with_anchors() {
    let mut doc = sample();
    let theme = Theme::for_platform(&Platform::Linux);
    let main = name("main");
    let form = doc.form(&main).unwrap();
    // Zeilen: Platzierung im Layout und Layout des Formulars.
    let rows = layout_rows(form, &name("label1"), true);
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert!(names.contains(&"placement.width_percent"), "{names:?}");
    assert!(names.contains(&"placement.align"));
    assert!(!names.iter().any(|n| n.starts_with("layout.")));
    let rows = layout_rows(form, &name("window"), false);
    assert!(rows.iter().all(|r| r.name.starts_with("layout.")));
    let kinds = rows.iter().find(|r| r.name == "layout.kind").unwrap();
    assert!(
        matches!(&kinds.ty, tdr_core::PropertyType::Enum(v) if !v.contains(&"Absolute".to_owned())),
        "ohne Fähigkeit des Backends kein Absolute"
    );

    // 50 % Breite: halber Inhalt des Formulars, links (Fill wirkt wie Start).
    let set = |doc: &mut Document, element: &str, row: &str, value: Value| {
        let shown = layout(doc.form(&main).unwrap(), doc.registry(), &theme);
        let command = layout_command(
            doc.form(&main).unwrap(),
            &name(element),
            row,
            Some(value),
            Some(&shown),
        )
        .unwrap();
        doc.apply(command).unwrap();
    };
    set(
        &mut doc,
        "label1",
        "placement.width_percent",
        Value::Int(50),
    );
    let shown = layout(doc.form(&main).unwrap(), doc.registry(), &theme);
    let content = shown.item(&name("window")).unwrap().content.unwrap();
    let label = shown.rect(&name("label1")).unwrap();
    assert_eq!(label.width, content.width / 2);
    assert_eq!(label.x, content.x);
    assert!(matches!(
        doc.form(&main).unwrap().widget(&name("label1")).unwrap().visual.placement,
        Placement::Layout { percent, .. } if percent.width == 50
    ));

    // Absolut: die Kinder bleiben, wo sie zu sehen waren (ein Schritt zum Rückgängigmachen).
    let button_before = shown.rect(&name("button1")).unwrap();
    set(
        &mut doc,
        "window",
        "layout.kind",
        Value::Enum("Absolute".into()),
    );
    let shown = layout(doc.form(&main).unwrap(), doc.registry(), &theme);
    assert_eq!(shown.rect(&name("button1")).unwrap(), button_before);
    let rows = layout_rows(doc.form(&main).unwrap(), &name("button1"), true);
    assert!(rows.iter().any(|r| r.name == "placement.anchor_right"));

    // Anker rechts unten: Formular breiter und höher → der Knopf wandert mit.
    set(
        &mut doc,
        "button1",
        "placement.anchor_left",
        Value::Bool(false),
    );
    set(
        &mut doc,
        "button1",
        "placement.anchor_right",
        Value::Bool(true),
    );
    let widget = doc
        .form(&main)
        .unwrap()
        .widget(&name("button1"))
        .unwrap()
        .clone();
    let Placement::Absolute {
        position,
        size,
        anchors,
    } = widget.visual.placement
    else {
        panic!("absolut erwartet");
    };
    assert_eq!(anchors, tdr_core::Anchors::new(false, true, true, false));
    // Ankermarken: oben und rechts je eine Linie zum Rand des Inhalts (mit Nadel).
    let shown = layout(doc.form(&main).unwrap(), doc.registry(), &theme);
    let marks =
        tdr_designer::render_anchors(doc.form(&main).unwrap(), &shown, &[name("button1")], &theme);
    let lines: Vec<_> = marks
        .iter()
        .filter_map(|p| match p {
            Primitive::Line { from, to, .. } => Some((*from, *to)),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 2, "{marks:?}");
    let content = shown.item(&name("window")).unwrap().content.unwrap();
    assert!(
        lines.iter().any(|(_, to)| to.x == content.right()),
        "{lines:?}"
    );
    assert!(lines.iter().any(|(_, to)| to.y == content.y), "{lines:?}");
    // Nicht gewählt: keine Marken.
    assert!(tdr_designer::render_anchors(doc.form(&main).unwrap(), &shown, &[], &theme).is_empty());
    let design = doc
        .form(&main)
        .unwrap()
        .root
        .as_ref()
        .unwrap()
        .design_area();
    let wider = tdr_core::Size {
        width: design.width + 100,
        height: design.height + 40,
    };
    let (moved, same) = anchors.apply(position, size, design, wider);
    assert_eq!(moved.x, position.x + 100);
    assert_eq!(moved.y, position.y);
    assert_eq!(same, size);

    // Zurück in den Fluss.
    assert!(doc.undo());
    assert!(doc.undo());
    assert!(doc.undo());
    assert!(
        !doc.form(&main)
            .unwrap()
            .widget(&name("button1"))
            .unwrap()
            .visual
            .placement
            .is_absolute()
    );
    // Unbekannte Zeile und falscher Typ: stabile Codes.
    let form = doc.form(&main).unwrap();
    let error = layout_command(form, &name("label1"), "placement.nope", None, None).unwrap_err();
    assert_eq!(serde_json::to_value(&error).unwrap()["code"], "unknown_row");
    let error = layout_command(
        form,
        &name("label1"),
        "placement.width",
        Some(Value::Bool(true)),
        None,
    )
    .unwrap_err();
    assert_eq!(
        serde_json::to_value(&error).unwrap()["code"],
        "invalid_value"
    );
}

/// Becoming absolute keeps the children where they are on every theme –
/// Windows draws containers without a layout with 10 px padding instead of
/// 12, and the children used to jump by the difference.
#[test]
fn absolute_keeps_children_in_place_on_every_theme() {
    for platform in [Platform::Linux, Platform::Windows, Platform::MacOs] {
        let mut doc = sample();
        let theme = Theme::for_platform(&platform);
        let main = name("main");
        let before = layout(doc.form(&main).unwrap(), doc.registry(), &theme);
        let command = layout_command(
            doc.form(&main).unwrap(),
            &name("window"),
            "layout.kind",
            Some(Value::Enum("Absolute".into())),
            Some(&before),
        )
        .unwrap();
        doc.apply(command).unwrap();
        let after = layout(doc.form(&main).unwrap(), doc.registry(), &theme);
        for child in ["label1", "button1"] {
            assert_eq!(
                after.rect(&name(child)),
                before.rect(&name(child)),
                "{platform:?}: {child}"
            );
        }
    }
}

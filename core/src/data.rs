//! Data binding: data sets, grids, bound fields and navigators (like Delphi's
//! `TDataSet`, `TDBGrid`, `TDBEdit` and `TDBNavigator`), and list widgets
//! filled from a data source (like `TDBLookupComboBox` with `TQuery`).
//!
//! A **data set** (`core/DataSet`, capability [`SET`]) loads the rows of its
//! `source` and keeps the **current record** and the record being edited.
//! Data grids (`data_source`), bound fields (`data_set`, `data_field`) and
//! navigators (`core/DataNavigator`) show and move that one record; the
//! generator writes `<set>_first/prior/next/last/goto`, `<set>_current`,
//! `<set>_edit_field`, `<set>_post`, `<set>_cancel`, `<set>_insert`,
//! `<set>_delete` and `<set>_reload`, and calls the data set's events
//! `on_move`, `on_post`, `on_delete` and `on_post_error`. A widget type is
//! bindable when it has a [`FieldSpec`](crate::FieldSpec) (`[component.field]`,
//! `[extend.field]`).
//!
//! A **data source** is a component type with a [`DataSpec`](crate::component_type::DataSpec) (e.g. the SQLx
//! `Query`): it provides the capability [`ROWS`] and has the property
//! `columns` – one entry per column, `name: Type` (e.g. `id: i64`,
//! `name: String`). A **list widget** (drop-down, list box …, a
//! [`ListSpec`](crate::component_type::ListSpec)) is a lookup list filled
//! straight from a data source; a **data grid** ([`TableSpec`](crate::TableSpec))
//! and a **bound field** show a data set. They get the properties
//!
//! | Property | On | Meaning |
//! |---|---|---|
//! | `data_source` | lists | reference to a data source (`data.rows`) |
//! | `data_source` | grids | reference to a data set (`data.set`) |
//! | `display_field` | lists | column shown as text |
//! | `fields`, `headers` | grids | columns shown (empty = all) and their titles |
//! | `value_field` | lists, grids | column with the key (lists: empty = the text) |
//! | `load` | lists, data sets | `Start` (load when the form opens) or `Manual` |
//! | `editable` | grids | cells can be edited |
//! | `data_set`, `data_field` | fields, navigators | the data set and the column shown |
//! | `source`, `read_only` | data sets | the data source; no editing |
//!
//! **Editing** (like Delphi's `TDataSet`): the data set keeps the record
//! being edited in a buffer; it is saved (posted) when another record
//! becomes the current one, with Enter in a grid or `<set>_post`; Esc or
//! `<set>_cancel` discards it. The data set's events are `on_move`,
//! `on_post` (`row`, `inserted`; `false` keeps the record in editing),
//! `on_delete` (`false` keeps the record) and `on_post_error`. If the data
//! source can write (its pack gives `update`/`insert`/`delete`) and has
//! `table` and `key` (key columns, comma-separated), the records are also
//! written automatically; with `generated_key` the key columns are left out
//! of `INSERT` (the database assigns them) and the rows are loaded again.
//!
//! Per data set the generator writes a row struct `<Set>Row` with all
//! columns; a grid gets `<grid>_edit_cell`, `_post`, `_cancel`, `_insert`,
//! `_delete`, `_row_changed` (all forwarded to the data set) and
//! `<grid>_selected_row()`; a list gets `<list>_reload()` and
//! `<list>_selected_value()`. The backend only says how rows are shown, how
//! the selection is read and set, and how a value goes into a field.
//!
//! ```
//! use tdr_core::data::parse_columns;
//!
//! let columns = parse_columns(&["id: i64".into(), "name: String".into()]).unwrap();
//! assert_eq!(columns[1].name, "name");
//! assert_eq!(columns[1].rust_type, "String");
//! assert!(parse_columns(&["id".into()]).is_err());
//! ```

use serde::Serialize;

use crate::capability::Capability;
use crate::component_type::ComponentType;
use crate::property::PropertyDef;
use crate::value::{PropertyType, Value};

/// The capability of a data set (`core/DataSet`).
pub const SET: &str = "data.set";
/// Bound fields: the data set and the column shown.
pub const DATA_SET: &str = "data_set";
pub const DATA_FIELD: &str = "data_field";
/// Data set: its data source, `read_only`, and the event after moving.
pub const SOURCE: &str = "source";
pub const READ_ONLY: &str = "read_only";
pub const ON_MOVE: &str = "on_move";
/// Navigator: the buttons shown and their captions.
pub const BUTTONS: &str = "buttons";
pub const CAPTIONS: &str = "captions";

/// The buttons of a navigator: name, symbol, text, tooltip, data set method.
/// The symbols come from character sets every system font has in plain
/// (not emoji) form – Windows drew ⏮/⏭ as colored emoji, and U+FE0E (text
/// presentation) made GTK show boxes on Windows and nothing on macOS; ◄/►
/// differ in size on macOS. On Windows ◀/▶ and ↻ come out small (Segoe UI).
pub const NAVIGATOR_BUTTONS: [(&str, &str, &str, &str, &str); 10] = [
    ("first", "|◀", "First", "First record", "first"),
    ("prior", "◀", "Prior", "Previous record", "prior"),
    ("next", "▶", "Next", "Next record", "next"),
    ("last", "▶|", "Last", "Last record", "last"),
    ("insert", "+", "New", "New record", "insert"),
    ("delete", "−", "Delete", "Delete the record", "delete"),
    ("edit", "✎", "Edit", "Edit the record", "edit"),
    ("post", "✓", "Save", "Save the changes", "post"),
    ("cancel", "✕", "Cancel", "Discard the changes", "cancel"),
    ("refresh", "↻", "Reload", "Load the rows again", "reload"),
];

/// The capability of a data source.
pub const ROWS: &str = "data.rows";
/// Property of a data source with its columns.
pub const COLUMNS: &str = "columns";
/// Properties of a list widget.
pub const DATA_SOURCE: &str = "data_source";
pub const DISPLAY_FIELD: &str = "display_field";
pub const VALUE_FIELD: &str = "value_field";
pub const LOAD: &str = "load";
/// Properties of a table widget (besides `data_source`, `value_field`, `load`).
pub const FIELDS: &str = "fields";
pub const HEADERS: &str = "headers";
/// Table widgets: cells can be edited, rows added and deleted.
pub const EDITABLE: &str = "editable";
/// Events of an editable table widget.
pub const ON_POST: &str = "on_post";
pub const ON_DELETE: &str = "on_delete";
pub const ON_POST_ERROR: &str = "on_post_error";
/// Properties of a data source that can write rows back.
pub const TABLE: &str = "table";
pub const KEY: &str = "key";
pub const GENERATED_KEY: &str = "generated_key";

/// One column of a data source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Column {
    pub name: String,
    /// Rust type, e.g. `i64`, `String`, `Option<String>`.
    pub rust_type: String,
}

/// Parses `name: Type` entries.
pub fn parse_columns(items: &[String]) -> Result<Vec<Column>, String> {
    items
        .iter()
        .filter(|item| !item.trim().is_empty())
        .map(|item| {
            let (name, ty) = item
                .split_once(':')
                .ok_or_else(|| format!("column {item:?} needs a type: `name: Type`"))?;
            let (name, ty) = (name.trim(), ty.trim());
            if !crate::name::is_rust_identifier(name) || ty.is_empty() {
                return Err(format!("column {item:?}: expected `name: Type`"));
            }
            if syn::parse_str::<syn::Type>(ty).is_err() {
                return Err(format!("column {name}: {ty:?} is not a Rust type"));
            }
            Ok(Column {
                name: name.to_owned(),
                rust_type: ty.to_owned(),
            })
        })
        .collect()
}

/// The texts of a list value (other items are skipped).
pub fn texts(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|v| match v {
                Value::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn rows_capability() -> Capability {
    Capability::new(ROWS).expect("valid capability")
}

/// The capability of a data set.
pub fn set_capability() -> Capability {
    Capability::new(SET).expect("valid capability")
}

/// Adds what a data source or list widget needs (called when a pack is
/// loaded): `columns` and the capability for sources, the binding
/// properties for list widgets. Existing definitions are kept.
pub fn complete(ty: &mut ComponentType) {
    let add = |ty: &mut ComponentType, def: PropertyDef| {
        if ty.property(&def.name).is_none() {
            ty.properties.push(def);
        }
    };
    if ty.data.is_some() {
        add(
            ty,
            PropertyDef::new(
                COLUMNS,
                PropertyType::List(Box::new(PropertyType::Text)),
                Value::List(Vec::new()),
            )
            .with_category("Data")
            .with_description("Columns of a row: `name: Type`, e.g. `id: i64`, `name: String`"),
        );
        if ty
            .data
            .as_ref()
            .is_some_and(crate::component_type::DataSpec::writable)
        {
            add(
                ty,
                PropertyDef::new(TABLE, PropertyType::Text, "")
                    .with_category("Data")
                    .with_description(
                        "Table edited rows are written to (empty = only the events of the grid)",
                    ),
            );
            add(
                ty,
                PropertyDef::new(KEY, PropertyType::Text, "")
                    .with_category("Data")
                    .with_description("Key columns of `table`, comma-separated (e.g. `id`)"),
            );
            add(
                ty,
                PropertyDef::new(GENERATED_KEY, PropertyType::Bool, true)
                    .with_category("Data")
                    .with_description(
                        "The database assigns the key: INSERT leaves the key columns out",
                    ),
            );
        }
        if !ty.provides.iter().any(|p| p.capability.as_str() == ROWS) {
            ty.provides.push(crate::capability::Provide {
                capability: rows_capability(),
                description: "Rows for list widgets".into(),
            });
        }
    }
    let list = ty.list.is_some();
    let table = ty.table.is_some();
    if list {
        add(
            ty,
            PropertyDef::new(
                DATA_SOURCE,
                PropertyType::Reference(Some(rows_capability())),
                Value::Reference(None),
            )
            .with_category("Data")
            .with_description("Fill it from this data source (e.g. a query)"),
        );
    } else if table {
        add(
            ty,
            PropertyDef::new(
                DATA_SOURCE,
                PropertyType::Reference(Some(set_capability())),
                Value::Reference(None),
            )
            .with_category("Data")
            .with_description("Show the rows of this data set (its current record is selected)"),
        );
    }
    if ty.field.is_some() {
        add(
            ty,
            PropertyDef::new(
                DATA_SET,
                PropertyType::Reference(Some(set_capability())),
                Value::Reference(None),
            )
            .with_category("Data")
            .with_description("Show a column of this data set's current record"),
        );
        add(
            ty,
            PropertyDef::new(DATA_FIELD, PropertyType::Text, "")
                .with_category("Data")
                .with_description("The column shown (and edited) – see `data_set`"),
        );
    }
    if list {
        add(
            ty,
            PropertyDef::new(DISPLAY_FIELD, PropertyType::Text, "")
                .with_category("Data")
                .with_description("Column shown as text"),
        );
    }
    if table {
        add(
            ty,
            PropertyDef::new(
                FIELDS,
                PropertyType::List(Box::new(PropertyType::Text)),
                Value::List(Vec::new()),
            )
            .with_category("Data")
            .with_description("Columns shown, in this order (empty = all columns of the source)"),
        );
        add(
            ty,
            PropertyDef::new(
                HEADERS,
                PropertyType::List(Box::new(PropertyType::Text)),
                Value::List(Vec::new()),
            )
            .with_category("Data")
            .with_description(
                "Column titles, one per shown column (missing ones: the column name)",
            ),
        );
        add(
            ty,
            PropertyDef::new(EDITABLE, PropertyType::Bool, false)
                .with_category("Data")
                .with_description(
                    "Cells can be edited (Enter or another row saves, Esc discards); \
                     the data set saves the record",
                ),
        );
    }
    if list || table {
        add(
            ty,
            PropertyDef::new(VALUE_FIELD, PropertyType::Text, "")
                .with_category("Data")
                .with_description(
                    "Column with the key, see `<name>_selected_value()` (lists: empty = the text)",
                ),
        );
    }
    if list {
        add(ty, load_property());
    }
}

/// `load`: when a list or data set loads its rows.
pub fn load_property() -> PropertyDef {
    PropertyDef::new(
        LOAD,
        PropertyType::Enum(vec!["Start".into(), "Manual".into()]),
        Value::Enum("Start".into()),
    )
    .with_category("Data")
    .with_description("Start: load when the form opens; Manual: call `<name>_reload()`")
}

/// The data set type `core/DataSet`: rows of a data source, the current
/// record and the record being edited.
pub fn data_set_type(type_ref: crate::TypeRef) -> ComponentType {
    use crate::event::EventDef;
    let row = "&{{ name | pascal }}Row";
    let mut ty = ComponentType::new(type_ref, crate::component_type::TypeKind::NonVisual)
        .with_icon("dataset")
        .with_category("Data")
        .with_description(
            "Rows of a data source with a current record; grids, bound fields and navigators show it",
        )
        .with_property(
            PropertyDef::new(
                SOURCE,
                PropertyType::Reference(Some(rows_capability())),
                Value::Reference(None),
            )
            .with_category("Data")
            .with_description("The data source (e.g. a query) the rows come from"),
        )
        .with_property(load_property())
        .with_property(
            PropertyDef::new(READ_ONLY, PropertyType::Bool, false)
                .with_category("Data")
                .with_description("The records cannot be edited, added or deleted"),
        )
        .with_event(
            EventDef::new(ON_MOVE)
                .with_param("index", "Option<usize>")
                .with_description("The current record changed (`None` = no rows)"),
        )
        .with_event(
            EventDef::new(ON_POST)
                .with_param("row", row)
                .with_param("inserted", "bool")
                .returning("bool")
                .with_description("Before an edited or new record is saved; `false` keeps it in editing"),
        )
        .with_event(
            EventDef::new(ON_DELETE)
                .with_param("row", row)
                .returning("bool")
                .with_description("Before a record is deleted; `false` keeps it"),
        )
        .with_event(
            EventDef::new(ON_POST_ERROR)
                .with_param("error", "&str")
                .with_description("Writing to the database failed (the rows are loaded again)"),
        );
    ty.provides.push(crate::capability::Provide {
        capability: set_capability(),
        description: "A current record for grids, bound fields and navigators".into(),
    });
    ty
}

/// Replaces every navigator (`core/DataNavigator`) of `forms` by a
/// horizontal container of core buttons named `<navigator>_<button>`, each
/// calling the generated `freya_nav_<navigator>_<button>` – so the UI
/// backends need no code of their own for it. `None` in the result list:
/// nothing to replace.
pub fn expand_navigators(forms: &[crate::Form]) -> Vec<crate::Form> {
    let navigator = crate::builtin::data_navigator();
    let mut forms = forms.to_vec();
    for form in &mut forms {
        if let Some(root) = form.root.as_mut() {
            expand_in(root, &navigator);
        }
    }
    forms
}

fn expand_in(widget: &mut crate::Widget, navigator: &crate::TypeRef) {
    for child in &mut widget.children {
        expand_in(child, navigator);
    }
    if &widget.component.type_ref != navigator {
        return;
    }
    let name = widget.component.name.clone();
    let shown = texts(widget.component.get(BUTTONS).map(|v| &v.value));
    let text_captions = matches!(
        widget.component.get(CAPTIONS).map(|v| &v.value),
        Some(Value::Enum(c)) if c == "Text"
    );
    let mut children = Vec::new();
    for (button, symbol, text, tooltip, _) in NAVIGATOR_BUTTONS {
        if !shown.is_empty() && !shown.iter().any(|s| s.trim() == button) {
            continue;
        }
        let Ok(child_name) = crate::ComponentName::new(format!("{name}_{button}")) else {
            continue;
        };
        let Ok(handler) = crate::HandlerName::new(format!("freya_nav_{name}_{button}")) else {
            continue;
        };
        let mut b = crate::Widget::new(child_name, crate::builtin::button());
        b.component
            .set("caption", if text_captions { text } else { symbol });
        b.component.set("tooltip", tooltip);
        for common in [
            "enabled",
            "visible",
            "font_size",
            "bold",
            "italic",
            "background",
            "foreground",
        ] {
            if let Some(v) = widget.component.get(common) {
                b.component.set(common, v.value.clone());
            }
        }
        b.component.events.insert("on_click".into(), handler);
        children.push(b);
    }
    widget.component.type_ref = crate::builtin::container();
    widget.component.events.clear();
    widget.visual.layout = Some(crate::ContainerLayout {
        kind: crate::LayoutKind::Horizontal,
        spacing: 2,
        padding: crate::Insets::all(0),
    });
    widget.children = children;
}

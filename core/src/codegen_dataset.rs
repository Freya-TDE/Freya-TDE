//! Data sets (`core/DataSet`) in the generated code: rows of a data source,
//! the current record, the record being edited, and the views showing it –
//! data grids, bound fields and navigators (see [`crate::data`]).
//!
//! *DataSets im erzeugten Code: Zeilen, aktueller Datensatz, Bearbeitung und
//! die Ansichten (Grids, gebundene Felder, Navigatoren).*

use std::collections::HashMap;
use std::fmt::Write as _;

use minijinja::Environment;

use super::{
    Binding, BindingKind, CodegenIssue, Diagnostics, Generated, Start, Writes, cell_text,
    element_data, form_data, implied_columns, parse_cell, pascal_case, props_data, refs_data,
    render,
};
use crate::component_type::FieldValue;
use crate::data::{
    COLUMNS, DATA_FIELD, DATA_SET, DATA_SOURCE, FIELDS, GENERATED_KEY, HEADERS, KEY, LOAD,
    NAVIGATOR_BUTTONS, ON_DELETE, ON_MOVE, ON_POST, ON_POST_ERROR, READ_ONLY, SOURCE, TABLE,
    VALUE_FIELD, parse_columns, texts,
};
use crate::form::Form;
use crate::name::{ComponentName, ComponentPath};
use crate::registry::TypeRegistry;
use crate::value::Value;

/// A data set of a form and the views bound to it.
pub(super) struct DataSetBinding {
    pub row_struct: String,
    /// All columns of the source: name, Rust type, rendered `get`.
    pub columns: Vec<(String, String, String)>,
    pub read_only: bool,
    /// Rendered `update`/`insert`/`delete` of the source (automatic writing).
    pub writes: Option<Writes>,
    pub on_post: Option<String>,
    pub on_delete: Option<String>,
    pub on_post_error: Option<String>,
    pub on_move: Option<String>,
    pub grids: Vec<GridView>,
    pub fields: Vec<FieldView>,
    pub navigators: Vec<String>,
}

/// A data grid showing the rows of a data set.
pub(super) struct GridView {
    pub widget: String,
    /// Shown columns: name, Rust type, header.
    pub shown: Vec<(String, String, String)>,
    /// `value_field`: name, type.
    pub value: Option<(String, String)>,
    /// Rendered `set-rows`, `select` (statements with `index`).
    pub show: String,
    pub select: Option<String>,
}

/// A widget showing (and editing) one column of the current record.
pub(super) struct FieldView {
    pub widget: String,
    pub column: String,
    pub column_type: String,
    pub value: FieldValue,
    /// Rendered `set` (statements with `value`).
    pub set: String,
    /// The event reporting edits: its parameters (`name: Type`); the first
    /// is the new value.
    pub changed: Option<Vec<(String, String)>>,
    /// The user's handler of that event, called after the data set took
    /// the value.
    pub user_handler: Option<String>,
}

/// The name of the generated handler a bound field's change event calls.
pub(super) fn field_handler(widget: &str) -> String {
    format!("freya_field_{widget}")
}

/// Splits `Option<T>` into (`true`, `T`).
fn optional(rust_type: &str) -> (bool, &str) {
    let rust_type = rust_type.trim();
    match rust_type
        .strip_prefix("Option<")
        .and_then(|t| t.strip_suffix('>'))
    {
        Some(inner) => (true, inner.trim()),
        None => (false, rust_type),
    }
}

const INTEGERS: [&str; 12] = [
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
];

/// Can a widget showing `value` be bound to a column of `rust_type`?
fn fits(value: FieldValue, rust_type: &str) -> bool {
    let (_, inner) = optional(rust_type);
    match value {
        FieldValue::Text => true,
        FieldValue::Bool => inner == "bool",
        FieldValue::Int => INTEGERS.contains(&inner),
        // Slider und Drehfelder dürfen auch Ganzzahlen zeigen (gerundet zurück).
        FieldValue::Float => matches!(inner, "f32" | "f64") || INTEGERS.contains(&inner),
    }
}

/// The widget's value of column `expr` (of `rust_type`).
fn to_widget(value: FieldValue, expr: &str, rust_type: &str) -> String {
    let (opt, _) = optional(rust_type);
    match value {
        FieldValue::Text => cell_text(expr, rust_type),
        FieldValue::Bool if opt => format!("{expr}.unwrap_or(false)"),
        FieldValue::Bool => expr.to_owned(),
        FieldValue::Int if opt => format!("{expr}.map(|v| v as i64).unwrap_or_default()"),
        FieldValue::Int => format!("{expr} as i64"),
        FieldValue::Float if opt => format!("{expr}.map(|v| v as f64).unwrap_or_default()"),
        FieldValue::Float => format!("{expr} as f64"),
    }
}

/// The column value (of `rust_type`) of the widget's `value` variable.
fn from_widget(value: FieldValue, rust_type: &str) -> String {
    let (opt, inner) = optional(rust_type);
    let plain = match value {
        FieldValue::Text | FieldValue::Bool => "value".to_owned(),
        FieldValue::Int => format!("<{inner}>::try_from(value).unwrap_or_default()"),
        FieldValue::Float if INTEGERS.contains(&inner) => format!("value.round() as {inner}"),
        FieldValue::Float => format!("value as {inner}"),
    };
    if opt { format!("Some({plain})") } else { plain }
}

/// The data sets of all forms with their views, checked; `out` gets the
/// problems (`CodegenIssue::DataBinding`).
#[allow(clippy::too_many_arguments)]
pub(super) fn data_sets(
    forms: &[Form],
    generated: &[Generated],
    registry: &TypeRegistry,
    backend: &str,
    env: &Environment<'static>,
    start: &Start,
    out: &mut Diagnostics,
) -> HashMap<ComponentName, Vec<Binding>> {
    let mut all: HashMap<ComponentName, Vec<Binding>> = HashMap::new();
    let data_set_type = crate::builtin::data_set();
    for form in forms {
        check_views(forms, form, registry, backend, &data_set_type, out);
        let root_name = form.root.as_ref().map(|r| r.component.name.to_string());
        for component in form
            .components
            .iter()
            .filter(|c| c.type_ref == data_set_type)
        {
            let name = component.name.to_string();
            let path = ComponentPath::on(form.name.clone(), component.name.clone());
            let mut fail = |message: String| {
                out.error(Some(path.clone()), CodegenIssue::DataBinding { message });
            };
            let Some(Value::Reference(Some(target))) = component.get(SOURCE).map(|v| &v.value)
            else {
                fail(format!("data set {name} has no `source`"));
                continue;
            };
            let target_form = target.target_form(&form.name).clone();
            let target_path = ComponentPath::on(target_form.clone(), target.name.clone());
            let Some(source) = generated.iter().find(|g| g.path == target_path) else {
                fail(format!(
                    "data source {target} does not exist or has no code"
                ));
                continue;
            };
            let Some((source_form, element)) = forms
                .iter()
                .find(|f| f.name == target_form)
                .and_then(|f| Some((f, f.element(&target.name)?)))
            else {
                fail(format!("data source {target} does not exist"));
                continue;
            };
            let Some((source_ty, data)) = registry
                .get(element.type_ref())
                .and_then(|t| Some((t, t.data.as_ref()?)))
            else {
                fail(format!("{target} is not a data source"));
                continue;
            };
            let mut column_texts = texts(element.component().get(COLUMNS).map(|v| &v.value));
            if column_texts.is_empty() {
                column_texts = implied_columns(source_form, element, registry).unwrap_or_default();
            }
            let columns = match parse_columns(&column_texts) {
                Ok(columns) if !columns.is_empty() => columns,
                Ok(_) => {
                    fail(format!("{target} has no `columns`"));
                    continue;
                }
                Err(message) => {
                    fail(format!("{target}: {message}"));
                    continue;
                }
            };
            if matches!(start, Start::Plain) {
                fail("loading needs an async runtime in the project (e.g. tokio Runtime)".into());
                continue;
            }
            let names = || {
                columns
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let column = |name: &str| columns.iter().find(|c| c.name == name);
            let load_start = !matches!(
                component.get(LOAD).map(|v| &v.value),
                Some(Value::Enum(l)) if l == "Manual"
            );
            let read_only = matches!(
                component.get(READ_ONLY).map(|v| &v.value),
                Some(Value::Bool(true))
            );

            // Templates of the source.
            let (props, rust, _) =
                element_data(source_form, element, source_ty, registry, &|_| None);
            let mut issues = Vec::new();
            let fetch = render(
                env,
                "fetch",
                &data.fetch,
                &minijinja::context! { source => "source", props => props.clone(), rust => rust.clone() },
                &mut issues,
            );
            let mut record_columns = Vec::new();
            for c in &columns {
                if let Some(get) = render(
                    env,
                    "get",
                    &data.get,
                    &minijinja::context! { row => "row", column => c.name.as_str(), type => c.rust_type.as_str() },
                    &mut issues,
                ) {
                    record_columns.push((c.name.clone(), c.rust_type.clone(), get));
                }
            }

            // Writing back (the source has `table` and `key`).
            let source_text = |name: &str| match element.component().get(name).map(|v| &v.value) {
                Some(Value::Text(t)) => t.trim().to_owned(),
                _ => String::new(),
            };
            let table = source_text(TABLE);
            let keys: Vec<String> = source_text(KEY)
                .split(',')
                .map(|k| k.trim().to_owned())
                .filter(|k| !k.is_empty())
                .collect();
            let generated_key = !matches!(
                element.component().get(GENERATED_KEY).map(|v| &v.value),
                Some(Value::Bool(false))
            );
            let writes = match (&data.update, &data.insert, &data.delete) {
                (Some(update), Some(insert), Some(delete)) if !table.is_empty() && !read_only => {
                    if keys.is_empty() {
                        fail(format!("{target} has `table` but no `key`"));
                        continue;
                    }
                    if let Some(missing) = keys.iter().find(|k| column(k).is_none()) {
                        fail(format!(
                            "{target}: key column `{missing}` is not in `columns` ({})",
                            names()
                        ));
                        continue;
                    }
                    let others: Vec<String> = columns
                        .iter()
                        .map(|c| c.name.clone())
                        .filter(|n| !keys.contains(n))
                        .collect();
                    let every: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
                    let refs = refs_data(forms, source_form, element, registry);
                    let write = |part: &str,
                                 text: &str,
                                 cols: &[String],
                                 issues: &mut Vec<CodegenIssue>| {
                        render(
                            env,
                            part,
                            text,
                            &minijinja::context! {
                                source => "source", props => props.clone(), rust => rust.clone(),
                                refs => refs.clone(), table => table.as_str(), keys => keys.clone(),
                                columns => cols.to_vec(), row => "row", old => "old",
                            },
                            issues,
                        )
                    };
                    let inserted = if generated_key { &others } else { &every };
                    match (
                        write("update", update, &others, &mut issues),
                        write("insert", insert, inserted, &mut issues),
                        write("delete", delete, &others, &mut issues),
                    ) {
                        (Some(update), Some(insert), Some(delete)) => Some(Writes {
                            update,
                            insert,
                            delete,
                            generated_key,
                        }),
                        _ => None,
                    }
                }
                _ => None,
            };

            // The views on this form.
            let mut grids = Vec::new();
            let mut fields = Vec::new();
            let mut navigators = Vec::new();
            let mut view_failed = false;
            let points_here = |widget: &crate::Widget, property: &str| {
                matches!(
                    widget.component.get(property).map(|v| &v.value),
                    Some(Value::Reference(Some(r)))
                        if r.target_form(&form.name) == &form.name && r.name == component.name
                )
            };
            for widget in form.widgets() {
                let Some(ty) = registry.get(&widget.component.type_ref) else {
                    continue;
                };
                let widget_name = widget.component.name.to_string();
                let widget_path =
                    ComponentPath::on(form.name.clone(), widget.component.name.clone());
                let mut view_fail = |message: String| {
                    out.error(
                        Some(widget_path.clone()),
                        CodegenIssue::DataBinding { message },
                    );
                };
                let widget_text = |name: &str| match widget.component.get(name).map(|v| &v.value) {
                    Some(Value::Text(t)) => t.trim().to_owned(),
                    _ => String::new(),
                };
                let widget_context = minijinja::context! {
                    name => widget_name.as_str(),
                    root => root_name.clone(),
                    form => form_data(form, generated),
                    props => props_data(form, widget, ty, registry),
                };
                if widget.component.type_ref == crate::builtin::data_navigator() {
                    if points_here(widget, DATA_SET) {
                        navigators.push(widget_name);
                    }
                    continue;
                }
                if let Some(table) = &ty.table
                    && points_here(widget, DATA_SOURCE)
                {
                    let fields_shown = texts(widget.component.get(FIELDS).map(|v| &v.value));
                    let headers = texts(widget.component.get(HEADERS).map(|v| &v.value));
                    let shown_names: Vec<String> = if fields_shown.is_empty() {
                        columns.iter().map(|c| c.name.clone()).collect()
                    } else {
                        fields_shown.iter().map(|f| f.trim().to_owned()).collect()
                    };
                    if let Some(missing) = shown_names.iter().find(|n| column(n).is_none()) {
                        view_fail(format!(
                            "{name} has no column `{missing}` (columns: {})",
                            names()
                        ));
                        view_failed = true;
                        continue;
                    }
                    let value_name = widget_text(VALUE_FIELD);
                    let value = if value_name.is_empty() {
                        None
                    } else if let Some(c) = column(&value_name) {
                        Some((c.name.clone(), c.rust_type.clone()))
                    } else {
                        view_fail(format!(
                            "{name} has no column `{value_name}` (columns: {})",
                            names()
                        ));
                        view_failed = true;
                        continue;
                    };
                    let shown = shown_names
                        .iter()
                        .enumerate()
                        .map(|(i, n)| {
                            let rust_type =
                                column(n).map(|c| c.rust_type.clone()).unwrap_or_default();
                            let header = headers
                                .get(i)
                                .filter(|h| !h.trim().is_empty())
                                .cloned()
                                .unwrap_or_else(|| n.clone());
                            (n.clone(), rust_type, header)
                        })
                        .collect();
                    let show = render(
                        env,
                        "set-rows",
                        &table.set_rows,
                        &widget_context,
                        &mut issues,
                    );
                    let select = table
                        .select
                        .as_ref()
                        .and_then(|t| render(env, "select", t, &widget_context, &mut issues));
                    if let Some(show) = show {
                        grids.push(GridView {
                            widget: widget_name,
                            shown,
                            value,
                            show,
                            select,
                        });
                    }
                    continue;
                }
                let Some(spec) = registry.field(&widget.component.type_ref, backend) else {
                    continue;
                };
                if !points_here(widget, DATA_SET) {
                    continue;
                }
                let field_name = widget_text(DATA_FIELD);
                let Some(c) = column(&field_name) else {
                    view_fail(if field_name.is_empty() {
                        format!("`data_field` is empty (columns of {name}: {})", names())
                    } else {
                        format!("{name} has no column `{field_name}` (columns: {})", names())
                    });
                    view_failed = true;
                    continue;
                };
                if !fits(spec.value, &c.rust_type) {
                    view_fail(format!(
                        "column `{}` of {name} is `{}`, the widget shows {} values",
                        c.name,
                        c.rust_type,
                        spec.value.rust_type()
                    ));
                    view_failed = true;
                    continue;
                }
                let changed = spec.changed.as_ref().and_then(|event| {
                    let def =
                        registry.event_def(&widget.component.type_ref, &form.backend, event)?;
                    let params = super::event_params(forms, form, widget, registry, def);
                    Some(
                        params
                            .into_iter()
                            .map(|p| (p.name, p.rust_type))
                            .collect::<Vec<_>>(),
                    )
                });
                let user_handler = spec
                    .changed
                    .as_ref()
                    .and_then(|event| widget.component.events.get(event))
                    .map(|h| h.as_str().to_owned());
                if let Some(set) = render(env, "set", &spec.set, &widget_context, &mut issues) {
                    fields.push(FieldView {
                        widget: widget_name,
                        column: c.name.clone(),
                        column_type: c.rust_type.clone(),
                        value: spec.value,
                        set,
                        changed,
                        user_handler,
                    });
                }
            }
            if !issues.is_empty() {
                for issue in issues {
                    out.error(Some(path.clone()), issue);
                }
                continue;
            }
            if view_failed {
                continue;
            }
            let Some(fetch) = fetch else { continue };
            let handler = |event: &str| component.events.get(event).map(|h| h.as_str().to_owned());
            all.entry(form.name.clone()).or_default().push(Binding {
                widget: name.clone(),
                source_var: source.var.clone(),
                source_type: source.field_type.clone(),
                fetch,
                start: load_start,
                show: String::new(),
                selected: String::new(),
                kind: BindingKind::DataSet(Box::new(DataSetBinding {
                    row_struct: format!("{}Row", pascal_case(&name)),
                    columns: record_columns,
                    read_only,
                    writes,
                    on_post: handler(ON_POST),
                    on_delete: handler(ON_DELETE),
                    on_post_error: handler(ON_POST_ERROR),
                    on_move: handler(ON_MOVE),
                    grids,
                    fields,
                    navigators,
                })),
            });
        }
    }
    all
}

/// Views (grids, fields, navigators) pointing at something that is not a
/// data set of their own form.
fn check_views(
    forms: &[Form],
    form: &Form,
    registry: &TypeRegistry,
    backend: &str,
    data_set_type: &crate::TypeRef,
    out: &mut Diagnostics,
) {
    for widget in form.widgets() {
        let Some(ty) = registry.get(&widget.component.type_ref) else {
            continue;
        };
        let property = if ty.table.is_some() {
            DATA_SOURCE
        } else if widget.component.type_ref == crate::builtin::data_navigator()
            || registry
                .field(&widget.component.type_ref, backend)
                .is_some()
        {
            DATA_SET
        } else {
            // Bindbar nach Typ, aber das Backend kann den Wert nicht setzen.
            if ty.field.is_some()
                && matches!(
                    widget.component.get(DATA_SET).map(|v| &v.value),
                    Some(Value::Reference(Some(_)))
                )
            {
                out.error(
                    Some(ComponentPath::on(
                        form.name.clone(),
                        widget.component.name.clone(),
                    )),
                    CodegenIssue::DataBinding {
                        message: format!(
                            "the UI backend `{backend}` cannot bind {} to a data set yet",
                            widget.component.type_ref
                        ),
                    },
                );
            }
            continue;
        };
        let Some(Value::Reference(Some(target))) = widget.component.get(property).map(|v| &v.value)
        else {
            continue;
        };
        let path = ComponentPath::on(form.name.clone(), widget.component.name.clone());
        let target_form = target.target_form(&form.name);
        let found = forms
            .iter()
            .find(|f| &f.name == target_form)
            .and_then(|f| f.components.iter().find(|c| c.name == target.name));
        let message = match found {
            None => format!("data set {target} does not exist"),
            Some(c) if &c.type_ref != data_set_type => format!("{target} is not a data set"),
            Some(_) if target_form != &form.name => format!(
                "data set {target} is on another form; for now a data set must be on the form of its views"
            ),
            Some(_) => continue,
        };
        out.error(Some(path), CodegenIssue::DataBinding { message });
    }
}

/// Statements reporting `var` (a `String`) through `on_post_error`, or to stderr.
fn report(name: &str, ds: &DataSetBinding, var: &str) -> String {
    match &ds.on_post_error {
        Some(handler) => format!("self.{handler}(&{var});\n"),
        None => format!("eprintln!(\"{name}: {{{var}}}\");\n"),
    }
}

/// The row struct and the methods of a data set and its views.
pub(super) fn methods(b: &Binding, ds: &DataSetBinding) -> (String, String) {
    let n = &b.widget;
    let row = &ds.row_struct;
    let mut structs = format!(
        "/// A record of `{n}` (all columns of its data source).\n\
         #[allow(dead_code)]\n#[derive(Debug, Clone{})]\npub struct {row} {{\n",
        if ds.read_only { "" } else { ", Default" }
    );
    for (name, ty, _) in &ds.columns {
        let _ = writeln!(structs, "pub {name}: {ty},");
    }
    structs.push_str("}\n");

    let mut code = String::new();
    // Laden.
    let mut body = String::new();
    for (name, ty, get) in &ds.columns {
        let _ = writeln!(body, "let col_{name}: {ty} = {get};");
    }
    let fields: Vec<String> = ds
        .columns
        .iter()
        .map(|(name, _, _)| format!("{name}: col_{name}"))
        .collect();
    let on_move = match &ds.on_move {
        Some(h) => format!("self.{h}(self.{n}_index);\n"),
        None => String::new(),
    };
    let _ = write!(
        code,
        "/// Loads the records of `{n}` from its data source in the background (Tokio);\n\
         /// the form shows them when they arrive.\n\
         pub fn {n}_reload(&self) {{\n\
         let source = self.{n}_source.clone();\n\
         crate::app::freya_spawn_load(self.{n}_pending.clone(), async move {{\n\
         let rows = {fetch};\n\
         let mut records = Vec::new();\n\
         for row in &rows {{\n\
         {body}\
         records.push({row} {{ {fields} }});\n\
         }}\n\
         Ok(records)\n\
         }});\n\
         }}\n\
         /// The current record of `{n}` (with the changes being edited).\n\
         pub fn {n}_current(&self) -> Option<&{row}> {{\n\
         let index = self.{n}_index?;\n\
         match &self.{n}_editing {{\n\
         Some(e) if e.index == index => Some(&e.row),\n\
         _ => self.{n}_rows.get(index),\n\
         }}\n\
         }}\n\
         /// Number of records of `{n}`.\n\
         pub fn {n}_count(&self) -> usize {{\n\
         self.{n}_rows.len()\n\
         }}\n\
         /// Makes record `index` of `{n}` the current one; a record being edited is saved\n\
         /// first (`false` if that is refused – the record stays).\n\
         pub fn {n}_goto(&mut self, index: Option<usize>) -> bool {{\n\
         let index = index.filter(|&i| i < self.{n}_rows.len());\n\
         if index == self.{n}_index {{\n\
         return true;\n\
         }}\n\
         if self.{n}_editing.as_ref().is_some_and(|e| Some(e.index) != index) && !self.{n}_post() {{\n\
         self.{n}_show(None);\n\
         return false;\n\
         }}\n\
         self.{n}_index = index;\n\
         self.{n}_show(None);\n\
         {on_move}\
         true\n\
         }}\n\
         /// Goes to the first record of `{n}`.\n\
         pub fn {n}_first(&mut self) -> bool {{\n\
         let first = (!self.{n}_rows.is_empty()).then_some(0);\n\
         self.{n}_goto(first)\n\
         }}\n\
         /// Goes to the last record of `{n}`.\n\
         pub fn {n}_last(&mut self) -> bool {{\n\
         let last = self.{n}_rows.len().checked_sub(1);\n\
         self.{n}_goto(last)\n\
         }}\n\
         /// Goes to the next record of `{n}` (`false` at the end).\n\
         pub fn {n}_next(&mut self) -> bool {{\n\
         match self.{n}_index {{\n\
         Some(i) if i + 1 < self.{n}_rows.len() => self.{n}_goto(Some(i + 1)),\n\
         None => self.{n}_first(),\n\
         _ => false,\n\
         }}\n\
         }}\n\
         /// Goes to the previous record of `{n}` (`false` at the start).\n\
         pub fn {n}_prior(&mut self) -> bool {{\n\
         match self.{n}_index {{\n\
         Some(i) if i > 0 => self.{n}_goto(Some(i - 1)),\n\
         None => self.{n}_last(),\n\
         _ => false,\n\
         }}\n\
         }}\n",
        fetch = b.fetch,
        fields = fields.join(", "),
    );

    if ds.read_only {
        let _ = write!(
            code,
            "/// `{n}` is read-only: nothing to edit.\n\
             pub fn {n}_edit(&mut self) -> bool {{\nfalse\n}}\n\
             /// `{n}` is read-only.\n\
             pub fn {n}_edit_field(&mut self, column: &str, text: &str) -> Result<(), String> {{\n\
             Err(format!(\"{n} is read-only ({{column}}: {{text}})\"))\n\
             }}\n\
             /// `{n}` is read-only: nothing to save.\n\
             pub fn {n}_post(&mut self) -> bool {{\ntrue\n}}\n\
             /// `{n}` is read-only: nothing to discard.\n\
             pub fn {n}_cancel(&mut self) {{}}\n\
             /// `{n}` is read-only.\n\
             pub fn {n}_insert(&mut self) -> bool {{\nfalse\n}}\n\
             /// `{n}` is read-only.\n\
             pub fn {n}_delete(&mut self) -> bool {{\nfalse\n}}\n"
        );
    } else {
        code.push_str(&edit_methods(n, ds, &on_move));
    }

    // Ansichten zeigen.
    let mut grids_code = String::new();
    for g in &ds.grids {
        let headers: Vec<String> = g
            .shown
            .iter()
            .map(|(_, _, h)| format!("{h:?}.to_string()"))
            .collect();
        let cells: Vec<String> = g
            .shown
            .iter()
            .map(|(name, rust_type, _)| cell_text(&format!("row.{name}"), rust_type))
            .collect();
        let select = match &g.select {
            Some(select) => {
                format!("{{\nlet index: Option<usize> = self.{n}_index;\n{select}\n}}\n")
            }
            None => String::new(),
        };
        let _ = write!(
            grids_code,
            "{{\n\
             let headers: Vec<String> = vec![{headers}];\n\
             let rows: Vec<Vec<String>> = self.{n}_rows.iter().enumerate().map(|(i, row)| {{\n\
             let row = match &self.{n}_editing {{\n\
             Some(e) if e.index == i => &e.row,\n\
             _ => row,\n\
             }};\n\
             vec![{cells}]\n\
             }}).collect();\n\
             {show}\n\
             }}\n\
             {select}",
            headers = headers.join(", "),
            cells = cells.join(", "),
            show = g.show,
        );
    }
    let mut fields_code = String::new();
    for f in &ds.fields {
        let value = to_widget(f.value, &format!("row.{}", f.column), &f.column_type);
        let _ = write!(
            fields_code,
            "if except != Some({w:?}) {{\n\
             let value: {ty} = match self.{n}_current() {{\n\
             Some(row) => {value},\n\
             None => Default::default(),\n\
             }};\n\
             {set}\n\
             }}\n",
            w = f.widget,
            ty = f.value.rust_type(),
            set = f.set,
        );
    }
    let _ = write!(
        code,
        "/// Shows the records of `{n}` in its grids (the current one selected).\n\
         fn {n}_show_grids(&mut self) {{\n{grids_code}}}\n\
         /// Shows the current record of `{n}` in its bound fields (not in `except`).\n\
         fn {n}_show_fields(&mut self, except: Option<&str>) {{\n\
         let _ = except;\n{fields_code}}}\n\
         /// Shows `{n}` in all its views (bound fields except `except`).\n\
         fn {n}_show(&mut self, except: Option<&str>) {{\n\
         self.{n}_show_grids();\n\
         self.{n}_show_fields(except);\n\
         }}\n"
    );

    // Grids: die Methoden, die die Backends aufrufen.
    for g in &ds.grids {
        let w = &g.widget;
        let mut arms = String::new();
        for (i, (name, _, _)) in g.shown.iter().enumerate() {
            let _ = writeln!(arms, "{i} => {name:?},");
        }
        let _ = write!(
            code,
            "/// Changes cell `column` (counted among the shown columns) of row `index` of `{w}`\n\
             /// (edits that record of `{n}`; a different record being edited is saved first).\n\
             pub fn {w}_edit_cell(&mut self, index: usize, column: usize, text: &str) -> Result<(), String> {{\n\
             if self.{n}_index != Some(index) && !self.{n}_goto(Some(index)) {{\n\
             return Err(\"the record being edited could not be saved\".to_string());\n\
             }}\n\
             let name = match column {{\n\
             {arms}\
             _ => return Err(format!(\"no column {{column}}\")),\n\
             }};\n\
             let result = self.{n}_edit_field(name, text);\n\
             self.{n}_show_fields(None);\n\
             result\n\
             }}\n\
             /// Saves the record of `{n}` being edited (see `{n}_post`).\n\
             pub fn {w}_post(&mut self) -> bool {{\nself.{n}_post()\n}}\n\
             /// Discards the changes of the record of `{n}` being edited.\n\
             pub fn {w}_cancel(&mut self) {{\nself.{n}_cancel();\n}}\n\
             /// Adds a record to `{n}` and edits it.\n\
             pub fn {w}_insert(&mut self) -> bool {{\nself.{n}_insert()\n}}\n\
             /// Deletes the current record of `{n}`.\n\
             pub fn {w}_delete(&mut self) -> bool {{\nself.{n}_delete()\n}}\n\
             /// The backend calls this when the selection of `{w}` changes: the record becomes\n\
             /// the current one of `{n}` (leaving a record being edited saves it).\n\
             pub fn {w}_row_changed(&mut self, index: Option<usize>) {{\n\
             if index.is_some() && index != self.{n}_index {{\n\
             self.{n}_goto(index);\n\
             }}\n\
             }}\n\
             /// The selected row of `{w}` – the current record of `{n}`.\n\
             pub fn {w}_selected_row(&self) -> Option<&{row}> {{\nself.{n}_current()\n}}\n"
        );
        if let Some((name, ty)) = &g.value {
            let _ = write!(
                code,
                "/// The value (`{name}`) of the selected row of `{w}`.\n\
                 pub fn {w}_selected_value(&self) -> Option<{ty}> {{\n\
                 self.{n}_current().map(|row| row.{name}.clone())\n\
                 }}\n"
            );
        }
    }

    // Felder: die Handler ihrer Änderungs-Ereignisse.
    for f in &ds.fields {
        let Some(params) = &f.changed else { continue };
        let Some((first, _)) = params.first() else {
            continue;
        };
        let signature: String = params.iter().map(|(p, t)| format!(", {p}: {t}")).collect();
        let args: Vec<&str> = params.iter().map(|(p, _)| p.as_str()).collect();
        let user = match &f.user_handler {
            Some(h) => format!("self.{h}({});\n", args.join(", ")),
            None => String::new(),
        };
        let current = to_widget(f.value, &format!("row.{}", f.column), &f.column_type);
        let take = match f.value {
            FieldValue::Text => format!(
                "let _ = self.{n}_edit_field({column:?}, value.as_str());\n",
                column = f.column
            ),
            _ => format!(
                "if self.{n}_edit() {{\n\
                 if let Some(editing) = self.{n}_editing.as_mut() {{\n\
                 editing.row.{column} = {wrapped};\n\
                 }}\n\
                 }}\n",
                column = f.column,
                wrapped = from_widget(f.value, &f.column_type),
            ),
        };
        // Backends melden Zahlen in ihren eigenen Typen (i32, f32 …).
        let value_of = match f.value {
            FieldValue::Text => format!("let value: String = {first}.to_string();\n"),
            FieldValue::Bool => format!("let value: bool = {first};\n"),
            FieldValue::Int => format!("let value: i64 = {first} as i64;\n"),
            FieldValue::Float => format!("let value: f64 = {first} as f64;\n"),
        };
        let _ = write!(
            code,
            "/// `{w}` changed (bound to `{n}.{column}`): the value goes into the current record.\n\
             pub fn {handler}(&mut self{signature}) {{\n\
             {value_of}\
             let shown: Option<{ty}> = self.{n}_current().map(|row| {current});\n\
             if shown.as_ref() != Some(&value) {{\n\
             {take}\
             self.{n}_show_grids();\n\
             self.{n}_show_fields(Some({w:?}));\n\
             }}\n\
             {user}\
             }}\n",
            w = f.widget,
            column = f.column,
            handler = field_handler(&f.widget),
            ty = f.value.rust_type(),
        );
    }

    // Navigatoren: ihre Knöpfe.
    for nav in &ds.navigators {
        for (button, _, _, _, method) in NAVIGATOR_BUTTONS {
            let call = if method == "reload" {
                format!("self.{n}_reload();")
            } else if method == "cancel" {
                format!("self.{n}_cancel();")
            } else {
                format!("let _ = self.{n}_{method}();")
            };
            let _ = write!(
                code,
                "/// Button `{button}` of the navigator `{nav}`.\n\
                 pub fn freya_nav_{nav}_{button}(&mut self) {{\n{call}\n}}\n"
            );
        }
    }
    (structs, code)
}

/// Editing methods of a data set that can be edited.
fn edit_methods(n: &str, ds: &DataSetBinding, on_move: &str) -> String {
    let row = &ds.row_struct;
    let mut arms = String::new();
    for (name, rust_type, _) in &ds.columns {
        match parse_cell(name, rust_type) {
            Some(parse) => {
                let _ = writeln!(
                    arms,
                    "{name:?} => ({parse}).map(|value| editing.row.{name} = value),"
                );
            }
            None => {
                let _ = writeln!(
                    arms,
                    "{name:?} => Err(\"{name}: this column cannot be edited as text\".to_string()),"
                );
            }
        }
    }
    let error = report(n, ds, "error");
    let on_post = match &ds.on_post {
        Some(h) => format!(
            "if !self.{h}(&editing.row, editing.inserted) {{\n\
             self.{n}_editing = Some(editing);\n\
             return false;\n\
             }}\n"
        ),
        None => String::new(),
    };
    let on_delete = match &ds.on_delete {
        Some(h) => format!("if !self.{h}(&old) {{\nreturn false;\n}}\n"),
        None => String::new(),
    };
    let (post_write, delete_write) = match &ds.writes {
        Some(writes) => (
            format!(
                "let source = self.{n}_source.clone();\n\
                 let row = editing.row.clone();\n\
                 if editing.inserted {{\n\
                 crate::app::freya_spawn_write(self.{n}_saved.clone(), async move {{\n\
                 let _ = {insert};\n\
                 Ok(crate::app::Saved::Inserted)\n\
                 }});\n\
                 }} else if let Some(old) = self.{n}_rows.get(editing.index).cloned() {{\n\
                 crate::app::freya_spawn_write(self.{n}_saved.clone(), async move {{\n\
                 let _ = {update};\n\
                 Ok(crate::app::Saved::Updated)\n\
                 }});\n\
                 }}\n",
                insert = writes.insert,
                update = writes.update,
            ),
            format!(
                "let source = self.{n}_source.clone();\n\
                 let old = old.clone();\n\
                 crate::app::freya_spawn_write(self.{n}_saved.clone(), async move {{\n\
                 let _ = {delete};\n\
                 Ok(crate::app::Saved::Deleted)\n\
                 }});\n",
                delete = writes.delete,
            ),
        ),
        None => (String::new(), String::new()),
    };
    format!(
        "/// Starts editing the current record of `{n}` (changes stay in a buffer until\n\
         /// `{n}_post`). `false` without a current record.\n\
         pub fn {n}_edit(&mut self) -> bool {{\n\
         let Some(index) = self.{n}_index else {{\n\
         return false;\n\
         }};\n\
         if self.{n}_editing.is_none() {{\n\
         let Some(row) = self.{n}_rows.get(index).cloned() else {{\n\
         return false;\n\
         }};\n\
         self.{n}_editing = Some(crate::app::Editing {{ index, row, inserted: false, invalid: None }});\n\
         }}\n\
         true\n\
         }}\n\
         /// Sets column `column` of the current record of `{n}` from `text` (starts editing).\n\
         /// `Err`: no current record, or the text does not fit the column (the record cannot be\n\
         /// saved like this).\n\
         pub fn {n}_edit_field(&mut self, column: &str, text: &str) -> Result<(), String> {{\n\
         if !self.{n}_edit() {{\n\
         return Err(\"no current record\".to_string());\n\
         }}\n\
         let Some(editing) = self.{n}_editing.as_mut() else {{\n\
         return Ok(());\n\
         }};\n\
         let result: Result<(), String> = match column {{\n\
         {arms}\
         _ => Err(format!(\"no column {{column}}\")),\n\
         }};\n\
         editing.invalid = result.as_ref().err().cloned();\n\
         result\n\
         }}\n\
         /// Saves the record of `{n}` being edited (`on_post` may refuse; with `table`/`key` at the\n\
         /// source it is also written in the background). `false`: it stays in editing.\n\
         pub fn {n}_post(&mut self) -> bool {{\n\
         let Some(editing) = self.{n}_editing.take() else {{\n\
         return true;\n\
         }};\n\
         if let Some(error) = editing.invalid.clone() {{\n\
         self.{n}_editing = Some(editing);\n\
         {error}\
         return false;\n\
         }}\n\
         {on_post}\
         {post_write}\
         if let Some(slot) = self.{n}_rows.get_mut(editing.index) {{\n\
         *slot = editing.row;\n\
         }}\n\
         self.{n}_show(None);\n\
         true\n\
         }}\n\
         /// Discards the changes of the record of `{n}` being edited (a new record is removed).\n\
         pub fn {n}_cancel(&mut self) {{\n\
         let Some(editing) = self.{n}_editing.take() else {{\n\
         return;\n\
         }};\n\
         if editing.inserted && editing.index < self.{n}_rows.len() {{\n\
         self.{n}_rows.remove(editing.index);\n\
         let last = self.{n}_rows.len().checked_sub(1);\n\
         self.{n}_index = last.map(|l| editing.index.min(l));\n\
         self.{n}_show(None);\n\
         {on_move}\
         }} else {{\n\
         self.{n}_show(None);\n\
         }}\n\
         }}\n\
         /// Adds an empty record at the end of `{n}`, makes it the current one and edits it.\n\
         pub fn {n}_insert(&mut self) -> bool {{\n\
         if !self.{n}_post() {{\n\
         return false;\n\
         }}\n\
         let row = {row}::default();\n\
         self.{n}_rows.push(row.clone());\n\
         let index = self.{n}_rows.len() - 1;\n\
         self.{n}_editing = Some(crate::app::Editing {{ index, row, inserted: true, invalid: None }});\n\
         self.{n}_index = Some(index);\n\
         self.{n}_show(None);\n\
         {on_move}\
         true\n\
         }}\n\
         /// Deletes the current record of `{n}` (`on_delete` may refuse; with `table`/`key` at\n\
         /// the source also in the database).\n\
         pub fn {n}_delete(&mut self) -> bool {{\n\
         let Some(index) = self.{n}_index else {{\n\
         return false;\n\
         }};\n\
         if self.{n}_editing.as_ref().is_some_and(|e| e.index == index && e.inserted) {{\n\
         self.{n}_cancel();\n\
         return true;\n\
         }}\n\
         let Some(old) = self.{n}_rows.get(index).cloned() else {{\n\
         return false;\n\
         }};\n\
         let _ = &old;\n\
         {on_delete}\
         {delete_write}\
         match self.{n}_editing.as_mut() {{\n\
         Some(e) if e.index == index => self.{n}_editing = None,\n\
         Some(e) if e.index > index => e.index -= 1,\n\
         _ => {{}}\n\
         }}\n\
         self.{n}_rows.remove(index);\n\
         let last = self.{n}_rows.len().checked_sub(1);\n\
         self.{n}_index = last.map(|l| index.min(l));\n\
         self.{n}_show(None);\n\
         {on_move}\
         true\n\
         }}\n"
    )
}

/// Statements of `freya_take_data` for a data set: new records, results of
/// background writes.
pub(super) fn take(b: &Binding, ds: &DataSetBinding) -> String {
    let n = &b.widget;
    let on_move = match &ds.on_move {
        Some(h) => format!("self.{h}(self.{n}_index);\n"),
        None => String::new(),
    };
    let mut code = String::new();
    if !ds.read_only {
        let error = report(n, ds, "error");
        let inserted = match &ds.writes {
            Some(writes) if writes.generated_key => {
                format!("Ok(crate::app::Saved::Inserted) => self.{n}_reload(),\n")
            }
            _ => String::new(),
        };
        let _ = write!(
            code,
            "for result in self.{n}_saved.take_all() {{\n\
             changed = true;\n\
             match result {{\n\
             {inserted}\
             Ok(_) => {{}}\n\
             Err(error) => {{\n\
             let error = error.to_string();\n\
             {error}\
             self.{n}_reload();\n\
             }}\n\
             }}\n\
             }}\n"
        );
    }
    let _ = write!(
        code,
        "if let Some(result) = self.{n}_pending.take() {{\n\
         changed = true;\n\
         match result {{\n\
         Ok(records) => {{\n\
         let before = self.{n}_index;\n\
         self.{n}_rows = records;\n\
         self.{n}_editing = None;\n\
         let last = self.{n}_rows.len().checked_sub(1);\n\
         self.{n}_index = last.map(|l| before.unwrap_or(0).min(l));\n\
         self.{n}_show(None);\n\
         {on_move}\
         }}\n\
         Err(error) => eprintln!(\"{n}: {{error}}\"),\n\
         }}\n\
         }}\n"
    );
    code
}

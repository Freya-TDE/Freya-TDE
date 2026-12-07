//! Palette and object inspector as data: which types can be placed, and
//! which properties and events an element has.

use std::collections::BTreeSet;

use serde::Serialize;
use tdr_core::{
    ComponentName, EventParam, Form, HandlerName, Origin, Platform, PropertyType, PropertyValue,
    TypeRef, TypeRegistry, Value, builtin,
};

/// One entry of the component palette.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PaletteItem {
    #[serde(rename = "type")]
    pub type_ref: TypeRef,
    pub category: String,
    pub description: String,
    pub icon: Option<String>,
    /// Placed as a widget (else as a non-visual component).
    pub visual: bool,
    pub container: bool,
    /// Can show a column of a data set under this backend (`data_set`,
    /// `data_field`), or is a data grid.
    #[serde(default)]
    pub bindable: bool,
}

/// The types a form of `backend` can use: the core widgets (except the
/// form root), the backend's palette and all component packs – sorted by
/// category, then name.
pub fn palette(registry: &TypeRegistry, backend: &str) -> Vec<PaletteItem> {
    let mut items: Vec<PaletteItem> = registry
        .types()
        .filter(|t| t.type_ref != builtin::form())
        .filter(|t| match &t.type_ref.origin {
            Origin::Backend(b) => b == backend,
            Origin::Core | Origin::Pack(_) => true,
        })
        .map(|t| PaletteItem {
            type_ref: t.type_ref.clone(),
            category: if t.category.is_empty() {
                "Other".to_owned()
            } else {
                t.category.clone()
            },
            description: t.description.clone(),
            icon: t.icon.clone(),
            visual: t.kind.is_widget(),
            container: t.kind.is_container(),
            bindable: registry.field(&t.type_ref, backend).is_some() || t.table.is_some(),
        })
        .collect();
    items.sort_by(|a, b| (&a.category, &a.type_ref.name).cmp(&(&b.category, &b.type_ref.name)));
    items
}

/// One row of the object inspector's property page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PropertyRow {
    pub name: String,
    pub category: String,
    pub description: String,
    #[serde(rename = "type")]
    pub ty: PropertyType,
    /// The type's default (`None` = required).
    pub default: Option<Value>,
    /// The value set on the element (`None` = default applies).
    pub value: Option<PropertyValue>,
    /// Exists only for the project's UI backend.
    pub backend_specific: bool,
    /// Only on these platforms (empty = all).
    pub platforms: BTreeSet<Platform>,
    /// Suggested values for a text property (e.g. the columns of the data
    /// set for `data_field`); see [`column_choices`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

impl PropertyRow {
    /// The value that applies (set value, else default).
    pub fn effective(&self) -> Option<&Value> {
        self.value
            .as_ref()
            .map(|v| &v.value)
            .or(self.default.as_ref())
    }
}

/// One row of the inspector's event page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventRow {
    pub name: String,
    pub description: String,
    pub params: Vec<EventParam>,
    pub returns: Option<String>,
    pub handler: Option<HandlerName>,
}

/// The properties of `element` on `form`, in declaration order.
pub fn properties(
    form: &Form,
    element: &ComponentName,
    registry: &TypeRegistry,
) -> Option<Vec<PropertyRow>> {
    let component = form.element(element)?.component();
    let rows = registry
        .property_defs(&component.type_ref, &form.backend)
        .into_iter()
        .map(|def| PropertyRow {
            name: def.name.clone(),
            category: def.category.clone(),
            description: def.description.clone(),
            ty: def.ty.clone(),
            default: def.default.clone(),
            value: component.get(&def.name).cloned(),
            backend_specific: def.backend.is_some(),
            platforms: def.platforms.clone(),
            choices: Vec::new(),
        })
        .collect();
    Some(rows)
}

/// The column names offered for the column properties of `element`:
/// `data_field` (the data set's source), `display_field`/`value_field`
/// (lists: their data source; grids: the data set's source) and `fields`.
/// `forms` is the whole project (the source may be in a data module).
pub fn column_choices(
    forms: &[Form],
    form: &Form,
    element: &ComponentName,
    registry: &TypeRegistry,
) -> std::collections::BTreeMap<String, Vec<String>> {
    use tdr_core::data::{
        COLUMNS, DATA_FIELD, DATA_SET, DATA_SOURCE, DISPLAY_FIELD, FIELDS, SOURCE, VALUE_FIELD,
    };
    use tdr_core::{Element, Value};
    let mut out = std::collections::BTreeMap::new();
    let Some(el) = form.element(element) else {
        return out;
    };
    let target = |from: &Form, component: &tdr_core::Component, property: &str| {
        let Some(Value::Reference(Some(r))) = component.get(property).map(|v| &v.value) else {
            return None;
        };
        let f = forms
            .iter()
            .find(|f| &f.name == r.target_form(&from.name))?;
        Some((f, f.element(&r.name)?))
    };
    // Spalten einer Datenquelle: `columns` oder die, die ihr Pack vorgibt.
    let columns = |f: &Form, source: &dyn Element| -> Vec<String> {
        let mut texts = tdr_core::data::texts(source.component().get(COLUMNS).map(|v| &v.value));
        if texts.is_empty() {
            texts = tdr_core::codegen::implied_columns(f, source, registry).unwrap_or_default();
        }
        tdr_core::data::parse_columns(&texts)
            .map(|c| c.into_iter().map(|c| c.name).collect())
            .unwrap_or_default()
    };
    let component = el.component();
    // Über ein DataSet (Felder, Grids) oder direkt (Listen).
    let via_set = |property: &str| {
        let (f, set) = target(form, component, property)?;
        let (sf, source) = target(f, set.component(), SOURCE)?;
        Some(columns(sf, source))
    };
    if let Some(cols) = via_set(DATA_SET) {
        out.insert(DATA_FIELD.to_owned(), cols);
    }
    let is_grid = registry
        .get(&component.type_ref)
        .is_some_and(|t| t.table.is_some());
    let cols = if is_grid {
        via_set(DATA_SOURCE)
    } else {
        target(form, component, DATA_SOURCE).map(|(f, source)| columns(f, source))
    };
    if let Some(cols) = cols {
        for property in [DISPLAY_FIELD, VALUE_FIELD, FIELDS] {
            out.insert(property.to_owned(), cols.clone());
        }
    }
    out
}

/// The events of `element` on `form`; `forms` (the whole project) resolves
/// parameter types that follow referenced components (SQLx row type).
pub fn events(
    forms: &[Form],
    form: &Form,
    element: &ComponentName,
    registry: &TypeRegistry,
) -> Option<Vec<EventRow>> {
    let el = form.element(element)?;
    let component = el.component();
    let ty = registry.get(&component.type_ref)?;
    Some(
        registry
            .event_defs(&ty.type_ref, &form.backend)
            .into_iter()
            .map(|e| EventRow {
                name: e.name.clone(),
                description: e.description.clone(),
                params: tdr_core::codegen::event_params(forms, form, el, registry, e),
                returns: e.returns.clone(),
                handler: component.events.get(&e.name).cloned(),
            })
            .collect(),
    )
}

/// The handler name the designer proposes when an event is double-clicked:
/// `ok_button` + `on_click` → `ok_button_click` (like Delphi's
/// `OkButtonClick`).
pub fn suggest_handler(element: &ComponentName, event: &str) -> HandlerName {
    let event = event.strip_prefix("on_").unwrap_or(event);
    HandlerName::new(format!("{element}_{event}"))
        .unwrap_or_else(|_| HandlerName::new(format!("on_{element}")).expect("valid identifier"))
}

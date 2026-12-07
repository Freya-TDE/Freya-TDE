//! Data binding in the backend tests: a data source without a database
//! server (fixed rows) in a data module with a Tokio runtime.

use tdr_core::data::{COLUMNS, DATA_SOURCE, DISPLAY_FIELD, VALUE_FIELD};
use tdr_core::pack::Pack;
use tdr_core::*;

/// A data source with fixed rows `(id, name)`.
const FAKE_DATA: &str = r#"
[pack]
name = "fakedata"
version = "0.1.0"
license = "MIT"
generated-code-license = "MIT"

[[component]]
name = "Rows"
requires = [{ capability = "tokio.runtime" }]
[component.codegen]
type = "Vec<(i64, String)>"
init = "vec![(1, \"Apfel\".to_string()), (2, \"Birne\".to_string()), (3, \"Kirsche\".to_string())]"
[component.data]
fetch = "source.clone()"
get = "{% if column == 'id' %}{{ row }}.0{% else %}{{ row }}.1.clone(){% endif %}"
"#;

pub fn register(registry: &mut TypeRegistry) {
    Pack::parse(FAKE_DATA).unwrap().register(registry).unwrap();
}

fn name(n: &str) -> ComponentName {
    ComponentName::new(n).unwrap()
}

/// Data module `services`: Tokio runtime and `fruits` (3 rows).
pub fn services(backend: &str) -> Form {
    let mut services = Form::data_module(name("services"), backend);
    services
        .add_component(Component::new(
            name("runtime"),
            TypeRef::pack("tokio", "Runtime"),
        ))
        .unwrap();
    services
        .add_component(
            Component::new(name("fruits"), TypeRef::pack("fakedata", "Rows")).with(
                COLUMNS,
                Value::List(vec![
                    Value::Text("id: i64".into()),
                    Value::Text("name: String".into()),
                ]),
            ),
        )
        .unwrap();
    services
}

/// `component` filled from `services::fruits`: shows `name`, value `id`.
#[allow(dead_code)]
pub fn bind(component: Component) -> Component {
    component
        .with(
            DATA_SOURCE,
            Value::reference_on(name("services"), name("fruits")),
        )
        .with(DISPLAY_FIELD, "name")
        .with(VALUE_FIELD, "id")
}

/// The data set `fruit_set` on the form: the rows of `services::fruits`,
/// with handlers `grid_saving`/`grid_deleting` (see `edit::handlers`).
#[allow(dead_code)]
pub fn add_set(form: &mut Form) {
    form.add_component(
        Component::new(name("fruit_set"), tdr_core::builtin::data_set())
            .with(
                tdr_core::data::SOURCE,
                Value::reference_on(name("services"), name("fruits")),
            )
            .on(
                tdr_core::data::ON_POST,
                HandlerName::new("grid_saving").unwrap(),
            )
            .on(
                tdr_core::data::ON_DELETE,
                HandlerName::new("grid_deleting").unwrap(),
            ),
    )
    .unwrap();
}

/// A data grid showing the data set `fruit_set` (see `add_set`): all
/// columns, titles `Nr`/`Frucht`, value `id`.
#[allow(dead_code)]
pub fn bind_grid(component: Component) -> Component {
    component
        .with(DATA_SOURCE, Value::reference(name("fruit_set")))
        .with(
            tdr_core::data::HEADERS,
            Value::List(vec![Value::Text("Nr".into()), Value::Text("Frucht".into())]),
        )
        .with(VALUE_FIELD, "id")
}

/// An edit bound to `fruit_set.name` and a navigator on `fruit_set` (only
/// the button `next`), at the end of the form's root `window`.
#[allow(dead_code)]
pub fn add_fields(form: &mut Form) {
    form.add_widget(
        &name("window"),
        Widget::from_component(
            Component::new(name("fruit_name"), tdr_core::builtin::edit())
                .with(
                    tdr_core::data::DATA_SET,
                    Value::reference(name("fruit_set")),
                )
                .with(tdr_core::data::DATA_FIELD, "name"),
        ),
    )
    .unwrap();
    form.add_widget(
        &name("window"),
        Widget::from_component(
            Component::new(name("fruit_nav"), tdr_core::builtin::data_navigator())
                .with(
                    tdr_core::data::DATA_SET,
                    Value::reference(name("fruit_set")),
                )
                .with(
                    tdr_core::data::BUTTONS,
                    Value::List(vec![
                        Value::Text("prior".into()),
                        Value::Text("next".into()),
                    ]),
                ),
        ),
    )
    .unwrap();
}

/// Backend widgets bound to `fruit_set`: a memo on `name` (text) and a
/// slider on `id` (a number widget on an integer column).
#[allow(dead_code)]
pub fn add_value_fields(form: &mut Form, memo: TypeRef, slider: TypeRef) {
    for (widget, ty, column) in [("fruit_memo", memo, "name"), ("fruit_slider", slider, "id")] {
        form.add_widget(
            &name("window"),
            Widget::from_component(
                Component::new(name(widget), ty)
                    .with(
                        tdr_core::data::DATA_SET,
                        Value::reference(name("fruit_set")),
                    )
                    .with(tdr_core::data::DATA_FIELD, column),
            ),
        )
        .unwrap();
    }
}

//! Editing a data grid in the backend tests: the same steps for every
//! backend – change a cell (a wrong number is refused), save, add a row,
//! discard it, delete a row – through the generated `<grid>_…` methods.

use tdr_core::*;

/// `grid` editable (the data set `fruit_set` has the handlers for `on_post`
/// and `on_delete`, see `data::add_set`).
pub fn editable(grid: Component) -> Component {
    grid.with(tdr_core::data::EDITABLE, true)
}

/// Statements for a handler of the form (`grid` bound to the fruits): they
/// print with `out(text: &str)`; the second record becomes the current one
/// of the data set before deleting. First the bound field and the navigator
/// (`data::add_fields`): `read_field` is the backend's expression for the
/// text the edit `fruit_name` shows.
#[allow(dead_code)]
pub fn calls(out: &str, read_field: &str) -> String {
    calls_with(
        out,
        read_field,
        "(&self.fruit_nav_prior, &self.fruit_nav_next)",
    )
}

/// Like `calls`, with the backend's expression touching the navigator's
/// buttons (Slint: properties of the window instead of fields).
#[allow(dead_code)]
pub fn calls_with(out: &str, read_field: &str, buttons: &str) -> String {
    format!(
        r#"
        let _ = self.fruit_set_first();
        // Die Knöpfe des Navigators sind echte Widgets des Formulars.
        let _ = {buttons};
        self.freya_nav_fruit_nav_next();
        {out}(&format!("field={{}}", {read_field}));
        self.freya_field_fruit_name("Birnchen");
        {out}(&format!("typed={{:?}}", self.fruit_set_current().map(|r| r.name.clone())));
        self.fruit_set_cancel();
        {out}(&format!("edit_bad={{}}", self.grid_edit_cell(1, 0, "zwei").is_err()));
        let _ = self.grid_edit_cell(1, 0, "2");
        let _ = self.grid_edit_cell(1, 1, "Birnen");
        {out}(&format!("posted={{}}", self.grid_post()));
        {out}(&format!("edited={{:?}}", self.fruit_set_rows.get(1).map(|r| r.name.clone())));
        self.grid_insert();
        {out}(&format!("inserted_rows={{}}", self.fruit_set_rows.len()));
        self.grid_cancel();
        {out}(&format!("cancelled_rows={{}}", self.fruit_set_rows.len()));
        self.fruit_set_goto(Some(1));
        {out}(&format!("deleted={{}} rows={{}}", self.grid_delete(), self.fruit_set_rows.len()));
"#
    )
}

/// The handlers of `editable` (methods of the form).
pub fn handlers(out: &str) -> String {
    format!(
        r#"
    pub fn grid_saving(&mut self, row: &FruitSetRow, inserted: bool) -> bool {{
        {out}(&format!("saving={{}} inserted={{inserted}}", row.name));
        true
    }}
    pub fn grid_deleting(&mut self, row: &FruitSetRow) -> bool {{
        {out}(&format!("deleting={{}}", row.name));
        true
    }}
"#
    )
}

/// What the program prints for `calls`.
pub const EXPECTED: [&str; 10] = [
    "field=Birne",
    "typed=Some(\"Birnchen\")",
    "edit_bad=true",
    "saving=Birnen inserted=false",
    "posted=true",
    "edited=Some(\"Birnen\")",
    "inserted_rows=4",
    "cancelled_rows=3",
    "deleting=Birnen",
    "deleted=true rows=2",
];

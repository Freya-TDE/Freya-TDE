# 8 Databases and data binding

[Contents](README.md) · back: [7 Component packs](07-packs.md) · next: [9 Generated and own code](09-code.md)

The models are Delphi's `TQuery`, `TDataSet`, `TDBGrid`, `TDBEdit`, `TDBNavigator` and `TDBLookupComboBox`: a
data source delivers rows, a data set keeps them with a current record, grids, fields and a navigator show
and move it – without writing the loading or saving code yourself.

## Data sources

A data source is a type with a `[component.data]` section – such as the SQLx `Query` (SQL plus pool),
`redis/Read` or `http/Request`. Its property `columns` names the columns with their Rust type:

```text
id: i64
name: String
born: Option<chrono::NaiveDate>
```

The columns can be entered by hand or fetched straight from the database in the object inspector ("Take from database").

## The data set

The **DataSet** (palette "Data", non-visual) is the link: it loads the rows of its data source (`source`,
e.g. an SQLx `Query`, also from the data module `services`) and keeps the **current record** and the one
being edited. Properties: `source`, `load` (Start or Manual) and `read_only`. Everything bound to a data set
shows the same record: choose a row in the grid and the fields show it; move on with the navigator and the
grid follows.

The generator writes per data set a row struct `<DataSet>Row` with all columns and the methods
`<ds>_reload()`, `<ds>_current()`, `<ds>_first()`/`_prior()`/`_next()`/`_last()`/`_goto(index)`,
`<ds>_edit()`, `<ds>_edit_field(column, text)`, `<ds>_post()`, `<ds>_cancel()`, `<ds>_insert()` and
`<ds>_delete()` – all callable from your own code, too.

For now the data set must be on the same form as the widgets showing it (the data source may be in a data
module). Data sets in data modules and master/detail come later.

## Grids, fields and the navigator

- **DataGrid:** `data_source` points at a data set; `fields`/`headers` choose and name the columns,
  `value_field` the key column for `<grid>_selected_value()`. The selected row is the current record
  (`<grid>_selected_row()`).
- **Fields:** every bindable widget – Label, Edit, CheckBox and in every backend the memo, switch and slider
  (GTK and egui also the spin box, Slint its SpinBox) – has
  `data_set` and `data_field` in the object inspector's category "Data". For `data_field` the object
  inspector offers the columns of the data source. A bound field shows the column of the current record;
  what the user types goes into the record (your own handler of `on_change`/`on_toggle` is still called
  afterwards). A CheckBox needs a `bool` column, number widgets a number column, text fits every column.
- **DataNavigator** (palette "Data"): buttons as in Delphi – first, prior, next, last, new, delete, edit,
  save, cancel, reload. `buttons` chooses the visible ones (empty = all), `captions` shows symbols
  (`|◀ ◀ ▶ ▶|` …) or words.

How the designer shows what is bound: the palette tooltip says "can be bound to a data set", bound widgets
carry a small database badge at the top right, a bound field without text of its own shows its column like
`[name]`, and the Structure window adds `→ dataset.column`.

![Designer: data set "contacts" in the component bar, a grid, two bound fields and the navigator](../images/dataset-designer-en.png)

![Object inspector with the category "Data" (data_set, data_field with the column choice) and the Structure window with the bindings](../images/dataset-inspector-en.png) ![Structure](../images/dataset-structure-en.png)

**Lookup lists** (DropDown, ListBox, ImageScrollBox …) still bind directly to a data source: `data_source`,
`display_field`, `value_field` and `load`; with `<list>_reload()` and `<list>_selected_value()`.

## Editing and saving

Editing works as with a `TDataSet` – in the grid (`editable`), in fields or from your own code:

- Records are saved **one at a time** – when moving to another one, with Enter in the grid, with "Save" in
  the navigator or `<ds>_post()`; **Esc** or "Cancel" discards.
- Input is read after the column type; "two" in an `i64` column is refused. For `Option<…>` empty input is
  `None`.
- Events of the data set: `on_move(index)` (another record), `on_post(row, inserted) -> bool` (with `false`
  the record stays in editing, e.g. for a validation), `on_delete(row) -> bool`, `on_post_error(error)`.
- `read_only` blocks editing, new and delete.

**Automatic write-back:** If the SQLx `Query` also gets `table` and `key` (key columns), Freya TDE generates
`UPDATE`, `INSERT` and `DELETE` with bound parameters (`$1` for PostgreSQL, `?` for MySQL and SQLite) and
writes in the background. With `generated_key` the `INSERT` leaves the key out (the database assigns it) and
the rows are loaded again. Without `table` there are only the events and you write yourself. Tested against
SQLite, PostgreSQL and MariaDB.

How each backend presents editing in the grid is listed in [chapter 16](16-problems.md#limits-of-the-ui-backends).

## Firebird (version 5 and newer only)

The pack `firebird` supports **Firebird 5 and newer only**; on connecting the program checks the version and
stops with `firebird_version_unsupported` for older servers. A `Connection` has two modes:

- **Server:** a Firebird server in the network (`host`, `port`, `database` as alias or path on the server,
  `user`, `password`). The client is pure Rust – nothing to install on the program's machine.
- **Embedded:** the database file sits with the program and is opened in the program itself, without a server
  (`database`, relative to the program's folder; `create_if_missing` creates it on the first start). This is the
  counterpart of a local single-user database.

Embedded needs the Firebird runtime. Freya TDE gets it itself: the official Firebird package for your system
(version and checksum pinned in the pack), once into its cache, and after every build it puts the embedded part
into `target/<profile>/firebird/` next to the program – with its own `firebird.conf` (`ServerMode = SuperClassic`,
so the program and the schema browser can open the same file at once) and the licence texts (IPL, IDPL). Ship
the folder with a release; `freya-tde --firebird-runtime <program>` does it in your own scripts too. On Linux
`libtommath` comes from your system (the official package lacks it), on macOS you need the Xcode command line
tools; Windows: 64 bit only.

Like with SQLx, a `Query` is a data source for lists, data grids, data sets and bound fields and writes back
with `table` and `key` (placeholders `?`). In your own code use `self.<connection>.query(sql, params)` and
`execute(sql, params)` (`async`, parameters as `rsfbclient::IntoParam::into_param(value)`) and read columns with
`crate::app::firebird_get::<T>(&row, "name")`. Tested against Firebird 5.0.4 as server and embedded on Linux,
Windows and macOS.

## The schema browser

![Window "Database" with an SQLite database](../images/database-en.png)

**Window → Database** (Ctrl+Shift+B) shows, per SQLx pool and Firebird connection, the tables, views, columns
(with SQL and Rust type, primary key), functions and procedures, and per Redis client the keys. The object
inspector offers "Test connection" (for pool, connection and query) and "Take from database" (fills `columns`).
Embedded Firebird files are opened with the cached runtime (relative paths from `target/debug/`, where the built
program looks for them) and never created.

Behind it is the helper `freya-tde-db` ([`db/README.md`](../../db/README.md)): a separate process Freya TDE
talks to in JSON lines. It opens SQLite files read-only and never creates one; passwords in URLs are masked
in the display.

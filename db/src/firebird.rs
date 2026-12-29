//! Firebird (5 and newer) for the helper: test, schema from the system
//! tables (`RDB$…`) and result columns of a statement (prepared, not run).
//!
//! Server connections use rsfbclient's pure Rust client. Embedded files are
//! opened with the Firebird runtime the IDE names in `FREYA_TDE_FIREBIRD`
//! (its cache, configured for `ServerMode = SuperClassic`, so the running
//! program may have the same file open); a missing file is never created.
//! rsfbclient is synchronous: every call runs on a blocking thread.
//!
//! *Firebird im Helfer: Verbindung testen, Schema aus den Systemtabellen,
//! Spalten einer Abfrage. Embedded-Dateien werden nie angelegt.*

use std::sync::{Arc, Mutex};

use rsfbclient::{Queryable, Row};
use tdr_core::schema::{
    Column, DbError, Described, Driver, FirebirdTarget, Routine, RoutineKind, Schema, Table,
    TableKind, codes, parse_firebird_url,
};

/// A connection of either kind (one per database, so the size does not matter).
#[allow(clippy::large_enum_variant)]
pub enum Conn {
    Server(rsfbclient::Connection<rsfbclient::RustFbClient>),
    Embedded(rsfbclient::Connection<rsfbclient_native::NativeFbClient<rsfbclient::DynLoad>>),
}

/// Shared, so calls can move to a blocking thread.
pub type Shared = Arc<Mutex<Conn>>;

macro_rules! with_conn {
    ($conn:expr, |$c:ident| $body:expr) => {
        match &mut *$conn {
            Conn::Server($c) => $body,
            Conn::Embedded($c) => $body,
        }
    };
}

fn failed(code: &str, e: impl std::fmt::Display) -> DbError {
    DbError::new(code, e.to_string())
}

/// Runs `f` with the connection on a blocking thread.
async fn run<T: Send + 'static>(
    shared: &Shared,
    f: impl FnOnce(&mut Conn) -> Result<T, DbError> + Send + 'static,
) -> Result<T, DbError> {
    let shared = shared.clone();
    tokio::task::spawn_blocking(move || {
        let mut conn = shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut conn)
    })
    .await
    .map_err(|e| failed(codes::QUERY_FAILED, e))?
}

/// Opens the connection of `url` (see `tdr_core::schema::firebird_url`) and
/// checks the version.
pub async fn connect(url: &str) -> Result<Shared, DbError> {
    let target = parse_firebird_url(url)
        .ok_or_else(|| DbError::new(codes::BAD_URL, format!("not a Firebird URL: {url}")))?;
    let conn = tokio::task::spawn_blocking(move || open(target))
        .await
        .map_err(|e| failed(codes::CONNECT_FAILED, e))??;
    let shared = Arc::new(Mutex::new(conn));
    let version = engine_version(&shared).await?;
    if major(&version).is_none_or(|m| m < 5) {
        return Err(DbError::new(
            codes::FIREBIRD_VERSION_UNSUPPORTED,
            format!("Firebird {version} – Freya TDE supports Firebird 5 and newer"),
        ));
    }
    Ok(shared)
}

fn open(target: FirebirdTarget) -> Result<Conn, DbError> {
    let connect_error = |e: rsfbclient::FbError| {
        let text = e.to_string();
        // Firebird meldet falsches Passwort/unbekannten Nutzer mit 335544472.
        if text.contains("335544472") || text.to_lowercase().contains("password") {
            DbError::new(codes::AUTH_FAILED, text)
        } else {
            DbError::new(codes::CONNECT_FAILED, text)
        }
    };
    match target {
        FirebirdTarget::Server {
            host,
            port,
            database,
            user,
            password,
        } => {
            let mut builder = rsfbclient::builder_pure_rust();
            builder
                .host(host)
                .port(port)
                .db_name(database)
                .user(user)
                .pass(password)
                .charset(rsfbclient::charset::UTF_8);
            Ok(Conn::Server(builder.connect().map_err(connect_error)?))
        }
        FirebirdTarget::Embedded { file, user } => {
            // Relativ wie im Programm, das neben `target/debug/<programm>` liegt
            // (der Helfer läuft im Projektordner).
            let path = std::path::PathBuf::from(&file);
            let file = if path.is_absolute() {
                file
            } else {
                std::env::current_dir()
                    .unwrap_or_default()
                    .join("target")
                    .join("debug")
                    .join(path)
                    .display()
                    .to_string()
            };
            // Zur Entwurfszeit nie eine Datei anlegen.
            if !std::path::Path::new(&file).is_file() {
                return Err(DbError::new(
                    codes::CONNECT_FAILED,
                    format!(
                        "{file} does not exist yet (the program creates it with create_if_missing)"
                    ),
                ));
            }
            let (root, library) = runtime()?;
            let mut builder = rsfbclient::builder_native()
                .with_dyn_load(library.display().to_string())
                .with_embedded();
            builder
                .db_name(file)
                .user(user)
                .charset(rsfbclient::charset::UTF_8);
            // macOS: Firebird lädt ICU relativ zum Arbeitsordner (siehe Pack).
            let previous = if cfg!(target_os = "macos") {
                let previous = std::env::current_dir().ok();
                let _ = std::env::set_current_dir(&root);
                previous
            } else {
                None
            };
            let conn = builder.connect();
            if let Some(previous) = previous {
                let _ = std::env::set_current_dir(previous);
            }
            Ok(Conn::Embedded(conn.map_err(connect_error)?))
        }
    }
}

/// The runtime the IDE names (`FREYA_TDE_FIREBIRD`) and its client library.
fn runtime() -> Result<(std::path::PathBuf, std::path::PathBuf), DbError> {
    let root = std::env::var_os("FREYA_TDE_FIREBIRD")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| {
            DbError::new(
                codes::FIREBIRD_RUNTIME_MISSING,
                "no Firebird runtime (FREYA_TDE_FIREBIRD) for an embedded database",
            )
        })?;
    let names: &[&str] = if cfg!(windows) {
        &["fbclient.dll"]
    } else if cfg!(target_os = "macos") {
        &["lib/libfbclient.dylib"]
    } else {
        &["lib/libfbclient.so", "lib/libfbclient.so.2"]
    };
    let library = names
        .iter()
        .map(|n| root.join(n))
        .find(|p| p.is_file())
        .ok_or_else(|| {
            DbError::new(
                codes::FIREBIRD_RUNTIME_MISSING,
                format!("no Firebird client library in {}", root.display()),
            )
        })?;
    Ok((root, library))
}

/// The `FIREBIRD` root for the engine; set once at the helper's start.
pub fn prepare_environment() {
    if let Some(root) = std::env::var_os("FREYA_TDE_FIREBIRD")
        && std::env::var_os("FIREBIRD").is_none()
    {
        // SAFETY: called at the start of main, before any other thread exists.
        unsafe { std::env::set_var("FIREBIRD", root) };
    }
}

fn major(version: &str) -> Option<u32> {
    version.split('.').next()?.trim().parse().ok()
}

async fn engine_version(shared: &Shared) -> Result<String, DbError> {
    run(shared, |conn| {
        let row: Option<(String,)> = with_conn!(conn, |c| c.query_first(
            "SELECT rdb$get_context('SYSTEM', 'ENGINE_VERSION') FROM rdb$database",
            ()
        ))
        .map_err(|e| failed(codes::QUERY_FAILED, e))?;
        Ok(row.map(|(v,)| v).unwrap_or_default())
    })
    .await
}

/// `Firebird 5.0.4`.
pub async fn server(shared: &Shared) -> Result<String, DbError> {
    Ok(format!("Firebird {}", engine_version(shared).await?))
}

fn query(conn: &mut Conn, sql: &str) -> Result<Vec<Row>, DbError> {
    with_conn!(conn, |c| c.query::<(), Row>(sql, ())).map_err(|e| failed(codes::QUERY_FAILED, e))
}

fn text(row: &Row, i: usize) -> String {
    row.get::<Option<String>>(i)
        .ok()
        .flatten()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn small(row: &Row, i: usize) -> i16 {
    row.get::<Option<i16>>(i).ok().flatten().unwrap_or(0)
}

/// Unquoted Firebird names are stored upper case; shown (and used as Rust
/// field names) lower case. Quoted mixed-case names stay as they are.
fn display_name(name: &str) -> String {
    if name.chars().any(|c| c.is_ascii_lowercase()) {
        name.to_owned()
    } else {
        name.to_ascii_lowercase()
    }
}

/// The SQL type of a catalog field (`RDB$FIELDS`).
fn field_type(
    kind: i16,
    sub_type: i16,
    scale: i16,
    precision: i16,
    chars: i16,
    length: i16,
) -> String {
    let numeric = |p: i16| {
        let name = if sub_type == 2 { "DECIMAL" } else { "NUMERIC" };
        format!(
            "{name}({}, {})",
            if precision > 0 { precision } else { p },
            -scale
        )
    };
    match kind {
        7 if scale < 0 => numeric(4),
        8 if scale < 0 => numeric(9),
        16 if scale < 0 => numeric(18),
        26 if scale < 0 => numeric(38),
        7 => "SMALLINT".into(),
        8 => "INTEGER".into(),
        16 => "BIGINT".into(),
        26 => "INT128".into(),
        10 => "FLOAT".into(),
        27 => "DOUBLE PRECISION".into(),
        12 => "DATE".into(),
        13 => "TIME".into(),
        35 => "TIMESTAMP".into(),
        28 => "TIME WITH TIME ZONE".into(),
        29 => "TIMESTAMP WITH TIME ZONE".into(),
        14 => format!("CHAR({})", if chars > 0 { chars } else { length }),
        37 => format!("VARCHAR({})", if chars > 0 { chars } else { length }),
        261 if sub_type == 1 => "BLOB SUB_TYPE TEXT".into(),
        261 => "BLOB".into(),
        23 => "BOOLEAN".into(),
        24 => "DECFLOAT(16)".into(),
        25 => "DECFLOAT(34)".into(),
        other => format!("TYPE {other}"),
    }
}

/// The SQL type of a described column (`SQL_*` codes of the API).
fn described_type(sql_type: u32, sub_type: i16, scale: i16, length: i16) -> String {
    let numeric = |p: u32| format!("NUMERIC({p}, {})", -scale);
    match sql_type {
        500 if scale < 0 => numeric(4),
        496 if scale < 0 => numeric(9),
        580 if scale < 0 => numeric(18),
        32752 if scale < 0 => numeric(38),
        500 => "SMALLINT".into(),
        496 => "INTEGER".into(),
        580 => "BIGINT".into(),
        32752 => "INT128".into(),
        482 => "FLOAT".into(),
        480 | 530 => "DOUBLE PRECISION".into(),
        570 => "DATE".into(),
        560 => "TIME".into(),
        510 => "TIMESTAMP".into(),
        32756 | 32750 => "TIME WITH TIME ZONE".into(),
        32754 | 32748 => "TIMESTAMP WITH TIME ZONE".into(),
        452 => format!("CHAR({length})"),
        448 => format!("VARCHAR({length})"),
        520 if sub_type == 1 => "BLOB SUB_TYPE TEXT".into(),
        520 => "BLOB".into(),
        32764 => "BOOLEAN".into(),
        32760 => "DECFLOAT(16)".into(),
        32762 => "DECFLOAT(34)".into(),
        other => format!("TYPE {other}"),
    }
}

/// Tables and views with columns (and primary keys), procedures and
/// functions – user objects only.
pub async fn schema(shared: &Shared) -> Result<Schema, DbError> {
    let server = server(shared).await?;
    let (relations, fields, keys, procedures, functions) = run(shared, |conn| {
        let relations = query(
            conn,
            "SELECT r.RDB$RELATION_NAME, CASE WHEN r.RDB$VIEW_BLR IS NULL THEN 0 ELSE 1 END \
             FROM RDB$RELATIONS r WHERE COALESCE(r.RDB$SYSTEM_FLAG, 0) = 0 \
             ORDER BY r.RDB$RELATION_NAME",
        )?;
        let fields = query(
            conn,
            "SELECT rf.RDB$RELATION_NAME, rf.RDB$FIELD_NAME, f.RDB$FIELD_TYPE, \
             f.RDB$FIELD_SUB_TYPE, f.RDB$FIELD_SCALE, f.RDB$FIELD_PRECISION, \
             f.RDB$CHARACTER_LENGTH, f.RDB$FIELD_LENGTH, \
             COALESCE(rf.RDB$NULL_FLAG, f.RDB$NULL_FLAG, 0) \
             FROM RDB$RELATION_FIELDS rf \
             JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = rf.RDB$FIELD_SOURCE \
             JOIN RDB$RELATIONS r ON r.RDB$RELATION_NAME = rf.RDB$RELATION_NAME \
             WHERE COALESCE(r.RDB$SYSTEM_FLAG, 0) = 0 \
             ORDER BY rf.RDB$RELATION_NAME, rf.RDB$FIELD_POSITION",
        )?;
        let keys = query(
            conn,
            "SELECT rc.RDB$RELATION_NAME, s.RDB$FIELD_NAME FROM RDB$RELATION_CONSTRAINTS rc \
             JOIN RDB$INDEX_SEGMENTS s ON s.RDB$INDEX_NAME = rc.RDB$INDEX_NAME \
             WHERE rc.RDB$CONSTRAINT_TYPE = 'PRIMARY KEY'",
        )?;
        let procedures = query(
            conn,
            "SELECT p.RDB$PROCEDURE_NAME, pp.RDB$PARAMETER_NAME, pp.RDB$PARAMETER_TYPE, \
             f.RDB$FIELD_TYPE, f.RDB$FIELD_SUB_TYPE, f.RDB$FIELD_SCALE, f.RDB$FIELD_PRECISION, \
             f.RDB$CHARACTER_LENGTH, f.RDB$FIELD_LENGTH \
             FROM RDB$PROCEDURES p \
             LEFT JOIN RDB$PROCEDURE_PARAMETERS pp ON pp.RDB$PROCEDURE_NAME = p.RDB$PROCEDURE_NAME \
                AND pp.RDB$PACKAGE_NAME IS NOT DISTINCT FROM p.RDB$PACKAGE_NAME \
             LEFT JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = pp.RDB$FIELD_SOURCE \
             WHERE COALESCE(p.RDB$SYSTEM_FLAG, 0) = 0 AND p.RDB$PACKAGE_NAME IS NULL \
             ORDER BY p.RDB$PROCEDURE_NAME, pp.RDB$PARAMETER_TYPE, pp.RDB$PARAMETER_NUMBER",
        )?;
        let functions = query(
            conn,
            "SELECT fn.RDB$FUNCTION_NAME, a.RDB$ARGUMENT_NAME, a.RDB$ARGUMENT_POSITION, \
             f.RDB$FIELD_TYPE, f.RDB$FIELD_SUB_TYPE, f.RDB$FIELD_SCALE, f.RDB$FIELD_PRECISION, \
             f.RDB$CHARACTER_LENGTH, f.RDB$FIELD_LENGTH, fn.RDB$RETURN_ARGUMENT \
             FROM RDB$FUNCTIONS fn \
             LEFT JOIN RDB$FUNCTION_ARGUMENTS a ON a.RDB$FUNCTION_NAME = fn.RDB$FUNCTION_NAME \
                AND a.RDB$PACKAGE_NAME IS NOT DISTINCT FROM fn.RDB$PACKAGE_NAME \
             LEFT JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = a.RDB$FIELD_SOURCE \
             WHERE COALESCE(fn.RDB$SYSTEM_FLAG, 0) = 0 AND fn.RDB$PACKAGE_NAME IS NULL \
             ORDER BY fn.RDB$FUNCTION_NAME, a.RDB$ARGUMENT_POSITION",
        )?;
        Ok((relations, fields, keys, procedures, functions))
    })
    .await?;
    let keys: Vec<(String, String)> = keys.iter().map(|r| (text(r, 0), text(r, 1))).collect();
    let mut tables: Vec<Table> = relations
        .iter()
        .map(|r| Table {
            schema: String::new(),
            name: display_name(&text(r, 0)),
            kind: if small(r, 1) == 1 {
                TableKind::View
            } else {
                TableKind::Table
            },
            columns: Vec::new(),
        })
        .collect();
    for f in &fields {
        let (relation, field) = (text(f, 0), text(f, 1));
        let sql_type = field_type(
            small(f, 2),
            small(f, 3),
            small(f, 4),
            small(f, 5),
            small(f, 6),
            small(f, 7),
        );
        let mut column = Column::new(
            Driver::Firebird,
            display_name(&field),
            sql_type,
            Some(small(f, 8) == 0),
        );
        column.primary_key = keys.iter().any(|(r, k)| *r == relation && *k == field);
        let name = display_name(&relation);
        if let Some(table) = tables.iter_mut().find(|t| t.name == name) {
            table.columns.push(column);
        }
    }
    let mut routines: Vec<Routine> = Vec::new();
    for p in &procedures {
        let name = display_name(&text(p, 0));
        if routines.last().is_none_or(|r| r.name != name) {
            routines.push(Routine {
                schema: String::new(),
                name: name.clone(),
                kind: RoutineKind::Procedure,
                arguments: String::new(),
                returns: None,
            });
        }
        let parameter = text(p, 1);
        if parameter.is_empty() {
            continue;
        }
        let ty = field_type(
            small(p, 3),
            small(p, 4),
            small(p, 5),
            small(p, 6),
            small(p, 7),
            small(p, 8),
        );
        let entry = format!("{} {ty}", display_name(&parameter));
        let routine = routines.last_mut().expect("pushed");
        // 0 = Eingabe, 1 = Ausgabe (RETURNS).
        if small(p, 2) == 0 {
            if !routine.arguments.is_empty() {
                routine.arguments.push_str(", ");
            }
            routine.arguments.push_str(&entry);
        } else {
            let returns = routine.returns.get_or_insert_with(String::new);
            if !returns.is_empty() {
                returns.push_str(", ");
            }
            returns.push_str(&entry);
        }
    }
    for f in &functions {
        let name = display_name(&text(f, 0));
        if routines
            .last()
            .is_none_or(|r| r.name != name || r.kind != RoutineKind::Function)
        {
            routines.push(Routine {
                schema: String::new(),
                name: name.clone(),
                kind: RoutineKind::Function,
                arguments: String::new(),
                returns: None,
            });
        }
        let ty = field_type(
            small(f, 3),
            small(f, 4),
            small(f, 5),
            small(f, 6),
            small(f, 7),
            small(f, 8),
        );
        let routine = routines.last_mut().expect("pushed");
        // Die Rückgabe ist das Argument an der Stelle RDB$RETURN_ARGUMENT (meist 0).
        if small(f, 2) == small(f, 9) && text(f, 1).is_empty() {
            routine.returns = Some(ty);
        } else if !text(f, 1).is_empty() {
            if !routine.arguments.is_empty() {
                routine.arguments.push_str(", ");
            }
            routine
                .arguments
                .push_str(&format!("{} {ty}", display_name(&text(f, 1))));
        }
    }
    Ok(Schema {
        server,
        tables,
        routines,
    })
}

/// The result columns and parameters of `sql`, prepared but not run.
pub async fn describe(shared: &Shared, sql: &str) -> Result<Described, DbError> {
    let sql = sql.to_owned();
    let description = run(shared, move |conn| {
        with_conn!(conn, |c| c.describe_statement(&sql, false))
            .map_err(|e| failed(codes::QUERY_FAILED, e))
    })
    .await?;
    let columns = description
        .columns
        .iter()
        .map(|c| {
            Column::new(
                Driver::Firebird,
                display_name(&c.name),
                described_type(c.sql_type, c.sub_type, c.scale, c.length),
                Some(c.nullable),
            )
        })
        .collect();
    Ok(Described {
        columns,
        parameters: Some(description.parameters.len()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_types() {
        assert_eq!(display_name("FREYA_EDIT"), "freya_edit");
        assert_eq!(display_name("MixedCase"), "MixedCase");
        assert_eq!(field_type(16, 0, 0, 0, 0, 8), "BIGINT");
        assert_eq!(field_type(16, 1, -2, 10, 0, 8), "NUMERIC(10, 2)");
        assert_eq!(field_type(37, 0, 0, 0, 100, 400), "VARCHAR(100)");
        assert_eq!(field_type(261, 1, 0, 0, 0, 8), "BLOB SUB_TYPE TEXT");
        assert_eq!(described_type(448, 0, 0, 400), "VARCHAR(400)");
        assert_eq!(described_type(580, 0, -2, 8), "NUMERIC(18, 2)");
        assert_eq!(described_type(32764, 0, 0, 1), "BOOLEAN");
        assert_eq!(major("5.0.4"), Some(5));
        assert_eq!(major("4.0.7"), Some(4));
    }
}

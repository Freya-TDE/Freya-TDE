# components/

Nicht-visuelle Komponenten-Packs (SQLx, Axum, Tokio …), aufbauend auf `tdr-core`.
Auf der Designfläche nur als Icon, ohne Rendering.
*Non-visual component packs (SQLx, Axum, Tokio …), built on `tdr-core`. Shown as icons only.*

Jedes Pack ist ein Ordner mit einer `pack.toml`; Codegen-Templates stehen im Abschnitt
`[component.codegen]` oder als Datei daneben (`init-file`).
*Each pack is a directory with a `pack.toml`; code generation templates live in
`[component.codegen]` or in files next to it (`init-file`).*

| Pack | Typen / types | Fähigkeiten / capabilities |
|---|---|---|
| `tokio` | `Runtime` | stellt `tokio.runtime` bereit |
| `sqlx` | `Pool`, `Query` | `sqlx.pool`, `sqlx.query`; Pool braucht `tokio.runtime`, Query braucht `sqlx.pool`; `driver` = Postgres, MySql, Sqlite |
| `redis` | `Client`, `Read` | `redis.client`; Client braucht `tokio.runtime`, Read braucht `redis.client`; Read ist Datenquelle (`data.rows`) |
| `axum` | `Router` | `http.router`; braucht `sqlx.pool` nur, wenn eine Query angehängt ist; lauscht beim Start auf `bind` (`on_start`, `on_error`) |
| `ws` | `Client`, `Endpoint` | Client (ws://, wss://) braucht `tokio.runtime`; Endpoint hängt sich an einen `http.router` |
| `http` | `Client`, `Request` | `http.client` (reqwest); Request braucht `http.client`, ist wahlweise Datenquelle (`data.rows`) |
| `firebird` | `Connection`, `Query` | `firebird.connection` (nur **Firebird 5 und neuer**, Server oder Embedded); Connection braucht `tokio.runtime`, Query braucht `firebird.connection` und ist Datenquelle (`data.rows`) |

## Ereignisse aus dem Hintergrund / events from the background

Komponenten, die auf Tokio arbeiten (WebSocket, HTTP, Axum), rufen ihre Handler über eine Warteschlange des
Formulars bzw. Datenmoduls auf (`freya_queue`, `crate::app::Queue`): Tasks stellen Aufrufe ein, das Formular
arbeitet sie in `freya_take_data` mit `&mut self` ab – im UI-Thread, geweckt wie bei der Datenbindung. Ein
**Datenmodul** mit solchen Komponenten (z. B. `services` mit Axum) läuft nach `started` als eigener Tokio-Task
(`freya_run`); ohne Oberfläche wartet `run()` dann bis zum Abbruch. Bei Flutter bewahrt die Brücke die App auf
und bedient die Datenmodule selbst. In einer Bibliothek ruft der Aufrufer `app.services.freya_run()` selbst.
*Components working on Tokio reach their handlers through the form's (or data module's) queue; a data module
with such components runs as its own Tokio task.*

Dafür gibt es im Pack-Format unter `[component.codegen]` (nur nicht-visuelle Komponenten):

| Schlüssel | Bedeutung |
|---|---|
| `start` / `start-file` | Anweisungen beim Start des Formulars (`freya_start_data`), z. B. verbinden, lauschen |
| `methods` / `methods-file` | Methoden am Formular, z. B. `pub fn {{ name }}_send(&self, …)` |
| `attach-to`, `attach` | hängt in `App::init` etwas an das Ziel einer Verweis-Eigenschaft: `let ziel = ziel<attach>;` (`this` = eigene Variable), z. B. `.route({{ rust.path }}, {{ this }}.route())` |
| `helpers` / `helpers-file` | Typen und Funktionen für `app.gen.rs`, einmal je Typ (`crate::app::WsHub`) |

`start` und `methods` sehen `name`, `form`, `form_struct`, `props`, `rust` (Verweise im selben Formular als
`self.<name>`), `events` und `refs`; einen Handler ruft man mit
`self.freya_queue.clone()` … `queue.push(move |f| f.{{ events.on_message }}(&text))`.

## WebSocket (`ws`)

`Client` verbindet sich mit `url` (ws:// oder wss://; TLS über rustls, Provider über `tls`: `AwsLc` mit
Post-Quanten-Schlüsseltausch oder `Ring`, Wurzelzertifikate von
webpki-roots), beim Öffnen des Formulars (`auto_connect`) oder mit `self.<name>_connect()`. Ereignisse
`on_open`, `on_message(text)`, `on_close(reason)`, `on_error(message)`; Methoden `<name>_send(text) -> bool`,
`<name>_close()`, `<name>_is_open()`. `Endpoint` ist ein WebSocket-Pfad (`path`, Standard `/ws`) am Axum-`Router`
(`router`): `on_connect(client)`, `on_message(client, text)`, `on_disconnect(client)`; Methoden
`<name>_send(client, text)`, `<name>_broadcast(text)`, `<name>_clients()`, `<name>_disconnect(client)`.
Nachrichten sind Text (binäre kommen als UTF-8-Text an).
*WebSocket client (ws/wss) and endpoint on an Axum router; text messages, handlers through the queue.*

## HTTP (`http`, reqwest)

`Client` ist ein vorbereiteter `reqwest::Client` (`base_url`, `timeout`, `user_agent`, `headers` als
`Name: Wert`; TLS über rustls, Provider über `tls`: `AwsLc` (Vorgabe, Post-Quanten) oder `Ring`). `Request` (`client`, `method`, `url` – absolut oder Pfad nach der
Basis-URL –, `body`, `content_type`) schickt mit `self.<name>_send()` bzw. `self.<name>_send_body(text)` im
Hintergrund; die Antwort kommt als `on_response(status, body)` (jeder Status), Fehler als `on_error(message)`.
Wahlweise ist eine Request **Datenquelle** für Listen und DataGrid: die JSON-Antwort (bzw. das Feld unter
`rows`, z. B. `data.items`) ist ein Array von Objekten, die Spalten stehen unter `columns`
(`id: i64`, `note: Option<String>`; gelesen mit serde). Eigener Code im Handler nutzt den Client direkt:
`let (client, url) = self.<request>.clone();`.
*`Client` is a prepared reqwest client; `Request` sends in the background and reports `on_response`; optionally
it is a data source (JSON rows).*

## SQLx-Treiber / SQLx drivers

Der Pool hat die Eigenschaft `driver` (Postgres, MySql, Sqlite). Sie bestimmt den Pool-Typ (`sqlx::PgPool`,
`MySqlPool`, `SqlitePool`), das Cargo-Feature (`postgres`, `mysql`, `sqlite`) und über den Verweis `pool` auch den
Feldtyp der Query und den Zeilentyp von `on_row` (`PgRow`, `MySqlRow`, `SqliteRow`). Platzhalter in SQL
schreibt der Entwickler im Stil der Datenbank (`$1` bei Postgres und SQLite, `?` bei MySQL).
*The pool's `driver` selects pool type, Cargo feature, the query's field type and the row type.*

Dafür gibt es zwei allgemeine Bausteine im Pack-Format / two general pack features:

```toml
# Cargo-Abhängigkeit nur bei passendem Eigenschaftswert / dependency only for a matching property value
cargo = [{ crate = "sqlx", version = "0.9", features = ["mysql"], when = { driver = "MySql" } }]
# Templates sehen verwiesene Komponenten / templates see referenced components
type = "(sqlx::{{ {'Postgres': 'PgPool', 'MySql': 'MySqlPool', 'Sqlite': 'SqlitePool'}[refs.pool.props.driver] }}, &'static str)"
```

Spaltentypen aus anderen Crates (`chrono::…`, `serde_json::…`, `uuid::…`, `rust_decimal::…`) bringen das
SQLx-Feature und das Crate selbst in die `Cargo.toml` (Bedingung `uses = { columns = "chrono::" }`: die
Eigenschaft enthält den Text, bei Listen ein Eintrag). `rust_decimal` gibt es in SQLx nicht für SQLite. Listen und
DataGrid zeigen Werte mit `to_string()`, Vektoren (`Vec<u8>`, Arrays) mit `{:?}`.
*Column types from other crates add the SQLx feature and the crate (`uses` condition).*

Auch Parametertypen von Ereignissen dürfen solche Templates sein (`props`, `refs`); Objektinspektor und
Handler-Stubs zeigen den aufgelösten Typ.

## Redis

`Client` ist ein `redis::aio::ConnectionManager` (redis-rs 1.8, BSD-3-Clause), der sich nach Abbrüchen selbst neu
verbindet; ein Handler schickt Befehle über einen Klon (`let mut c = self.cache.clone();
redis::AsyncCommands::set(&mut c, "k", "v").await?`). `Read` liefert Redis-Daten als Zeilen für Listen und DataGrid;
die Spalten folgen aus `kind` (oder stehen von Hand in `columns`, z. B. `score: Option<i64>`):

| `kind` | Befehl / command | Spalten / columns |
|---|---|---|
| `List` | `LRANGE key 0 -1` | `value: String` |
| `Set` | `SMEMBERS key` (sortiert) | `value: String` |
| `SortedSet` | `ZRANGE key 0 -1 WITHSCORES` | `member: String`, `score: f64` |
| `Hash` | `HGETALL key` | `field: String`, `value: String` |
| `Keys` | `SCAN MATCH key` (Muster) | `key: String` |

Werte werden mit `parse` in den Spaltentyp gewandelt. Allgemein im Pack-Format: `[component.data] columns` ist ein
Template, das die Spalten aus den Eigenschaften ableitet (gilt, wenn `columns` leer ist).
*`Client` is a self-reconnecting connection manager; `Read` turns a list, set, sorted set, hash or key pattern into
rows; its columns follow `kind`.*

## Firebird

Nur **Firebird 5 und neuer**: beim Verbinden prüft das Programm `ENGINE_VERSION`, darunter bricht es mit
`firebird_version_unsupported` ab. Treiber ist rsfbclient 0.31 (MIT; synchron, die Aufrufe laufen über
`spawn_blocking` auf Tokio), Pool r2d2_firebird. `Connection` hat zwei Arten (`mode`):

| `mode` | Verbindung / connection | braucht / needs |
|---|---|---|
| `Server` | Firebird-Server über das Netz (`host`, `port`, `database` = Alias oder Pfad auf dem Server, `user`, `password`); reiner Rust-Client mit Srp256 und Leitungsverschlüsselung | kein `fbclient` |
| `Embedded` | die Datenbankdatei (`database`, relativ zum Programmordner) im Programm selbst; `create_if_missing` legt sie an | die Firebird-5-Laufzeit in `<Programm>/firebird` (`fbclient`, `plugins/Engine13`, `firebird.msg`, `intl/`, `tzdata/`; `FREYA_TDE_FIREBIRD` geht vor), `FIREBIRD` wird darauf gesetzt |

Beides ergibt `crate::app::FirebirdPool` mit `query(sql, params)` (Zeilen `rsfbclient::Row`), `execute(sql, params)`
und `engine_version()`; Parameter mit `?` als `Vec<rsfbclient::SqlType>` (`rsfbclient::IntoParam::into_param(x)`).
Spalten liest `crate::app::firebird_get::<T>(row, "name")` über den Namen (ohne Groß-/Kleinschreibung – Firebird
speichert Namen groß). `Query` (Verbindung und SQL) ist Datenquelle für Listen, DataGrid, DataSet und Felder und
schreibt bearbeitete Zeilen mit `table`/`key` zurück (`UPDATE … ?`, `INSERT`, `DELETE`). Die Laufzeit lädt Freya TDE
selbst: Version und SHA-256 je System stehen in `firebird/runtime.toml` (offizielle Pakete von GitHub), ausgepackt
im Cache (`<cache>/freya-tde/firebird/<version>/<system>/`), nach jedem Bauen eines Projekts mit Embedded-Verbindung
nach `target/<profil>/firebird/` gelegt – mit eigener `firebird.conf` (`ServerMode = SuperClassic`, mehrere Prozesse
dürfen dieselbe Datei öffnen) und den Lizenztexten (IPL, IDPL). Für eigene Skripte und Releases:
`freya-tde --firebird-runtime <programm>`. Linux: `libtommath` fehlt im offiziellen Paket und kommt aus dem System
(Warnung `firebird_libtommath_missing`, wenn es fehlt). macOS: aus dem `.pkg` (xar, gzip, cpio); die Bibliotheken
verweisen auf `@loader_path` statt auf das Framework und werden neu signiert (braucht die Xcode-Kommandozeilenwerkzeuge);
ICU lädt Firebird dort relativ zum Arbeitsordner, deshalb wechselt das Programm für das erste Öffnen kurz in die
Laufzeit. Windows: nur x64.
Zur Entwurfszeit zeigt das Fenster „Datenbank“ Tabellen, Sichten, Spalten, Prozeduren und Funktionen; „Verbindung
testen“ und „columns aus Datenbank übernehmen“ gehen über den Helfer `freya-tde-db` (Embedded mit der Laufzeit aus
dem Cache, die Datei wird nie angelegt, relative Pfade ab `target/debug/`).
*Firebird 5 and newer only: server (pure Rust, no fbclient) or embedded (runtime in `<program>/firebird`), both as
`FirebirdPool`; `Query` is a data source with write back; schema browser through `freya-tde-db`.*

## Datenquelle für Listen / data source for lists

Die SQLx-`Query` ist eine Datenquelle (`[component.data]`, Fähigkeit `data.rows`): Unter `columns` stehen ihre
Spalten mit Typ (`id: i64`, `name: String`, `note: Option<String>`). Eine DropDown/ListBox/ComboBox … wählt im
Objektinspektor `data_source` (die Query), `display_field` (angezeigte Spalte), `value_field` (Schlüssel) und
`load` (`Start` = beim Öffnen laden, `Manual` = `self.<liste>_reload()`). Die `columns` liest der Objektinspektor auf
Wunsch aus der Datenbank (Abschnitt „Datenbank“ → „Aus Datenbank übernehmen“, über den Helfer `freya-tde-db`). Geladen wird im Hintergrund auf Tokio;
`self.<liste>_selected_value()` liefert den Schlüssel der Auswahl, typisiert nach `columns`. Ein **DataGrid** zeigt
alle (oder unter `fields` gewählte) Spalten mit Titeln aus `headers`; `self.<grid>_selected_row()` liefert die ganze
Zeile als Struct (`CustomerGridRow { id, name, … }`).
*The SQLx `Query` is a data source: list widgets pick it as `data_source` plus display and value columns.*

```toml
[component.data]
fetch = "sqlx::query(source.1).fetch_all(&source.0).await?"     # Zeilen; `source` = Wert der Komponente
get = "sqlx::Row::try_get::<{{ type }}, _>({{ row }}, {{ column | rust_str }})?"
```

## Neues Pack / new pack

1. Ordner `components/<name>/` mit `pack.toml` anlegen – Vorlage: `sqlx/pack.toml`. Symbol: `icon = "…"`,
   eigenes als `icons/<name>.png` (48 × 48 px) im Pack-Ordner, sonst aus dem Satz der IDE.
2. Schema-Referenz: Modul-Doku von `tdr_core::pack` (`cargo doc -p tdr-core --open`).
3. Prüfen / check: `cargo run -p tdr-core --example check_packs -- components`

## Codegen

```toml
[component.codegen]
type = "sqlx::PgPool"     # Rust-Typ des Feldes (Template) / field type
async = true              # init nutzt .await → braucht eine Runtime / needs a runtime
init = """
sqlx::postgres::PgPoolOptions::new()
    .max_connections({{ rust.max_connections }})
    .connect({{ rust.url }})
    .await?
"""
share = "clone"           # clone | arc | ref – wie abhängige Komponenten es bekommen
# entry = "#[tokio::main]"   # nur die Runtime: Attribut für run() bei async-Backends
# runtime = "tokio::runtime::Builder::new_multi_thread().enable_all().build()?"
#                             # nur die Runtime: von Hand gebaut, wenn die UI den Hauptthread belegt
```

Im Template / in templates: `props.<name>` (Wert als Daten), `rust.<name>` (fertiger
Rust-Ausdruck, Verweise als Abhängigkeit), `events.<name>` (Handler), `name`, `form`.
Details: Modul-Doku von `tdr_core::codegen`.

Pflichtangaben / mandatory: `name`, `version` (major.minor.patch), `license` und
`generated-code-license` (Lizenz des erzeugten Codes / license of the generated code).

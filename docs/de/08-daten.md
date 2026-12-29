# 8 Datenbanken und Datenbindung

[Inhalt](README.md) · zurück: [7 Komponenten-Packs](07-packs.md) · weiter: [9 Erzeugter und eigener Code](09-code.md)

Vorbild sind Delphis `TQuery`, `TDataSet`, `TDBGrid`, `TDBEdit`, `TDBNavigator` und `TDBLookupComboBox`: Eine
Datenquelle liefert Zeilen, ein DataSet hält sie mit einem aktuellen Datensatz, Tabellen, Felder und ein
Navigator zeigen und bewegen ihn – ohne dass man den Lade- oder Speicher-Code selbst schreibt.

## Datenquellen

Eine Datenquelle ist ein Typ mit einem Abschnitt `[component.data]` – etwa die SQLx-`Query` (SQL plus Pool),
`redis/Read` oder `http/Request`. Ihre Eigenschaft `columns` nennt die Spalten mit Rust-Typ:

```text
id: i64
name: String
geboren: Option<chrono::NaiveDate>
```

Die Spalten lassen sich von Hand eintragen oder im Objektinspektor per „columns aus Datenbank übernehmen“
direkt aus der Datenbank holen.

## Das DataSet

Das **DataSet** (Palette „Data“, nicht-visuell) ist das Bindeglied: Es lädt die Zeilen seiner Datenquelle
(`source`, z. B. eine SQLx-`Query`, auch aus dem Datenmodul `services`) und merkt sich den **aktuellen
Datensatz** und den gerade bearbeiteten. Eigenschaften: `source`, `load` (Start oder Manual) und `read_only`.
Alles, was an einem DataSet hängt, zeigt denselben Datensatz: wählt man im Grid eine Zeile, zeigen die Felder
sie; blättert der Navigator weiter, folgt das Grid.

Der Generator schreibt je DataSet ein Zeilen-Struct `<DataSet>Row` mit allen Spalten und die Methoden
`<ds>_reload()`, `<ds>_current()`, `<ds>_first()`/`_prior()`/`_next()`/`_last()`/`_goto(index)`,
`<ds>_edit()`, `<ds>_edit_field(spalte, text)`, `<ds>_post()`, `<ds>_cancel()`, `<ds>_insert()` und
`<ds>_delete()` – alles auch aus eigenem Code aufrufbar.

Vorerst muss das DataSet im selben Formular liegen wie die Widgets, die es zeigen (die Datenquelle darf in
einem Datenmodul liegen). DataSets in Datenmodulen und Master/Detail kommen später.

## Tabellen, Felder und Navigator

- **DataGrid:** `data_source` zeigt auf ein DataSet; `fields`/`headers` wählen und benennen die Spalten,
  `value_field` die Schlüsselspalte für `<grid>_selected_value()`. Die gewählte Zeile ist der aktuelle
  Datensatz (`<grid>_selected_row()`).
- **Felder:** Jedes bindbare Widget – Label, Edit, CheckBox und in jedem Backend Memo, Switch und Slider
  (GTK und egui auch das Drehfeld, Slint die SpinBox) – hat in der
  Kategorie „Data“ des Objektinspektors `data_set` und `data_field`. Für `data_field` bietet der
  Objektinspektor die Spalten der Datenquelle zur Auswahl an. Ein gebundenes Feld zeigt die Spalte des
  aktuellen Datensatzes; was der Nutzer eintippt, geht in den Datensatz (ein eigener Handler für
  `on_change`/`on_toggle` wird danach trotzdem aufgerufen). Eine CheckBox braucht eine `bool`-Spalte,
  Zahlen-Widgets eine Zahlenspalte, Text passt zu jeder Spalte.
- **DataNavigator** (Palette „Data“): Knöpfe wie bei Delphi – Erster, Vorheriger, Nächster, Letzter, Neu,
  Löschen, Bearbeiten, Speichern, Verwerfen, Neu laden. `buttons` wählt die sichtbaren Knöpfe (leer = alle),
  `captions` zeigt Symbole (`|◀ ◀ ▶ ▶|` …) oder Wörter.

Woran man im Designer erkennt, was gebunden ist: Der Paletten-Tooltip sagt „an ein DataSet bindbar“, gebundene
Widgets tragen oben rechts ein kleines Datenbank-Abzeichen, ein gebundenes Feld ohne eigenen Text zeigt den
Spaltennamen wie `[name]`, und das Struktur-Fenster schreibt `→ dataset.spalte` dazu.

![Designer: DataSet „contacts“ in der Komponentenleiste, Grid, zwei gebundene Felder und der Navigator](../images/dataset-designer-de.png)

![Objektinspektor mit der Kategorie „Data“ (data_set, data_field mit Spaltenauswahl) und das Struktur-Fenster mit den Bindungen](../images/dataset-inspector-de.png) ![Struktur](../images/dataset-structure-de.png)

**Nachschlagelisten** (DropDown, ListBox, ImageScrollBox …) binden weiter direkt an eine Datenquelle:
`data_source`, `display_field`, `value_field` und `load`; dazu `<liste>_reload()` und
`<liste>_selected_value()`.

## Bearbeiten und Speichern

Bearbeitet wird wie bei einem `TDataSet`, über das Grid (`editable`), über Felder oder aus eigenem Code:

- Gespeichert wird **je Datensatz** – beim Wechsel zu einem anderen, mit Enter im Grid, mit „Speichern“ im
  Navigator oder `<ds>_post()`; **Esc** bzw. „Verwerfen“ verwirft.
- Eingaben werden nach dem Spaltentyp gelesen; „zwei“ in einer `i64`-Spalte wird abgelehnt. Bei `Option<…>`
  ist eine leere Eingabe `None`.
- Ereignisse am DataSet: `on_move(index)` (anderer Datensatz), `on_post(row, inserted) -> bool` (mit `false`
  bleibt der Datensatz in Bearbeitung, etwa für eine Prüfung), `on_delete(row) -> bool`,
  `on_post_error(error)`.
- `read_only` sperrt Bearbeiten, Neu und Löschen.

**Automatisch zurückschreiben:** Bekommt die SQLx-`Query` zusätzlich `table` und `key` (Schlüsselspalten),
erzeugt Freya TDE `UPDATE`, `INSERT` und `DELETE` mit gebundenen Parametern (`$1` bei PostgreSQL, `?` bei
MySQL und SQLite) und schreibt im Hintergrund. Mit `generated_key` lässt das `INSERT` den Schlüssel weg (die
Datenbank vergibt ihn), danach wird neu geladen. Ohne `table` gibt es nur die Ereignisse, und Sie schreiben
selbst. Getestet gegen SQLite, PostgreSQL und MariaDB.

Wie jedes Backend die Bearbeitung im Grid darstellt, steht in [Kapitel 16](16-probleme.md#grenzen-der-ui-backends).

## Firebird (nur Version 5 und neuer)

Das Pack `firebird` unterstützt **ausschließlich Firebird 5 und neuer**; beim Verbinden prüft das Programm die
Version und bricht bei älteren Servern mit `firebird_version_unsupported` ab. Eine `Connection` hat zwei Arten:

- **Server:** ein Firebird-Server im Netz (`host`, `port`, `database` als Alias oder Pfad auf dem Server, `user`,
  `password`). Der Client ist reines Rust – auf dem Rechner des Programms ist nichts zu installieren.
- **Embedded:** die Datenbankdatei liegt beim Programm und wird im Programm selbst geöffnet, ohne Server
  (`database`, relativ zum Programmordner; `create_if_missing` legt sie beim ersten Start an). Das ist die
  Entsprechung einer lokalen Einzelplatz-Datenbank.

Für Embedded braucht das Programm die Firebird-Laufzeit. Die lädt Freya TDE selbst: das offizielle Paket von
Firebird für Ihr System (Version und Prüfsumme fest im Pack), einmal in den Cache, und nach jedem Bauen legt es
den Embedded-Teil nach `target/<profil>/firebird/` neben das Programm – mit einer eigenen `firebird.conf`
(`ServerMode = SuperClassic`, damit Programm und Schema-Browser dieselbe Datei gleichzeitig öffnen können) und den
Lizenztexten (IPL, IDPL). Für ein Release legen Sie den Ordner mit aus; `freya-tde --firebird-runtime <programm>`
erledigt das auch in eigenen Skripten. Unter Linux kommt `libtommath` aus Ihrem System dazu (es fehlt im
offiziellen Paket), unter macOS brauchen Sie die Xcode-Kommandozeilenwerkzeuge; Windows: nur 64 Bit.

Eine `Query` ist wie bei SQLx Datenquelle für Listen, DataGrid, DataSet und gebundene Felder und schreibt mit
`table` und `key` zurück (Platzhalter `?`). Im eigenen Code nutzen Sie `self.<verbindung>.query(sql, params)` und
`execute(sql, params)` (`async`, Parameter als `rsfbclient::IntoParam::into_param(wert)`) und lesen Spalten mit
`crate::app::firebird_get::<T>(&row, "name")`. Getestet gegen Firebird 5.0.4 als Server und Embedded auf Linux,
Windows und macOS.

## Der Schema-Browser

![Fenster „Datenbank“ mit einer SQLite-Datenbank](../images/database-de.png)

**Fenster → Datenbank** (Strg+Umschalt+B) zeigt je SQLx-Pool und Firebird-Verbindung die Tabellen, Sichten,
Spalten (mit SQL- und Rust-Typ, Primärschlüssel), Funktionen und Prozeduren, je Redis-Client die Schlüssel. Im
Objektinspektor gibt es „Verbindung testen“ (Pool, Verbindung, Query) und „columns aus Datenbank übernehmen“.
Firebird-Embedded-Dateien öffnet der Schema-Browser mit der Laufzeit aus dem Cache (relative Pfade ab
`target/debug/`, wie das gebaute Programm sie sucht) und legt sie nie an.

Dahinter steht der Helfer `freya-tde-db` ([`db/README.md`](../../db/README.md)): ein eigener Prozess, mit dem
Freya TDE über JSON-Zeilen spricht. SQLite-Dateien öffnet er nur lesend und legt nie eine an; Passwörter in
URLs werden in der Anzeige maskiert.

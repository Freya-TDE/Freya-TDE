# CLAUDE.md – Freya TDE

Visuelle Entwicklungsumgebung für Rust im Delphi/Lazarus-Stil (RAD, Top-Down).

## Rahmenbedingungen

- Sprache: Rust >= 1.99.1, immer aktuelle Best Practices und aktuelle Edition.
- Kommunikation: Deutsch, Dokumentation: Deutsch/Englisch Code, Bezeichner und Commit-Messages: Englisch.
- Leitprinzip: "Alles kann, nichts muss". Dem Entwickler wird nichts vorgeschrieben.
- Lizenzen: keine kostenpflichtigen Abhängigkeiten, keine Lizenzprobleme.

## Arbeitsweise für Claude

- Erst Kern, dann Oberfläche. Keine UI-Arbeit, solange das Komponentenmodell nicht steht.
- KI immer mitdenken: Später bekommt eine KI-Anbindung Direktzugriff auf das Tool. Jede Funktion muss deshalb als Bibliotheks-API ohne Oberfläche nutzbar sein, Ergebnisse und Diagnosen maschinenlesbar (serialisierbar, stabile Codes, genaue Fundorte), Schreibvorgänge vorher als Vorschau abrufbar, Ausgaben deterministisch, Formate als Schema dokumentiert und generierter Code sauber von Nutzercode getrennt.
- Architektur, Entscheidungen und offene Punkte stehen in `CLAUDE.local.md` (nur lokal). Neue Entscheidungen und erledigte Punkte dort eintragen, nicht in `CLAUDE.md`.
- Entscheidungen aus `CLAUDE.local.md` nicht stillschweigend ändern. Bei Konflikten nachfragen.
- Keine Abhängigkeiten mit kostenpflichtiger oder unklarer Lizenz einführen.
- Neue Crates nur in aktuellen, stabilen Versionen. Versionen und Lizenzen vor Aufnahme prüfen.
- Änderungsprotokoll (07.12.2026, Wunsch des Nutzers): `CHANGELOG.md` im Format Keep a Changelog, Einträge
  englisch. Jede für Nutzer sichtbare Änderung kommt unter `[Unreleased]`; beim Setzen einer neuen Version wird
  daraus `[<Version>] – <Datum>` mit Vergleichslink. RUF und CT-E führen je eine eigene `CHANGELOG.md`.

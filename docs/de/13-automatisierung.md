# 13 Automatisierung und KI

[Inhalt](README.md) · zurück: [12 Einstellungen](12-einstellungen.md) · weiter: [14 RUF und RNCL](14-ruf.md)

Freya TDE ist von Anfang an so gebaut, dass eine KI (oder ein Skript) es ohne Oberfläche bedienen kann. Jede
Funktion gibt es als Bibliotheks-API; Ergebnisse und Meldungen sind maschinenlesbar.

## Grundsätze

- **Bibliothek zuerst:** die Logik liegt in Modulen ohne Oberfläche (`tdr_core`, `tdr_designer`,
  `freya_tde::wizard`, `git`, `debug`, `files`, `settings`, `codetools`, `tools`, `snippets` …); die Fenster
  leiten nur weiter.
- **Stabile Codes:** Meldungen haben einen festen `code` in snake_case und ein `detail`, sind per serde
  serialisierbar (`Issue`, `CodegenIssue`, `WizardIssue`, `GitError` …).
- **Vorschau vor dem Schreiben:** Codeerzeugung, Dateioperationen, Git-Befehle, der Neu-Assistent und
  `cargo update` zeigen erst, was passieren würde.
- **Deterministisch:** gleiche Eingabe, gleiche Ausgabe; Formate sind als Schema dokumentiert.

## Kommandozeile

```bash
freya-tde pfad/app.ptdr                 # Projekt öffnen
freya-tde --commands cmds.json          # Designer-Befehle (JSON) anwenden
freya-tde --generate --show-code        # Code erzeugen und im Editor öffnen
freya-tde --screenshots shots           # alle Fenster als PNG, dann beenden
freya-tde --no-splash                   # ohne Startbildschirm
freya-tde --mcp [--project ordner]      # MCP-Server für KI-Kommandozeilen (stdio)
```

Designer-Befehle sind JSON, z. B.:

```json
[{"command": "add_widget", "form": "main_form", "parent": "window", "type": "core/Button", "name": "ok"},
 {"command": "set_property", "form": "main_form", "element": "ok", "property": "caption", "value": {"Text": "OK"}}]
```

## Aus Rust heraus

Die IDE selbst (`freya_tde::Ide`) bietet Automatisierung für Tests und eine spätere KI-Anbindung:
`run_commands`, `design_surface` (Maus und Tastatur simulieren), `screenshots`, `code_text`/`set_code_text`,
`create_project`, `update_settings`, `run_tool`, `insert_snippet`, `dock_view`, `git_run`, `debug_command` und
viele mehr – eine Übersicht steht in [`ide/README.md`](../../ide/README.md).

## Die KI-Anbindung

![Fenster „KI“](../images/ai-de.png)

Der Kern ist eine Bibliothek ohne Oberfläche (`freya_tde::ai`); das Fenster **KI** (Fenster → KI,
Strg+Umschalt+K) baut darauf auf. Oben wählt man die KI aus allen Profilen (Drop-down); jede KI hat je
Projekt ihr eigenes Gespräch, der Wechsel zeigt das Gespräch der gewählten KI, und die Wahl wird für das
Projekt gemerkt (wie „Für dieses Projekt“ in den Einstellungen). Die anderen KIs arbeiten im Hintergrund
weiter; die Drop-down zeigt „arbeitet …“ oder „wartet auf Freigabe“. Daneben steht, was die KI darf. Anfragen
laufen im Hintergrund, `cargo` ebenso; Änderungen der KI gehen über dieselben Befehle wie der Designer
(rückgängig machbar) und erscheinen sofort in offenen Code-Reitern.

- **Anbieter:** drei Protokolle decken die üblichen Cloud-Dienste und lokale Modelle ab, auch im lokalen
  Netzwerk – Anthropic Messages (Claude), OpenAI-kompatibel (OpenAI, xAI/Grok, Mistral, DeepSeek, Groq,
  OpenRouter, Ollama, LM Studio, llama.cpp, vLLM …) und Google Gemini. `Client::models` ruft die Modelle ab,
  `Client::chat` schickt eine Anfrage (synchron, für Hintergrund-Threads), `Client::chat_stream` ebenso, liefert
  den Text aber Stück für Stück, während er entsteht (Server-Sent Events; ein Server ohne Streaming wird normal
  gelesen). Das KI-Fenster zeigt Antworten so schon beim Schreiben. Fehler haben stabile Codes
  (`auth_failed`, `rate_limited`, `unreachable`, `timeout` …). Geht ein API-Key über `http://` an einen
  anderen Rechner, warnt Freya TDE (`insecure_key_transport`).
- **Werkzeuge** sind die Bibliotheks-API: lesen (`project_info`, `list_files`, `read_file`, `search_files`,
  `read_form`, `component_types`, `problems`, `generated_code`) ist immer erlaubt; ändern (`write_file`,
  `edit_file`, `designer`, `generate_code`) und ausführen (`cargo` check/clippy/test) richten sich nach den
  Rechten des Projekts. Formulare ändert die KI nur über Designer-Befehle, generierte Dateien nie.
- **Rechte je Projekt:** „nur lesen“, „mit Vorschau“ (Vorgabe: jede Änderung erst als Vorschlag mit Diff, erst
  „Übernehmen“ führt sie aus) und „selbstständig“. Sie liegen in den persönlichen Einstellungen, nicht in der
  `.ptdr` – ein geklontes Repository kann der KI keine Rechte geben.
- **Gespräch:** `Conversation` ist ein Zustandsautomat ohne Netz und Oberfläche (`say`, `request`, `receive`,
  `decide`); `ai::run` erledigt eine Nachricht in einer Schleife (Tests, Skripte).
- **Skills** im offenen Format Agent Skills: eingebaut sind die Skills von Freya TDE (`ide/skills`), RUF und
  CT-Editor. Eigene Skills eines Projekts (`.agents/skills/`) gelten erst nach Freigabe; die Freigabe merkt
  sich die SHA-256 des Inhalts, ein geänderter Skill braucht eine neue. Die KI sieht zuerst nur Namen und
  Beschreibungen und lädt den Text bei Bedarf (`load_skill`).
- **Skill-Pakete** bringen neue Skills zwischen zwei Releases. Der Launcher legt sie im schreibgeschützten
  Installationsordner ab: `<Programm>/../share/freya-tde/skills` (Linux, Homebrew) bzw. `<Programmordner>/skills`
  (Windows); `FREYA_TDE_SKILL_PACK` geht vor (Tests). Ein Paket besteht aus `pack.json` (`format`, `version`,
  `min_freya`, je Datei `<name>/SKILL.md` die SHA-256), `pack.json.sig` (Ed25519-Signatur über `pack.json`, hex)
  und den Skill-Ordnern. Freya TDE prüft die Signatur gegen den eingebauten Schlüssel, die Mindestversion und
  jede Datei; nicht gelistete Dateien sind verboten. Ein Fehler verwirft das ganze Paket, die Meldung steht
  unter „Probleme“ (Quelle KI, Codes `skill_pack_no_key`, `skill_pack_signature`, `skill_pack_hash`,
  `skill_pack_version`, `skill_pack_invalid`). Ein Paket-Skill ersetzt den eingebauten gleichen Namens und gilt
  wie dieser als geprüft.

### Gespräche bleiben erhalten

Jedes Gespräch wird nach jeder Runde im Projekt gespeichert und beim nächsten Öffnen fortgesetzt – die KI
macht mit ihrem Kontext weiter (wie `claude --resume`). Die Dateien liegen nur lokal in `.freya-tde/ai/`;
der Ordner `.freya-tde/` bringt eine eigene `.gitignore` mit `*` mit und wird nie committet, auch ohne
Eintrag in der `.gitignore` des Projekts (Dateien nur für den Besitzer lesbar). Ein ungespeichertes Projekt
hat noch keinen Ordner, sein Gespräch bleibt im Speicher. **Gespräch ▾** bietet:

- **Neues Gespräch:** das bisherige kommt ins Archiv des Projekts.
- **Übergeben an …:** eine andere KI macht mit diesem Gespräch weiter (ihr eigenes kommt ins Archiv). Zwischen
  einer Kommandozeile und einer API-KI wird der Gesprächstext als Kontext übergeben.
- **Frühere Gespräche:** ein archiviertes Gespräch zurückholen.
- **Jetzt zusammenfassen** (siehe unten), bei einer Kommandozeile **Anmelden**.

Eine kaputte oder neuere Verlaufsdatei wird nie überschrieben (`history_unreadable`).

### Lange Gespräche zusammenfassen

Bevor eine Nachricht rausgeht, schätzt Freya TDE den Kontext (etwa vier Zeichen je Token). Überschreitet er
drei Viertel der Kontextgröße des Profils, fasst dieselbe KI die älteren Runden zusammen; die letzten Runden
bleiben wörtlich, eine Werkzeugrunde wird nie zerschnitten, und das Fenster behält den vollständigen Text.
Von Hand: **Gespräch ▾ → Jetzt zusammenfassen**. Die Kontextgröße steht im Profil (leer = übliche Größe des
Anbieters, vorsichtig gewählt – bei lokalen Modellen mit größerem Kontext die eigene Zahl eintragen).

### Freya TDE als MCP-Server

KI-Kommandozeilen wie Claude Code nutzen dieselben Werkzeuge wie das KI-Fenster – mit denselben Rechten,
Vorschauen und Rückgängig – über das Model Context Protocol:

```bash
claude mcp add freya -- freya-tde --mcp
```

`freya-tde --mcp [--project ordner]` ist ein Helfer, den die Kommandozeile startet: Er findet das laufende
Freya TDE des Projekts über `.freya-tde/mcp.json` (127.0.0.1 mit zufälligem Token, nur für den Besitzer
lesbar; auch aus Unterordnern) oder `FREYA_TDE_MCP` und reicht die Nachrichten nur weiter. Lesen läuft
sofort; Änderungen erscheinen „mit Vorschau“ im KI-Fenster als Vorschlag mit dem Namen des Programms
(`[claude-code] …`) und warten auf **Übernehmen** – abgelehnt bekommt die Kommandozeile einen Fehler mit Grund.
Läuft Freya TDE für den Ordner nicht, meldet der Helfer das klar.

### KI-Kommandozeilen im KI-Fenster

- **Claude Code** (Anbieter „Claude Code (Kommandozeile)“): Freya TDE startet je Nachricht `claude -p` im
  Projektordner mit Freyas MCP-Server und zeigt die Antworten; die Sitzung wird im Projekt gespeichert und mit
  `--resume` fortgesetzt. Die eigenen Schreib- und Shell-Werkzeuge von Claude Code sind abgeschaltet – jede
  Änderung geht über Freyas Werkzeuge. Programm aus dem Profil, `FREYA_TDE_CLAUDE` oder dem `PATH` (Windows:
  `claude.exe` oder `claude.cmd` von npm). Freya TDE speichert keine Zugangsdaten und fragt nur
  `claude auth status` ab. Ist Claude Code nicht angemeldet, startet Freya TDE gleich `claude auth login` in einem
  Terminal (auch über **Gespräch ▾ → Anmelden**), die Anmeldung läuft im Browser beim Anbieter; die Nachricht
  steht wieder in der Eingabe. Für die Nutzung gelten die Bedingungen des Anbieters.
- **Agenten über ACP** (Anbieter „Agent (ACP)“, Agent Client Protocol): im Profil steht die Befehlszeile, z. B.
  `gemini --acp`, `agy acp` (Antigravity), `claude-agent-acp` oder `codex-acp`. Freya TDE startet den Agenten einmal je Gespräch, öffnet
  seine Sitzung im Projektordner mit Freyas MCP-Server und lädt sie nach einem Neustart wieder. Freya TDE bietet
  kein eigenes Dateisystem und Terminal an, schaltet die Sitzung in den Modus „erst fragen“ des Agenten und
  beantwortet Freigaben selbst: Lesen, Suchen und Freyas Werkzeuge sind erlaubt, eigenes Bearbeiten, Löschen,
  Verschieben und Shell lehnt es ab. Ist der Agent nicht angemeldet, startet Freya TDE seine Anmeldung gleich
  selbst – im Terminal, wenn der Agent dafür einen Befehl nennt (`agy acp --login`, beim Claude-Adapter das Abo),
  sonst bittet es den Agenten, sich selbst anzumelden. Wege mit Abrechnung (API-Key, Console, Cloud, Gateway)
  wählt Freya TDE nie von sich aus. Gemini CLI verbindet MCP-Server nur in Ordnern, denen es vertraut – den
  Projektordner vorher in Gemini freigeben. `FREYA_TDE_DEBUG_ACP=1` schreibt alle Nachrichten des Agenten auf
  stderr (Diagnose).

Ein Test gegen einen echten Anbieter läuft mit
`FREYA_TDE_TEST_AI="ollama|http://localhost:11434|qwen3:8b" cargo test -p freya-tde --test ai_live`
(Key aus `FREYA_TDE_AI_KEY`).

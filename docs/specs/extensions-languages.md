# Spec: Sprachen, Grammatiken und Language Server als Extensions (LSP-Überarbeitung)

Teil 3 von 4. Setzt [extensions-platform.md](extensions-platform.md) bis einschließlich EXT-3 voraus (Paketformat, Host, Konsumenten-Verteilung; Built-in-Pakete); LNG-8 braucht zusätzlich EXT-4 (Zustimmungsdialog). Gesamtreihenfolge siehe README (LNG-0 bis LNG-8 vor EXC-4). Teil 4 ([extensions-registry.md](extensions-registry.md)) verteilt Sprach- und Server-Pakete über das Netz. Entscheidungen, Invarianten I1 bis I6 und "Regeln für den ausführenden Agent" aus Teil 1 gelten unverändert.

## Steckbrief

| | |
|---|---|
| Status | Entwurf |
| Herkunft | Gespräche vom 2026-12-22 bis 2026-12-30; Nutzerauftrag "LSP deutlich besser, Editor-fähiger, Dropdown für Language Server, Zed-Recherche"; ADR 0015; Zed-Dokumentation (zed.dev/docs/extensions/languages, /configuring-languages, /extensions/capabilities) |
| Abhängigkeiten | Teil 1: EXT-0 bis EXT-3 (LNG-8: EXT-4) |
| Berechtigungen | Neue Crate `labonair-language-core`; ändert ADR 0015 (Sicherheitsgrenze: wer einen Server-Befehl benennt, und Download); neue Settings-Schlüssel; neue Abhängigkeit `wasmtime` nur nach LNG-0 "GO"; Binär-Download nur beim Zustimmen (LNG-8) |
| Standardzustand | Ohne installierte Extensions verhält sich der Editor **exakt wie heute**: dieselben 22 Sprachen mit denselben Ids, dieselben 14 Grammatiken (plus Markdown als Sonderfall ohne tree-sitter-Parser), dieselben 5 Server mit denselben Startbedingungen |

## Entscheidungen des Nutzers (verbindlich)

1. Sprachen, Syntax-Erkennung, Language Server, Themes und Icon-Themes sind **nicht mehr hartcodiert**, sondern Extensions (eingebaute im selben Format; weitere nachladbar), wie bei Zed.
2. Das LSP-System wird so überarbeitet, dass es **in Projekten und überall, wo ein Projekt ist**, wie in einem richtigen Editor funktioniert. Labonair wird mehr Editor.
3. Es gibt ein **Dropdown**, in dem man die verfügbaren Language Server einer Sprache sieht und wählt; sie müssen funktionsfähig sein.
4. Eine Extension-Art je Zweck: `language` (Sprache samt Grammatik und Queries) und `language-server` (Server-Descriptor); das Manifest bestimmt die Art (Teil 1).
5. Beim Installieren eines Server-Pakets sieht der Nutzer, **welches Programm** es startet und **was** es herunterlädt (Permission-Layer, Teil 1 `Consent`).

Annahmen (im Protokoll bestätigen oder ändern): je Sprache läuft **ein** aktiver Server (nicht mehrere gleichzeitig; Zed erlaubt mehrere, das ist ein Folge-Spec, siehe "Neue Ideen"); Server auf Remote-(SSH-)Dateien bleiben aus (Nicht-Ziel); Extension-Server werden nie automatisch Standard, wenn ein Built-in-Server für die Sprache existiert; WASM-Grammatiken hängen am Ergebnis von LNG-0.

## Regeln für den ausführenden Agent

Alle aus Teil 1, zusätzlich:
- **Verhaltensgleichheit vor Umbau.** Vor LNG-1 entsteht ein Charakterisierungstest, der das heutige Verhalten festhält (Erkennung aller Dateiendungen und Dateinamen aus `Language::from_path` in `crates/editor/src/language.rs`, die 5 Server-Specs aus `ServerSpec::builtin` in `crates/editor/src/servers.rs:46`, die Highlight-Spans von je einer Beispieldatei pro Grammatik). Dieser Test bleibt bis zum Ende grün; er wird nicht abgeschwächt, nur auf die neuen Typen portiert.
- **ADR 0015 wird in LNG-4 geändert**, bevor der Code der Server-Auswahl entsteht (Punkte 2, 3 und "Nothing is downloaded"). Nichts am Vertrauensmodell für Projektordner (Punkte 7 bis 9) wird gelockert.
- **Kein Server startet wegen einer Datei im Projekt** außer unter den Vertrauensregeln von ADR 0015. Ein Projekt kann weder Befehle noch Pfade noch Argumente benennen: Settings-Schlüssel dafür sind nur im Nutzer-Scope gültig (Test).
- Alte Wege löschen: Das `Language`-Enum, `ServerSpec::builtin`, die `match`-Blöcke in `syntax.rs::build_config` (Zuordnung Sprache -> Grammatik) werden ersetzt, nicht daneben behalten.
- `LanguageId` ersetzt `Language` überall (`grep -rln "Language::" crates` listet die Stellen vollständig und ist maßgeblich (unter anderem `editor/src/{language,symbols,syntax,emmet,servers,command_provider,runtime,breadcrumbs,diff_document,display,document,editing,vim,language_service_view}.rs`, `editor/src/language_services/*`, `editor-ui/src/{preview,editor/prompts,editor/navigation,editor/construct,editor/input,editor/tests}`, `workspace/src/editor_commands.rs`, `workspace/src/workspace_tests/language_servers.rs`, `shell/tests/common/palette_fixture.rs`, `editor/tests/*`); der Agent migriert jeden Treffer).
- **Pakete teilen:** erkennbar zu große Pakete teilt der Agent in a/b/c (Protokoll). Vorschläge: LNG-2 in `syntax.rs`/`language_services`, `toggle_comment`, übrige Fundstellen (jeweils grün, **ohne** Brücke zwischen altem und neuem Typ: das Enum bleibt bis zum letzten Teilstück bestehen, neue Pfade entstehen in `language-core`, jedes Teilstück migriert Aufrufer und löscht deren alten Aufruf); LNG-4 in Descriptor und Built-in-Paket / registry-getriebenes `LanguageServers`; LNG-7 nach Fähigkeitsgruppen (configuration und registerCapability / progress, logMessage, showMessage / applyEdit, didSave, didChangeConfiguration); LNG-8 in Download und Entpacken / Dialog-Anbindung.
- **https-Pflicht und Tests:** Der Download-Client erhält `allow_insecure_loopback: bool`, nur unter `cfg(test)` setzbar; ein Test belegt, dass der normale Pfad `http://` und `http://127.0.0.1` ablehnt. Dasselbe gilt für den Registry-Client (Teil 4); der lokale Test-HTTP-Server (`tokio::net::TcpListener` auf `127.0.0.1:0`) wird **einmal** gebaut, in `labonair-extensions` (Modul `test_support`, `cfg(test)`-Feature) und von beiden Teilen genutzt.
- LSP-Prozess- und Protokollcode (`crates/editor/src/lsp_process.rs`, `lsp_process/convert.rs`, `lsp_frame.rs`) wird nur in LNG-6 und LNG-7 angefasst.

## Ziel

Der Editor kennt Sprachen und Server nur noch über eine **Registry**, die aus Paketen gespeist wird. Es gibt Paketarten `language` und `language-server`. Die heutigen Sprachen und Server sind Built-in-Pakete. Nutzer wählen je Sprache den Server in einem Dropdown der Editor-Statusleiste, sehen dessen Zustand, starten ihn neu, lesen sein Log, und der Editor spricht genug LSP, damit gängige Server (rust-analyzer, gopls, pyright, typescript-language-server, clangd und neue) vollständig arbeiten.

**Grundsätze.**
- Die **Sprach-Id** ist ein stabiler String; die 22 heutigen Ids bleiben unverändert (sie stehen in Session-Wiederherstellungen und Nutzer-Settings).
- Erkennung, Kommentarzeichen, LSP-`languageId` und Grammatik sind **Daten einer Sprache**, nicht Code.
- Der Server-Befehl kommt aus einem vom Nutzer zugestimmten Paket oder einer Nutzer-Einstellung, nie aus dem Projekt.
- "Kein Server verfügbar" ist ein sichtbarer Zustand ("not found"), kein stilles Nichts, aber ohne Banner für gewöhnliche Dateien (Syntax-Fallback bleibt leise, wie `language_views.rs` es heute festlegt).

**Nicht-Ziele.** Server auf Remote-Dateien (SSH; braucht Ausführung auf dem Remote-Host), mehrere gleichzeitige Server je Sprache, DAP/Debugger, Formatter-Extensions, Tests/Runnables, Outline/Indent/Klammer-Queries (`outline.scm`, `indents.scm`, `brackets.scm`, `textobjects.scm`: der Editor nutzt sie nicht; keine Felder ohne Verbraucher), Extension-eigener Rust-/Lua-Code zum Auflösen von Server-Binaries ("latest release"; Versionen und Hashes sind im Manifest festgeschrieben), ZIP-Archive (nur `gz`, `tar.gz`, `none`; ZIP ist Folgearbeit).

## Ist-Stand (nichts doppelt bauen)

Gemessen oder gelesen am 2026-12-30:

| Pfad | Fakt | Schicksal |
|---|---|---|
| `crates/editor/src/language.rs` | `enum Language` mit 22 Varianten, `ALL`, `id()`, `label()`, `from_id`, `from_label`, `from_path` (Endungen und Namen fest einkodiert, z. B. `Dockerfile`/`Makefile` -> Shell, `.jsonc` -> Json), `lsp_id(uri)` (`.tsx` -> `typescriptreact`, `.jsx` -> `javascriptreact`), `has_grammar()` | wird ersetzt durch `LanguageId` + Registry (LNG-1) |
| `crates/editor/src/syntax.rs` | `build_config(language)` (`:655`): `match` über 14 Sprachen mit `tree_sitter_*::LANGUAGE` und `*_QUERY`-Konstanten; `HighlightConfiguration::new(lang, name, highlights, injections, locals)`; `HIGHLIGHT_NAMES`; `config()` mit Cache (`:644`); Markdown ist Sonderfall (`has_grammar` = Markdown oder Config) | Grammatik-Tabelle bleibt im Editor (kompilierte Parser), Zuordnung Sprache -> Grammatik wird Datum (LNG-2) |
| `crates/editor/Cargo.toml:35-48` | 14 Grammatik-Crates (rust, json, python, javascript, typescript, go, c, css, bash, toml-ng, cpp, java, yaml, html; `Cargo.toml:35-48`) | bleiben |
| `crates/editor/src/editing.rs:1195` `toggle_comment` | **Kommentarzeichen ist für jede Sprache fest `//`** (Befund; falsch für Python, Shell, YAML, TOML, SQL, HTML, CSS, Ruby, PHP u. a.) | wird aus Sprachdaten gespeist (LNG-2) |
| `crates/editor/src/emmet.rs`, `symbols.rs`, `editor-ui/src/preview/links.rs` | sprachabhängiges Verhalten über `Language::Css/Html/Xml/Markdown ...` | bleibt als Vergleich mit `LanguageId`-Konstanten |
| `crates/editor/src/servers.rs` | `ServerSpec` (`program`, `args`, `env`, `languages`, `root_markers`, `initialization_options`, `requires_trust`), `ServerSpec::builtin` (5 Server), `LanguageServers` (`acquire(path, language) -> JoinHandle<Result<Option<ServerLease>, ServerStartError>>` `:320`), `ServerLease`, `Slot::{Idle, Running, Failed}`, `SearchPath` (Login-Shell-`PATH`), `permits`, `project_root(path, markers)` (`:444`), `shutdown_all`, `set_open_projects`, `decide_project` | wird registry-getrieben (LNG-4), Auswahl und Status (LNG-5, LNG-6) |
| `crates/editor/src/trust.rs`, `login_path.rs` | Vertrauensspeicher `trusted_projects.json`, Login-Shell-PATH | bleibt unverändert |
| `crates/editor/src/lsp_process.rs` (1450 Zeilen), `lsp_process/convert.rs` (984), `lsp_frame.rs` | Prozess und Konvertierung. Unterstützte Anfragen: `completion`, `hover`, `definition`, `declaration`, `typeDefinition`, `implementation`, `references`, `rename`, `documentSymbol`, `foldingRange`, `formatting`, `rangeFormatting`, `inlayHint`, `semanticTokens/full`, `signatureHelp`, `codeAction`, `codeLens`, `documentColor`, `documentLink`, `prepareCallHierarchy`, `workspace/symbol`, `workspace/executeCommand`, `textDocument/diagnostic` (Pull) und `publishDiagnostics`. **Nicht vorhanden (per Suche gemessen):** `workspace/configuration`, `client/registerCapability`, `window/logMessage`, `window/showMessage`, `$/progress`, `workspace/didChangeConfiguration`, `textDocument/didSave`, `workspace/didChangeWatchedFiles`. `workspaceFolders` wird gesendet mit `name` = Sprachbezeichnung statt Ordnername (`lsp_process.rs:758`, Befund) | LNG-6/LNG-7 |
| `crates/editor/src/runtime.rs` | `LanguageServiceRuntime`, `LanguageServiceRuntimeStatus::{Disabled, Starting, Running, Crashed, Fallback, Unsupported}`, `LanguageServiceRuntimeSource::{LocalProcess, SyntaxFallback}`, `LanguageServiceRuntimeSnapshot` | Quelle für den Dropdown-Status |
| `crates/editor/src/language_services.rs` + `language_services/syntax_service.rs` | `LanguageId(Language)`, `LanguageServerId(String)`, `LocalLanguageService`-Trait; syntaxbasierte Dienste als Fallback (`default_registry()`) | `LanguageId` wird zum neuen offenen Typ aus `language-core` |
| `crates/editor-ui/src/editor/chrome.rs:876` `render_statusbar`, `render_editor_status`, `render_line_ending_menu`, `render_encoding_menu`, `render_diagnostics_menu` | Statusleisten-Controls des Editors (Sprachbutton, Menüs); `editor-ui/src/status_item.rs`: Statusitem `editor-status`, rechts, Reihenfolge 11 | Server-Dropdown kommt hier hinein (LNG-5), kein neues permanentes Chrome |
| `crates/editor-ui/src/editor/language_views.rs` | Banner nur bei `LocalProcess` Starting/Running/Crashed | bleibt, ergänzt um Verfügbarkeits-Text nur im Dropdown |
| `crates/editor/src/command_ids.rs:68`, `command_provider.rs:332,532,638` | `editor::RestartLanguageServer`, `editor::SetLanguage` (`:78`) | erweitert (LNG-5) |
| `crates/ui-kit/src/ui_kit.rs:146` | `select_popover`, `select_trigger`, `SelectOption`, `SelectPopoverAnchor`, `SELECT_SEARCH_THRESHOLD`; `popover`, `ListItem`, `badge`, `state_notice`/`log_excerpt` | Bausteine für das Dropdown |
| `crates/activity` (`ActivityCenter::begin/finish`, `docs/registries.md` "Activity registry") | Statusbar-Aktivität mit `key`, `show_after`, Fortschritt | Ziel für `$/progress` (LNG-7) |
| `crates/filesystem/src/paths.rs` | `config_dir()`, `data_dir()` | Pfade für Server-Binaries und Logs |
| `crates/updater/Cargo.toml:12-16` | Abhängigkeiten `reqwest` (rustls), `minisign-verify`, `tar`, `flate2` stehen **nur dort** (keine Workspace-Dependencies; beim ersten Verbrauch in einer weiteren Crate in `[workspace.dependencies]` heben und den Updater darauf umstellen) | Download und Entpacken wiederverwenden (LNG-8), kein neues Archiv-Crate |
| `docs/adr/0015-local-language-servers.md` | Punkte 1 bis 10 | LNG-4 ändert 2, 3 |
| `docs/settings.md` Seite "Languages & Tools" | vorhandene Seite für Sprach-Werkzeuge | Ort der Auswahlzeilen (LNG-5) |

**Referenz Zed** (Dokumentationsstand 2026-12-30; Details nicht aus dem Zed-Code geprüft). Übernommen: Sprachverzeichnis mit `config`-Datei und `.scm`-Queries (`highlights.scm`, `injections.scm`), Grammatik als eigener Eintrag mit Repository und Revision (bei uns über die Registry-CI, Teil 4), Server als Descriptor mit Sprachenliste, Nutzer-Override von Binärpfad und Argumenten im Nutzer-Settings, `initialization_options` und `settings`, Auswahl je Sprache. **Nicht** übernommen: Rust-WASM-Extension-Code für `language_server_command`, `npm install` als Beschaffung, mehrere Server je Sprache mit `!name` und `...`, Capability-Konfiguration durch den Nutzer (bei uns: Zustimmung im Dialog).

## Architektur

- **`labonair-language-core`** (neu, GPUI-frei, ohne tree-sitter): `LanguageId`, `LanguageConfig`, `LanguageRegistry` (unveränderlicher Snapshot), Erkennung, `ServerDescriptor`, `ServerCandidate`, Auswahlregel. Verbraucher: `labonair-editor`, `labonair-extensions-core` (Manifestprüfung), `labonair-extensions`.
- **`labonair-editor`** bleibt Besitzer von Grammatik-Laden, Syntax, Servern und LSP (`docs/modules.md` Zeile Editor). Es hält das Global `Languages` (Arc auf den aktuellen Registry-Snapshot, Revisionszähler) und registriert zwei Konsumenten im Extensions-Host: `LanguageConsumer`, `ServerConsumer`.
- Datenfluss: `Paket -> Host-Snapshot -> LanguageConsumer/ServerConsumer -> neuer Registry-Snapshot (Built-ins + aktive Extensions) -> Editor-Views beobachten die Revision -> erkennen offene, nicht manuell gesetzte Dokumente neu, tauschen Server nach Auswahlregel`.
- **Grammatik-Tabelle** `builtin_grammars()` in `syntax.rs`: Name (z. B. `rust`) -> `(tree_sitter::Language, standard-highlights, standard-injections, standard-locals)`. Eine Sprache verweist über `grammar` darauf. Bei LNG-9 (WASM) kommt `GrammarSource::Wasm` hinzu.
- **Server-Lebenszyklus** bleibt: ein Prozess je (Projektwurzel, Server-Id), Lease, `Slot::{Idle, Running, Failed}`; neu: Schlüssel enthält die Server-Id aus dem Descriptor (heute der Programmname); die Auswahl je Sprache entscheidet, welcher Server geleast wird.
- Invarianten: **L1** Genau ein aktiver Server je (Projektwurzel, Sprache). **L2** Ein Auswahlwechsel gibt den alten Lease frei, bevor der neue startet; offene Dokumente werden mit `didClose`/`didOpen` ummeldet. **L3** Die Registry ist ein Snapshot; Leser halten `Arc`, Schreiber ersetzen atomar (Muster `replace_runtime`). **L4** Ein Server-Descriptor ohne installierte Sprache ist `inactive` (sichtbar im Tab), nie ein Fehler.
- Verworfene Varianten: Server-Beschaffung durch Extension-Lua (Teil 2) — würde `exec` und Download-Rechte in jede Sprachextension tragen; Descriptor in der Sprachen-Art mitliefern — verhindert, dass ein Server-Paket eine eingebaute Sprache bedient (z. B. Tailwind für CSS); mehrere Server gleichzeitig — braucht Multiplexing in `LanguageServiceRuntime` (eigener Spec).

## Sicherheitsregeln

1. Der Befehl eines Servers stammt aus einem **Descriptor eines aktivierten, zugestimmten Pakets** oder einem **Nutzer-Override** (`editor.languageServerBinaries`, Nutzer-Scope). Ein Projekt-Setting, eine Projektdatei oder ein Dateiinhalt nennt nie Befehl, Argument, Umgebung oder Pfad (Test: Projekt-Scope-Wert wird verworfen).
2. Beschaffung in dieser Reihenfolge: Nutzer-Override (`path`) > verwaltetes Binary (`<data_dir>/extensions/servers/<ext-id>/<version>/…`, nur aus LNG-8) > `PATH` wie ADR 0015 Punkt 3 (absolute Einträge **außerhalb** der Projektwurzel; Login-Shell-`PATH` einmal aufgelöst).
3. **Downloads** geschehen ausschließlich im Zustimmungsschritt (LNG-8), nie beim Öffnen einer Datei, über **https** (jeder Redirect-Schritt muss https sein), mit **sha256 aus dem Manifest** geprüft vor dem Entpacken; Archive werden ohne Pfad-Ausbruch (`..`, absolute Pfade, Symlinks, Hardlinks) entpackt, Obergrenzen: Download 300 MiB, entpackt 1 GiB, 20 000 Dateien. Nach dem Entpacken wird das Binary mit Modus `0755` markiert, alle anderen Dateien ohne Ausführungsbit.
4. **Vertrauen für Projektcode:** `requires_trust` aus dem Descriptor bleibt wirksam (ADR 0015 Punkte 7 bis 9 unverändert). Für ein Paket ohne die Angabe gilt `requires_trust = true` (Standard sicher; Built-ins behalten ihre heutigen Werte).
5. Server-Umgebung: Der Prozess erbt nicht die Variablen `LABONAIR_*` und `OSC7577_TOKEN`; `env` aus dem Descriptor wird darüber gesetzt (wie heute RUSTC/GOTOOLCHAIN).
6. Server-Logs enthalten keine Dokumentinhalte: nur stderr des Servers und `window/logMessage`; Dateimodus `0600`, Verzeichnis `0700`.
7. `workspace/applyEdit` und `workspace/executeCommand` vom Server werden nur für Dokumente innerhalb der Projektwurzel angewendet; Edits außerhalb werden abgelehnt (`applied: false`).
8. Ein Server, der abstürzt, startet **nicht** automatisch neu (bestehende Regel, ADR 0015 Punkt 5); `Restart` ist die einzige Wiederbelebung.

## Datenmodell

```rust
// labonair-language-core
pub struct LanguageId(&'static str);   // ^[a-z][a-z0-9-]{0,31}$ ; Gleichheit per Zeichenkette; Laufzeit-Ids werden begrenzt interniert (max 512, Muster CommandId::intern)
impl LanguageId { pub const RUST: Self = Self("rust"); /* ... eine Konstante je heutiger Sprache, nur wo Code sie vergleicht */ }

pub struct LanguageConfig {
    pub id: LanguageId,
    pub name: String,                         // Anzeige ("Rust"), 1..=48
    pub grammar: Option<GrammarRef>,          // None = keine Syntaxfärbung
    pub path_suffixes: Vec<String>,           // ohne Punkt, case-insensitive, mehrteilig erlaubt ("d.ts")
    pub file_names: Vec<String>,              // exakte Namen, case-insensitive ("Dockerfile")
    pub first_line_pattern: Option<String>,   // regex, nur wenn Pfad nichts erkennt
    pub line_comment: Option<String>,         // "//" , "#" , "--"
    pub lsp_language_id: Option<String>,      // Standard = id
    pub lsp_language_ids_by_suffix: BTreeMap<String, String>, // "tsx" -> "typescriptreact"
}
pub enum GrammarRef { Builtin { name: String }, Wasm { file: RelPath, symbol: String } /* nur nach LNG-0 GO */ }

pub struct ServerDescriptor {
    pub id: ServerId,                         // ^[a-z][a-z0-9-]{1,47}$ , global eindeutig; Built-ins behalten Programmnamen als Id
    pub name: String,
    pub languages: Vec<LanguageId>,
    pub root_markers: Vec<String>,
    pub command: ServerCommand,               // { program, args, env }
    pub download: BTreeMap<PlatformKey, ServerDownload>,   // optional; PlatformKey = macos-aarch64 | macos-x86_64 | linux-x86_64 | linux-aarch64
    pub initialization_options: Value,
    pub settings: Value,                      // Antwort auf workspace/configuration (LNG-7)
    pub requires_trust: bool,
    pub source: ServerSource,                 // Builtin | Extension(ExtensionId)
}
pub struct ServerDownload { pub url: Url, pub sha256: String, pub format: ArchiveFormat /* Gz | TarGz | None */, pub binary: RelPath }

pub struct LanguageRegistry { /* Sprachen nach Id, Server nach Id, Index nach Sprache */ }
impl LanguageRegistry {
    pub fn detect(&self, path: &Path, first_line: Option<&str>) -> LanguageId;   // PlainText wenn nichts passt
    pub fn config(&self, id: LanguageId) -> Option<&LanguageConfig>;
    pub fn servers_for(&self, id: LanguageId) -> &[ServerDescriptor];
    pub fn revision(&self) -> u64;
}

// Auswahl: Nutzer-Settings
// editor.languageServers: { "<languageId>": "<serverId>" | "off" }          (Nutzer-Scope, Standard {})
// editor.languageServerBinaries: { "<serverId>": { "path": "...", "args": ["..."] } }   (Nutzer-Scope, Standard {})

pub enum Availability { Ready, NotFound { program: String }, NeedsTrust, Disabled /* off */, Failed { detail: String }, Starting }
pub struct ServerCandidate { pub descriptor: ServerDescriptor, pub availability: Availability, pub selected: bool, pub is_default: bool }
```

Beispiel Sprachpaket (`extension.json` + Verzeichnis `languages/<id>/`):

```json
{ "schemaVersion": 1, "id": "kdl-language", "name": "KDL", "version": "0.1.0", "description": "KDL syntax.", "authors": ["Name"], "license": "MIT",
  "kind": "language", "languages": ["languages/kdl/language.json"] }
```
```json
// languages/kdl/language.json
{ "id": "kdl", "name": "KDL", "grammar": { "builtin": "toml" }, "pathSuffixes": ["kdl"], "lineComment": "//" }
// daneben optional: highlights.scm, injections.scm, locals.scm (Captures wie HIGHLIGHT_NAMES in syntax.rs)
```

Beispiel Server-Paket:

```json
{ "schemaVersion": 1, "id": "taplo-language-server", "name": "Taplo", "version": "0.9.3", "description": "TOML language server.", "authors": ["Name"], "license": "MIT",
  "kind": "language-server",
  "languageServers": [{
    "id": "taplo", "name": "Taplo", "languages": ["toml"], "rootMarkers": ["taplo.toml", ".taplo.toml"],
    "command": { "program": "taplo", "args": ["lsp", "stdio"], "env": {} },
    "download": { "macos-aarch64": { "url": "https://github.com/tamasfe/taplo/releases/download/0.9.3/taplo-darwin-aarch64.gz", "sha256": "<64 hex>", "format": "gz", "binary": "taplo" } },
    "initializationOptions": {}, "settings": {}, "requiresTrust": true } ] }
```

## Verhalten

**V1 Spracherkennung.** `LanguageRegistry::detect(path, first_line)`:
1. Dateiname (case-insensitive) in `fileNames` einer Sprache.
2. Sonst die **längste** passende `pathSuffixes`-Endung (`archive.tar.gz` schlägt `gz`; Vergleich am Namensende nach einem Punkt).
3. Sonst, nur wenn die Datei Inhalt hat: erste Zeile gegen `firstLinePattern` (Regex, kompiliert beim Laden, Länge max 200 Zeichen, Ausführung auf die ersten 200 Zeichen der Zeile begrenzt).
4. Sonst `plain-text`.
Konflikte (zwei Sprachen beanspruchen dieselbe Endung): Built-in gewinnt gegen Extension; unter Extensions gewinnt die lexikographisch kleinere Sprach-Id; der Verlierer erzeugt beim Laden **eine** Warnung im Tab-Detail ("suffix `x` is already used by `y`"). Eine manuelle Sprachwahl (`editor::SetLanguage`, Session) hat immer Vorrang und wird unter ihrer Id gespeichert.

**V2 Heutige Erkennung bleibt.** Das Built-in-Paket `labonair-languages` (kind `language`) enthält die 22 Sprachen mit exakt den Endungen und Namen aus `Language::from_path` (inklusive `jsonc` -> `json`, `scss`/`less` -> `css`, `svg`/`plist`/`xsl` -> `xml`, `Dockerfile`/`Containerfile`/`Makefile`/`.bashrc`/`.zshrc`/`.bash_profile`/`.profile` -> `shell`, `.mjs`/`.cjs`/`.jsx` -> `javascript`, `.pyi` -> `python`, `.h` -> `c`, `.hpp`/`.cc`/`.cxx` -> `cpp`, `.kts` -> `kotlin`, `.phtml` -> `php`, `.gemspec`/`.rake` -> `ruby`) und den Anzeigenamen aus `Language::label()` (z. B. "C++", "Plain Text"). Der Charakterisierungstest vergleicht beide Wege Datei für Datei.

**V3 Kommentar umschalten.** `editor::ToggleComment` nutzt `lineComment` der Sprache. Hat die Sprache keines (`plain-text`, `json`, `markdown`, `xml`, `html`, `css` ohne Zeilenkommentar), ist der Befehl wirkungslos und meldet in der Statuszeile "No line comment for <name>" (keine Notification). Standardwerte der Built-ins: `//` rust, javascript, typescript, go, c, cpp, java, kotlin, swift, php; `#` python, shell, yaml, toml, ruby; `--` sql; keines: plain-text, json, markdown, html, css, xml. (Kein `/* */` in v1.)

**V4 Server-Auswahl (Regel).** Für (Dokument, Sprache): Kandidaten = `servers_for(sprache)` aller aktiven Pakete. Ausgewählt wird:
1. `editor.languageServers[<sprache>] == "off"` -> kein Server.
2. Eintrag nennt eine Server-Id, die Kandidat ist -> dieser. Nennt er eine unbekannte Id -> wie nicht gesetzt (der Dropdown zeigt "Selected server `x` is not installed").
3. Sonst der **Standard**: der erste Built-in-Server der Sprache; gibt es keinen, der Kandidat mit der lexikographisch kleinsten Id.
Auswahlwechsel (Dropdown, Command, Settings-Änderung, Paket aktiviert/deaktiviert) wirkt sofort auf offene Editoren nach L2.

**V5 Dropdown (Statusleiste des Editors).** Neu im Editor-Statusitem (`editor-status`), links neben dem Sprachbutton: ein kleiner Auslöser `<server-name> <punkt>`, sichtbar **nur**, wenn die Sprache mindestens einen Kandidaten hat oder ein Server läuft. Punktfarben aus der Palette: Starting = neutral pulsierend nicht (kein Animations-Zwang), Running = Erfolgsfarbe, Failed/Crashed = Fehlerfarbe, NotFound/NeedsTrust = Warnfarbe, Off = gedämpft. Klick öffnet `select_popover`:

```
+--------------------------------------------+
| Language server for Rust                    |
| (o) rust-analyzer   Built-in · running      |
| ( ) rust-analyzer-nightly  Rust Extras · not found: install `rust-analyzer-nightly` |
| ( ) No language server                      |
|--------------------------------------------|
|  Restart              Show log              |
|  Find language servers in Marketplace…      |
+--------------------------------------------+
```

- Zeilen: Name, Quelle ("Built-in" oder Extension-Name), Zustand als zweite Zeile: `running`, `starting…`, `not found: install <program> or set a path in settings`, `needs trusted project`, `failed: <detail gekürzt auf 120 Zeichen>`, `off`.
- Auswahl einer Zeile schreibt `editor.languageServers[<sprache>]` in die Nutzer-Settings (derselbe Schreibweg wie andere Editor-Nutzerwerte; vor dem Edit mit `grep -rn "format_on_save\|formatOnSave" crates` den Schreibweg finden) und wirkt sofort.
- `Restart` (nur wenn Running oder Failed) = `editor::RestartLanguageServer`. `Show log` = `editor::ShowLanguageServerLog`. `Find language servers…` öffnet den Extensions-Tab, Marketplace-Seite, mit Filter Art `language-server` und Sprache (Teil 4; vorher zeigt der Eintrag den Hinweis "Marketplace is not available yet" und bleibt deaktiviert).
- Ohne Kandidaten und ohne laufenden Server erscheint nichts (leise, wie heute).
- Tastatur: Der Auslöser ist per Command erreichbar (`editor::SelectLanguageServer` ohne Argument öffnet das Dropdown für den aktiven Editor).

**V6 Commands (Besitzer `labonair-editor`).**

| Id | Titel | Argumente | Verhalten |
|---|---|---|---|
| `editor::SelectLanguageServer` | Editor: Select Language Server… | `server?` (Id oder `off`), `language?` | ohne Argument: Dropdown öffnen (Palette: Untermenü mit Kandidaten); mit: Auswahl setzen (Scope `Editor`, Access `Execute`) |
| `editor::RestartLanguageServer` | (besteht) | | startet auch einen `Failed`-Server neu (Slot zurücksetzen) |
| `editor::ShowLanguageServerLog` | Editor: Show Language Server Log | | öffnet die Logdatei des aktiven Servers in einem Editor-Tab (Muster: `terminal::ShowHostLog`) |
| `editor::ListLanguageServers` | Editor: List Language Servers | | JSON-Liste der Kandidaten der Sprache (`id`, `name`, `source`, `availability`, `selected`, ohne Pfade) für Automation |

**V7 Server-Zustände und Meldungen.** Verfügbarkeit wird ermittelt, ohne zu starten (Binary-Suche in `PATH`/Override/verwaltetem Pfad im Hintergrund, Ergebnis je Server gecacht bis zur Registry-Revision oder `Restart`). Absturz bleibt eine Problem-Notification **einmal** (ADR 0015 Punkt 5, Text unverändert); neu: Notification enthält die Aktion `Show log`.

**V8 Server-Log.** Datei `<data_dir>/logs/language-servers/<server-id>.log` (0600; Verzeichnis 0700). Beim Start eines Prozesses wird eine größere Datei als 2 MiB abgeschnitten (Rotation: `.log` -> `.log.1`, ein Generationsstand). Inhalt: `[stderr] <zeile>`, `[log] <window/logMessage>`, `[start] <programm> <args>`, `[exit] code`. Zeilenlänge max 4096.

**V9 Projektwurzel und Arbeitsordner (Verbesserung).**
- Wurzel = nächster Vorfahrenordner mit einem `rootMarkers`-Eintrag (wie heute). Findet sich keiner: der **Projektordner des Space**, wenn die Datei darin liegt (`set_open_projects`), sonst der Elternordner der Datei.
- `initialize.workspaceFolders[0].name` ist der **Ordnername der Wurzel** (Befund `lsp_process.rs:758`: heute die Sprachbezeichnung), `rootUri`/`rootPath` bleiben gleich.
- Mehrere Wurzeln im selben Space (Monorepo: `Cargo.toml` in Unterordnern) erzeugen je Wurzel einen Prozess (Schlüssel bleibt (Wurzel, Server-Id)).

**V10 Eingebaute Pakete.** Zwei Built-ins: `labonair-languages` (22 Sprachen, Art `language`) und `labonair-language-servers` (Art `language-server`, 5 Descriptoren: `rust-analyzer`, `clangd`, `gopls`, `pyright-langserver`, `typescript-language-server`; Id = Programmname, Programme, Argumente (`--stdio` bei pyright und typescript), `env` (rust-analyzer: `RUSTC=rustc`, `RUSTC_WRAPPER=""`, `RUSTC_WORKSPACE_WRAPPER=""`; gopls: `GOTOOLCHAIN=local`), `rootMarkers`, `initializationOptions` (rust-analyzer: `cargo.buildScripts.enable=false`, `procMacro.enable=false`, `checkOnSave=false`) und `requires_trust` (nur `typescript-language-server`: true) **identisch** zu `ServerSpec::builtin`). Beide sind deaktivierbar; deaktivierte Built-in-Sprachen fallen auf `plain-text` zurück, deaktivierte Server entfernen nur die Kandidaten.

**V11 Language-Pakete aus Ordnern.** Ein `language`-Paket listet Sprachdateien (`languages/<dir>/language.json`) und optionale Queries daneben (`highlights.scm`, `injections.scm`, `locals.scm`). `grammar` ist `{ "builtin": "<name>" }` (Name aus `builtin_grammars()`; unbekannt -> Sprache abgelehnt mit Grund) oder fehlt (keine Färbung). Eigene `highlights.scm` ersetzt die Standard-Highlights der Builtin-Grammatik für diese Sprache. Captures außerhalb `HIGHLIGHT_NAMES` werden ignoriert (dokumentiert). Fehlerhafte Query (parst nicht) lehnt **die Sprache** ab, nicht das Paket. Sprach-Ids sind global eindeutig; ein Konflikt mit einer bestehenden Id lehnt die spätere ab ("language id `x` already exists").

**V12 Live-Wirkung.** Aktiviert, deaktiviert oder installiert der Nutzer ein Sprach- oder Server-Paket, erneuert sich die Registry; offene Editoren mit automatisch erkannter Sprache erkennen neu (Wechsel der Sprache löst Syntax- und Dienstwechsel wie `set_language_mode` aus, ohne den Cursor/Undo-Verlauf zu verlieren); manuelle Sprachwahl bleibt.

**V13 Server-Binary beim Zustimmen (LNG-8).** Der Zustimmungsdialog eines `language-server`-Pakets listet je Descriptor "Runs the program `<program>`" und, wenn `download` für die aktuelle Plattform (Schlüssel aus `std::env::consts::OS`/`ARCH`, z. B. `macos-aarch64`; kein Rosetta-Mapping) existiert, "Downloads `<url>` (<Größe> unbekannt bis Antwort)". `Allow and Enable` startet den Download mit Fortschrittsbalken im Dialog, prüft sha256, entpackt nach `<data_dir>/extensions/servers/<ext-id>/<version>/`, setzt `Enabled`. Fehler (Netz, Hash, Entpacken) lassen das Paket auf `NeedsConsent` mit Fehlertext im Dialog; nichts bleibt halb entpackt (temporäres Verzeichnis + Rename). Ohne `download` für die Plattform: Hinweis "No download for this platform; `<program>` must be installed on your PATH." und Aktivierung ist trotzdem möglich. Deinstallation löscht das verwaltete Binary-Verzeichnis. Ein Update (neue Version) lädt neu, das alte Verzeichnis wird nach erfolgreichem Wechsel gelöscht.

## Einstellungen

| Ort | Schlüssel | Typ | Standard |
|---|---|---|---|
| `editor` (Nutzer-Scope, Seite Languages & Tools) | `editor.languageServers` | Objekt Sprach-Id -> Server-Id oder `"off"` | `{}` |
| `editor` (Nutzer-Scope) | `editor.languageServerBinaries` | Objekt Server-Id -> `{ path: string, args?: string[] }` | `{}` |

Beide Schlüssel sind **nur im Nutzer-Scope** wirksam (Projekt-Scope-Werte werden mit einer Diagnose verworfen). Folge `docs/settings.md` ("Every field has a typed definition, a stable key, a default, a documented scope, validation, reset behavior, and a visible description"): Typdefinition in `crates/settings-content`, UI-Metadaten in `crates/settings-ui`. Die Seite Languages & Tools zeigt je Sprache mit Kandidaten eine Zeile "Language server" als Auswahl (gleiche Kandidaten wie das Dropdown) und je Server mit Override eine Zeile "Binary path" mit Textfeld; kann das Settings-Schema Objekt-Schlüssel nicht als Zeilen darstellen, gilt die Annahme: zwei Zeilen "Edit in settings.json" (vorhandene Öffnen-Aktion der Settings-Seite) und die Auswahl nur im Dropdown. Beide Fälle im Protokoll festhalten.

## Einstiege

Statusleisten-Dropdown (V5), Palette (`editor::SelectLanguageServer`, `editor::RestartLanguageServer`, `editor::ShowLanguageServerLog`), Settings › Languages & Tools, Extensions-Tab (Sprach- und Server-Pakete), Notification-Aktion `Show log`, CLI/Control: `command.run editor::ListLanguageServers`.

## Berechtigungen, Datenschutz, Leistung

- Zustimmungsposten (Teil 1 `Consent`): `RunsProgram(program)` je Descriptor, `Downloads(url)` je Plattform-Download. Sprachpakete ohne Posten sind sofort aktiv.
- Kein Netz außer dem expliziten Download in V13. Keine Telemetrie.
- Leistung: `detect` höchstens 1 ms bei 100 Sprachen (Test mit synthetischen Sprachen, Wert im Protokoll); Registry-Umbau höchstens 20 ms; Dropdown öffnet ohne Prozessstart; Verfügbarkeitsermittlung im Hintergrund; ein Server-Start belastet den Vordergrundthread nicht (bestehende Regel). Syntax: Highlight-Aktualisierung bleibt Viewport-begrenzt (Dokumentation in `syntax.rs`).
- Speicher: Grammatik-Konfigurationen bleiben lazy und gecacht (wie `config()`).

## Randfälle (Verhalten festgelegt)

| Fall | Verhalten |
|---|---|
| Manuell gewählte Sprache gehört zu einem deaktivierten Paket | gespeicherte Id bleibt, das Dokument wird bis zur Reaktivierung als `plain-text` behandelt; Dropdown der Sprachwahl listet nur aktive Sprachen |
| `lineComment` fehlt, `editor::ToggleComment` | wirkungslos; Hinweis über das vorhandene Editor-Statusitem (kurzer Text "No line comment for <name>"), keine Notification |
| Paketdetail (Teil 1) | zeigt zusätzlich Konflikt- und `inactive`-Hinweise der Sprach- und Server-Pakete (Erweiterung der Detailseite in LNG-3/LNG-4) |
| Update eines Server-Pakets | nur für Registry-Pakete (Teil 4); lokale Pakete haben kein Update |
| Auswahl nennt Server, dessen Paket deaktiviert wurde | wie nicht gesetzt (Standardregel); Dropdown zeigt Hinweis |
| Zwei Pakete deklarieren dieselbe Server-Id | das zuerst geladene (Built-in vor Extension, dann Id-Reihenfolge) gewinnt, das andere wird `Rejected`-Eintrag im Paketdetail |
| Server-Descriptor nennt eine Sprache, die nicht existiert | Descriptor `inactive` (L4), Hinweis im Tab "language `x` is not installed" |
| Binary fehlt (`NotFound`) | Dropdown zeigt Zustand, kein Banner, keine Notification |
| Server startet, antwortet nicht auf `initialize` binnen Frist | bestehende Timeouts (`LanguageServerTimeoutPolicy`), Zustand `Failed`, Notification einmal |
| Projekt nicht vertraut, Server `requires_trust` | `NeedsTrust` im Dropdown; kein Start; Vertrauensfrage wie ADR 0015 Punkt 7 |
| Remote-Datei (SSH-Staging `labonair_remote_edits`) | kein Server, Dropdown zeigt keinen Auslöser |
| Nutzer-Override-Pfad existiert nicht oder ist nicht ausführbar | `NotFound{program: <pfad>}` |
| Override-Pfad liegt innerhalb der Projektwurzel | wird akzeptiert (Nutzerentscheidung), aber nie als Projekt-Scope-Wert |
| Registry-Wechsel während ein Server startet | laufende Leases bleiben, Wechsel wirkt erst bei nächster `acquire` oder Auswahl |
| Sprach-Pack mit ungültiger Regex in `firstLinePattern` | Sprache abgelehnt mit Grund |
| Zwei Sprachen beanspruchen `firstLinePattern` | die lexikographisch kleinere Id gewinnt; Warnung im Detail |
| `highlights.scm` nutzt unbekannte Captures | ignoriert; Detail nennt die Namen (höchstens 10) |
| Download-Hash falsch | Abbruch, nichts entpackt, Fehlertext "checksum mismatch" |
| Archiv enthält `../` oder Symlinks | Abbruch, "unsafe archive entry <name>" |
| Plattform ohne `download`-Eintrag | Aktivierung erlaubt, Hinweis (V13), Server `NotFound`, falls kein PATH-Treffer |
| Server wechselt während `didChange`-Burst | alte Leases geben frei, neue `didOpen` mit aktueller Version (L2) |
| `editor.languageServers` auf `off` für Sprache | kein Prozess; Syntax-Fallback arbeitet |
| Mehrere Editoren derselben Wurzel und Sprache | teilen einen Prozess (Lease-Zähler, bestehende Logik) |

## Integration in den Code (verbindlich)

- **Neu** `crates/language-core` (`labonair-language-core`): `//!`-Doku, Eintrag in `Cargo.toml` und `scripts/crate-graph.toml`; Abhängigkeiten `serde`, `serde_json`, `regex` (im Lockfile vorhanden, als Workspace-Dependency führen), `thiserror`, `url`. Verbraucher: `labonair-editor`, `labonair-extensions-core`, `labonair-extensions`. Keine Abhängigkeit auf `tree-sitter`.
- **`crates/extensions-core`**: `KindSpec::Language`/`LanguageServer` (Teil 1 Platzhalter) werden zu echten Typen aus `language-core`; Validierung (V11, Descriptor-Regeln: Ids, `https`-URLs, sha256 64 Hexzeichen, Plattform-Schlüssel, höchstens 8 Server je Paket, höchstens 32 Sprachen je Paket); `Consent`-Ableitung (`RunsProgram`, `Downloads`).
- **`crates/editor/src/language.rs`**: `Language` wird gelöscht; ein dünnes Modul `languages.rs` (Global `Languages`, Revision, Konsumenten). `LanguageId(Language)` in `language_services.rs:36` wird durch den Typ aus `language-core` ersetzt. Alle Fundstellen (Liste in "Regeln") migrieren. Konstanten `LanguageId::RUST` usw. nur, wo Code Sprachen vergleicht.
- **`crates/editor/src/syntax.rs`**: `config(grammar_name)` statt `config(language)`; `build_config` wird `builtin_grammars()` (Name -> Parser und Standard-Queries); Cache nach Grammatikname plus Query-Hash; `SyntaxHighlighter::new(language_config)`.
- **`crates/editor/src/editing.rs:1195`**: `toggle_comment` liest `line_comment` aus der Sprache des Dokuments (Zugriff über `Document::language()` und `Languages`).
- **`crates/editor/src/servers.rs`**: `ServerSpec::builtin` gelöscht; `LanguageServers` erhält `Arc<LanguageRegistry>`-Zugriff, `acquire(path, language, server_id)`, `candidates(path, language) -> Vec<ServerCandidate>`, `restart(path, language)`; `Key = (Wurzel, ServerId)`; `Slot::Failed` wird bei `restart` zurückgesetzt; Binary-Suche nach Sicherheitsregel 2; Prozess-Umgebung nach Regel 5.
- **`crates/editor/src/lsp_process.rs`**: `ProcessServerConfig` bekommt `workspace_name` (V9) und `settings` (LNG-7); Logdatei (V8) in einem eigenen Modul `server_log.rs` (neu).
- **`crates/editor-ui`**: Dropdown in `editor/chrome.rs` (neue Datei `editor/language_server_menu.rs`), `ui-kit::select_popover`/`SelectOption`; Auswahl, Restart, Log-Öffnen als `EditorCommandInvocation`-Varianten (Muster `SetLanguage` in `editor/command_invocations.rs:13`).
- **`crates/editor/src/command_ids.rs`, `command_provider.rs`**: neue Ids V6, Descriptoren mit Argumentschema; Untermenü für die Palette (Muster: `command_provider.rs` der Theme-Crate).
- **Settings**: `crates/settings-content` (Typen), `crates/settings-ui` (Zeilen), Nutzer-Scope-Prüfung; `docs/settings.md` aktualisieren.
- **Shell**: `bootstrap.rs` registriert `LanguageConsumer`/`ServerConsumer` (Aufruf der Registrierungsfunktion des Editors); kein Sprach-/Serverwissen im Shell.
- **Docs**: ADR 0015 (Punkte 2, 3 neu, Download-Regel), `docs/extensions.md` Abschnitte "Language packages", "Language server packages", Liste `HIGHLIGHT_NAMES`, `docs/modules.md` (Zeile Editor), `docs/registries.md`, `docs/security.md`, `docs/lint-rules.md`.
- **Externe Programme**: keine neuen; Server-Binaries zur Laufzeit. Texte Englisch.
- **WASM (nur LNG-9)**: `tree-sitter` mit Feature `wasm` und `wasmtime` laut Spike-Ergebnis; Version exakt so, wie `tree-sitter 0.25` es verlangt (im Spike prüfen, nicht raten).

## Algorithmen im Detail

**Längste Endung.** Dateiname normalisiert (lowercase). Für jede Sprache und jede Endung `e`: Treffer, wenn Name auf `"." + e` endet (oder Name == `e` bei ".bashrc"-artigen Namen über `fileNames`). Gewählt wird der Treffer mit der größten Länge von `e`; Gleichstand nach Konfliktregel V1. Index: `HashMap<String, Vec<LanguageId>>` auf Endung (kleinbuchstabig); Aufsuche durch Abschneiden des Namens an jedem Punkt von links nach rechts (`a.b.tar.gz` -> `b.tar.gz`, `tar.gz`, `gz`).

**Auswahl-Cache.** Je (Wurzel, Sprache) wird die Auswahl nach V4 einmal berechnet; Invalidierung bei Registry-Revision und Settings-Änderung von `editor.languageServers`.

**Archiv entpacken.** `flate2::read::GzDecoder` plus `tar::Archive` mit eigener Eintragsschleife: Pfad kanonisch relativ prüfen (keine `..`, keine Wurzel, keine Symlink-/Hardlink-Einträge, nur reguläre Dateien und Verzeichnisse), Summenzähler für Größe und Anzahl, Ziel ist ein neues temporäres Verzeichnis neben dem Zielort, danach Rename. Format `gz` (eine Datei): Dekompression in die Datei `binary`.

**LNG-0 Spike (Entscheidung GO/NO-GO für WASM-Grammatiken).** Wegwerf-Arbeit in einem `git worktree` unter `~/Developer/sandbox/labonair-wasm-spike` (Branch `spike/wasm`, wird nie gemergt oder gepusht; Release-Builds dort, das Repo bleibt unverändert). Messmittel für Kaltstart: Zeitdifferenz zwischen Prozessstart und dem ersten Fenster-Log (`tracing`-Zeitstempel); gibt es keinen solchen Messpunkt, entscheiden Größe, Parse-/Highlight-Zeit und Highlighter-Aufwand allein, und der Bericht nennt das. Messen und im Bericht `docs/audit/wasm-grammars.md` (neu, mit Zahlen) festhalten:
1. Release-Größe von `labonair` mit und ohne `tree-sitter/wasm` plus `wasmtime` (Differenz in MiB) und Zunahme der Kaltstartzeit bis zum ersten Fenster (Mittel aus 5 Läufen).
2. Wird eine `.wasm`-Grammatik (z. B. JSON, gebaut mit `tree-sitter build --wasm`; Werkzeug und Voraussetzungen (wasi-sdk/Docker/emscripten) notieren) in einem `tree_sitter::Parser` mit `WasmStore` geladen und geparst?
3. Läuft die Highlight-Pipeline mit einer WASM-Sprache? `tree-sitter-highlight 0.25`: prüfen, ob `Highlighter`/`HighlightConfiguration` einen `WasmStore` zulassen. Falls nicht: Aufwand eines eigenen Highlighters mit `Parser` + `QueryCursor`, der dieselben `HighlightSpan`s wie `syntax.rs` liefert (Test gegen die Rust-Fixture).
4. Zeit für Parse + Highlight einer 5000-Zeilen-JSON-Datei nativ gegen WASM (Median aus 20 Läufen).
**GO**, wenn: Größenzuwachs höchstens 25 MiB (**darüber ist die Entscheidung NO-GO**, der Agent fragt nicht nach), Kaltstart-Zuwachs höchstens 50 ms, WASM-Parse+Highlight höchstens das Dreifache von nativ, und ein eigener Highlighter höchstens 400 Zeilen. Sonst **NO-GO**: LNG-9 entfällt, Sprach-Pakete benutzen `builtin`-Grammatiken; die Spec bleibt vollständig gültig (Zeile im Protokoll). Der Bericht nennt die Zahlen, nicht nur das Ergebnis.

## Prüfstellen

Vorhandene Muster: `crates/editor/src/language.rs` Tests (`detects_common_extensions`, `all_languages_have_unique_stable_ids_and_labels`), `crates/editor/src/language_services/tests.rs`, `crates/editor/tests/lsp_process.rs` (Prozess gegen Test-Server), `crates/editor/tests/language_runtime.rs`, `crates/editor-ui/src/editor/tests.rs` (`TestAppContext`, `manual_language_mode_refreshes_editor_owned_language_state`), ADR-0015-Tests in `servers.rs`.

1. **Charakterisierung (vor LNG-1 geschrieben):** Endungs-/Namensmatrix, 5 Server-Descriptoren Feld für Feld, Highlight-Spans je Grammatik.
2. `detect`: längste Endung, Dateiname vor Endung, First-Line, Konfliktregeln, Groß-/Kleinschreibung, manuelle Wahl.
3. Descriptor- und Sprach-Validierung (Regeln aus V11, "Integration": Ids, https, sha256, Plattformen, Regex).
4. Auswahlregel V4 (alle Zweige) und Nutzer-Scope-Zwang (Projekt-Scope-Wert verworfen).
5. `servers.rs`: Verfügbarkeit (`NotFound`, `NeedsTrust`, `Ready`), Restart aus `Failed`, Schlüssel (Wurzel, Id), Auswahlwechsel gibt Lease frei (L2) mit Testserver aus `tests/lsp_process.rs`.
6. `toggle_comment` je Sprache (`//`, `#`, `--`, keines) inkl. Entkommentieren.
7. Registry-Wechsel live (V12): Test mit zwei Extension-Paketen in temporärem Verzeichnis, Editor ändert Sprache ohne Verlust von Cursor/Undo.
8. Protokoll (LNG-7): `workspace/configuration`-Antwort, `registerCapability`-Ack, `$/progress` -> Activity, `logMessage` -> Logdatei, `didSave`, `didChangeConfiguration` mit Testserver.
9. Download/Entpacken (LNG-8) gegen einen lokalen Test-HTTP-Server (kein echtes Netz; neu zu bauen, `tokio::net::TcpListener` auf `127.0.0.1:0`, im Updater existiert kein solches Muster): Erfolg, falscher Hash, bösartiges Archiv, Abbruch, Atomizität.
10. UI-Zustände (`TestAppContext`): Dropdown-Zeilen je Zustand, Auswahl schreibt Setting, Restart, leise ohne Kandidaten.
11. Server-Log: Rotation, Modus 0600, Zeilenkürzung.

## Arbeitspakete

- [ ] **LNG-0 Spike WASM-Grammatiken.** Durchführung "LNG-0 Spike". Ergebnis: Bericht `docs/audit/wasm-grammars.md` mit Zahlen und der GO/NO-GO-Entscheidung; keine Änderung am Repo außer dem Bericht. Erfüllt: Entscheidung 1 (Grammatik-Nachladbarkeit, Vorbedingung). **Fertig, wenn** der Bericht die vier Messungen mit Zahlen enthält, die Entscheidung GO oder NO-GO begründet nennt und im Protokoll steht; bei NO-GO ist LNG-9 im Protokoll als entfallen markiert.
- [ ] **LNG-1 Sprach-Kern und Charakterisierung.** Prüfstelle 1 (Charakterisierungstests gegen den **unveränderten** Code), Crate `language-core` mit `LanguageId`, `LanguageConfig`, `LanguageRegistry`, `detect`; Built-in-Paket `labonair-languages` (V2, V10) als eingebettete Daten. Noch keine Migration des Editors. Erfüllt: V1, V2, V10 (Sprachen). **Fertig, wenn** `cargo test -p labonair-language-core` Prüfstellen 2 und 3 (Teil Sprachen) grün meldet und ein Test jede Zeile der Charakterisierungsmatrix gegen `detect` des Built-in-Pakets prüft (Ergebnis identisch).
- [ ] **LNG-2 Migration des Editors auf `LanguageId`.** Alle in "Regeln" gelisteten Fundstellen, `Language`-Enum und `from_path` **gelöscht**, `syntax.rs` auf `builtin_grammars()`, `lsp_id` aus der Sprachkonfiguration, `toggle_comment` aus `lineComment` (V3, Prüfstelle 6), Session-Wiederherstellung liest die alten Ids unverändert (Fixture-Test mit einer gespeicherten manuellen Sprachwahl `"rust"`). Erfüllt: V3, Grundsatz stabile Ids, Entscheidung 1 (Sprachen). **Fertig, wenn** `cargo test -p labonair-editor -p labonair-editor-ui` komplett grün ist (inklusive der unveränderten Charakterisierung aus LNG-1, portiert), `grep -rnw "enum Language" crates` nichts findet und `cargo clippy --workspace --all-targets -- -D warnings` grün ist.
- [ ] **LNG-3 Sprach-Pakete aus Extensions.** `LanguageConsumer`, V11 (Pakete mit `builtin`-Grammatik und eigenen Queries), V12 (Live-Wirkung), Konfliktwarnungen im Paketdetail (Teil 1 Detailseite), Integration mit Teil 1 EXT-2. Erfüllt: Entscheidung 4 (`language`), V11, V12, Randfälle zu Sprachen. **Fertig, wenn** `cargo test -p labonair-editor -p labonair-extensions` Prüfstelle 7 grün meldet und ein Test ein Paket mit der Sprache `kdl` (Endung `kdl`, `builtin`-Grammatik `toml`, eigene `highlights.scm`) laden lässt, `detect("a.kdl")` = `kdl` ergibt und nach Deaktivieren `plain-text`.
- [ ] **LNG-4 Server-Descriptoren aus Paketen.** ADR 0015 ändern (Punkte 2 und 3, Download-Regel nach Sicherheitsregeln 1 bis 4); `ServerDescriptor`, Built-in-Paket `labonair-language-servers` (V10, Feld für Feld gleich), `ServerConsumer`, `LanguageServers` registry-getrieben (`acquire` mit Server-Id), `ServerSpec::builtin` **gelöscht**, `Key = (Wurzel, ServerId)`, Verfügbarkeitsermittlung (V7), Override aus `editor.languageServerBinaries` (Sicherheitsregel 2), Prozess-Umgebung (Regel 5). Erfüllt: Entscheidung 1 (Server), Sicherheitsregeln 1, 2, 4, 5, V10. **Fertig, wenn** `cargo test -p labonair-editor` die Prüfstellen 4, 5 (ohne Auswahl-UI) und die Charakterisierung der 5 Server grün meldet, die bestehenden ADR-0015-Tests (Vertrauen, Remote, `requires_trust`) unverändert bestehen und `grep -rn "fn builtin" crates/editor/src/servers.rs` nichts findet.
- [ ] **LNG-5 Auswahl, Dropdown, Commands, Settings.** Auswahlregel V4, `candidates`, Settings-Schlüssel samt Nutzer-Scope-Zwang, Dropdown (V5), Commands V6, Settings-Zeilen. Erfüllt: Entscheidung 3, V4 bis V6. **Fertig, wenn** `cargo test -p labonair-editor -p labonair-editor-ui -p labonair-settings -p labonair-settings-ui` die Prüfstellen 4 (komplett) und 10 grün meldet; im laufenden Fenster (`scripts/dev.sh`) bei einer `.rs`-Datei im Dropdown `rust-analyzer` (Built-in) erscheint, die Auswahl "No language server" den Prozess beendet (`pgrep rust-analyzer` leer) und die Rückwahl ihn neu startet, sofern `rust-analyzer` auf dem `PATH` liegt (sonst zeigt die Zeile "not found: install `rust-analyzer` …"; Ergebnis im Protokoll, sonst "nicht verifizierbar").
- [ ] **LNG-6 Zustände, Log, Projektwurzel.** V7 (Zustände), V8 (Log, Rotation, `Show log`), V9 (Wurzel-Rückfall, `workspaceFolders.name`), Notification-Aktion `Show log`, `Restart` aus `Failed`. Erfüllt: V7 bis V9. **Fertig, wenn** `cargo test -p labonair-editor` Prüfstellen 5 (Restart), 11 und einen Test für V9 (Datei ohne Marker im Space-Ordner -> Wurzel = Space-Ordner; `name` = Ordnername) grün meldet.
- [ ] **LNG-7 LSP-Client-Lücken.** `workspace/configuration` (Antwort aus `settings` des Descriptors: je angefragtem `section` Punktpfad-Lookup, sonst `null`), `client/registerCapability`/`unregisterCapability` (Ack `null`), `window/workDoneProgress/create` (Ack) und `$/progress` -> `ActivityCenter` (`key` = `lsp:<server>:<token>`, `show_after` 500 ms), `window/logMessage` -> Logdatei, `window/showMessage` (Typ Warnung/Fehler -> Notification, dedupliziert; sonst Log), `workspace/applyEdit` (nur innerhalb der Wurzel, sonst `applied:false`), `workspace/didChangeConfiguration` nach `initialized` mit `settings`, `textDocument/didSave` bei passender Server-Fähigkeit (`textDocumentSync.save`). Vor dem Edit `lsp_process.rs` ganz lesen (Server-Anfragen-Behandlung) und die Messung "nicht vorhanden" erneut bestätigen. Erfüllt: Entscheidung 2 (funktionsfähig wie ein Editor), Sicherheitsregel 7. **Fertig, wenn** `cargo test -p labonair-editor --test lsp_process` Prüfstelle 8 grün meldet (Testserver sendet jede der Server-Anfragen und erwartet die Antworten) und das bestehende `lsp_process`-Testpaket unverändert grün bleibt.
- [ ] **LNG-8 Server-Binaries bei der Zustimmung.** Zustimmungshaken (`ConsentHook`) im Extensions-Host (Teil 1 EXT-4 Dialog), Download/Entpacken nach "Algorithmen" und Sicherheitsregel 3, Fortschritt im Dialog, Deinstallation und Update des verwalteten Verzeichnisses (V13), Auswertung in der Binary-Suche (Regel 2). Erfüllt: Entscheidung 5, V13, Randfälle zu Download. **Fertig, wenn** `cargo test -p labonair-extensions -p labonair-editor` Prüfstelle 9 grün meldet und ein Test mit lokalem HTTP-Server ein `tar.gz` mit einem Skript als `taplo` lädt, das Binary unter `<temp>/extensions/servers/…` ausführbar ablegt und von `candidates` als `Ready` gemeldet wird.
- [ ] **LNG-9 WASM-Grammatiken (nur bei LNG-0 GO).** `GrammarRef::Wasm`, Laden über `WasmStore`, Highlighter nach Spike-Ergebnis, Grammatik-Dateigrößenlimit 8 MiB, Grammatik-Fehler lehnen die Sprache ab. Erfüllt: Entscheidung 1 (Grammatiken nachladbar). **Fertig, wenn** ein Test eine eingebettete Test-`.wasm`-Grammatik lädt und die erwarteten `HighlightSpan`s liefert und `scripts/check.sh` grün ist; bei NO-GO: Paket gestrichen, Protokollzeile.
- [ ] **LNG-10 Dokumentation, Schutz, Aufräumen.** `docs/extensions.md`, `docs/modules.md`, `docs/settings.md`, `docs/registries.md`, `docs/security.md`, `docs/lint-rules.md` (Regeln: kein `match` über Sprach-Ids für Grammatik-Zuordnung außerhalb `builtin_grammars()`; Projekt-Scope-Wert für `editor.languageServer*` wird verworfen), Löschen verwaister Typen (`LanguageServerId`-Ableitungen aus Programmnamen). Erfüllt: Grundsätze. **Fertig, wenn** `scripts/check.sh` grün ist und `grep -rnw "Language::[A-Z]" crates` keinen Treffer liefert (die Konstanten heißen `LanguageId::…`, das Wortgrenzen-Muster trifft sie nicht).

## Abdeckung

| Auftrag, Verhalten, Randfall | Pakete |
|---|---|
| Entscheidung 1 (Sprachen, Grammatiken, Server als Extensions) | LNG-1 bis LNG-4, LNG-9 |
| Entscheidung 2 (funktionsfähiger Editor, Projekte) | LNG-6, LNG-7 |
| Entscheidung 3 (Dropdown) | LNG-5 |
| Entscheidung 4 (Arten) | LNG-3, LNG-4 |
| Entscheidung 5 (Programm/Download sichtbar) | LNG-4, LNG-8 |
| V1, V2, V3 | LNG-1, LNG-2 |
| V4, V5, V6 | LNG-5 |
| V7, V8, V9 | LNG-4, LNG-6 |
| V10 | LNG-1, LNG-4 |
| V11, V12 | LNG-3 |
| V13 | LNG-8 |
| Sicherheitsregeln 1, 2, 4, 5 | LNG-4 |
| Sicherheitsregel 3 | LNG-8 |
| Sicherheitsregeln 6, 7 | LNG-6, LNG-7 |
| Sicherheitsregel 8 | LNG-4, LNG-6 |
| Randfälle Sprachen | LNG-1, LNG-3 |
| Randfälle Server/Dropdown | LNG-4, LNG-5, LNG-6 |
| Randfälle Download | LNG-8 |

## Feature-Parität (bei Umbauten)

Unverändert: alle 22 Sprach-Ids, Anzeigenamen und Erkennungsregeln; die 14 Grammatiken (plus Markdown als Sonderfall ohne tree-sitter-Parser) inklusive Markdown-Sonderfall und Highlight-Ergebnis; die 5 Server mit Argumenten, `env`, `initializationOptions`, `rootMarkers`, `requires_trust`; Vertrauensfrage und `trusted_projects.json`; kein Server für Remote-Dateien; Server-Start nur bei gefundenem Binary in absoluten `PATH`-Einträgen außerhalb der Projektwurzel; `editor::RestartLanguageServer`; leises Syntax-Fallback ohne Banner; Banner bei `LocalProcess` Starting/Running/Crashed; alle heutigen Editor-Tests (nach Portierung). **Bewusste Änderungen:** `toggle_comment` nutzt je Sprache das richtige Zeichen (Fehlerbehebung); `workspaceFolders.name` ist der Ordnername. Der Review prüft jede Zeile.

## Ausführung

- Stand steht in Häkchen, Protokoll und `git log`, so ist ein Lauf wiederaufnehmbar.
- Je Paket: umsetzen, "Fertig, wenn" ausführen, Checks grün, Häkchen, Protokollzeile, Commit `extensions-languages: <ID> <Titel>`. Kein Push.
- Lücke: konservativste Variante bauen, "Annahme: …" protokollieren.
- Anhalten bei Datenverlust-, Sicherheits- oder Berechtigungsfragen, bei Unumkehrbarem oder nach außen Gerichtetem und wenn die Spec dem Code grundlegend widerspricht.
- Am Ende prüft ein frischer Agent gegen die Spec (PASS/FAIL). Nach zwei FAIL in Folge anhalten.
- Letzte Zeile: `SPEC-DONE extensions-languages` oder `SPEC-BLOCKED <Grund>`.

## Neue Ideen (später)

- Mehrere Server je Sprache (Zed-Stil `!name`/`...`), Multiplexing in `LanguageServiceRuntime` (z. B. Tailwind neben TypeScript, ESLint).
- Server auf SSH-Hosts (Ausführung auf dem Remote-Host über den Session-Host/SSH-Kanal).
- Outline-, Klammer-, Einrückungs-, Textobjekt-Queries und Block-Kommentare, wenn der Editor sie nutzt.
- `workspace/didChangeWatchedFiles`, `didChangeWorkspaceFolders`, Server-Auswahl je Projekt.
- ZIP-Archive; Formatter-Extensions; Semantic-Token-Regeln; LSP-Trace-Ansicht.

## Protokoll

| Datum | Paket | Entscheidung oder Annahme | Grund | Beleg | Ergebnis |
|---|---|---|---|---|---|

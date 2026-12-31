# Spec: Extensions-Plattform (Paketformat, Lebenszyklus, Extensions-Tab)

Teil 1 von 4. Teil 2: [extensions-code.md](extensions-code.md) (Lua-Code-Extensions und Permission-Layer). Teil 3: [extensions-languages.md](extensions-languages.md) (Sprachen, Grammatiken, Language Server, Dropdown). Teil 4: [extensions-registry.md](extensions-registry.md) (Marketplace, Index, Cache, Installation aus dem Netz). **Feste Gesamtreihenfolge** (Mergekonflikte in `extensions-core` vermeiden): EXT-0 bis EXT-4, EXT-5, EXT-6, EXC-1 bis EXC-3, LNG-0 bis LNG-8, EXC-4 bis EXC-8, LNG-9 und LNG-10, REG-0 bis REG-6, EXT-7 zuletzt. Ein Paket darf übersprungen werden, wenn sein Voraussetzungs-Teil fehlt, nie umsortiert. ADR-Nummern: `docs/specs/remote-servers.md` reserviert 0026 und 0027; diese Specs verwenden **0028** (Extensions-Plattform, EXT-0) und **0029** (Registry, REG-0).

## Steckbrief

| | |
|---|---|
| Status | Entwurf |
| Herkunft | Gespräche vom 2026-12-22 bis 2026-12-30 (Extensions-Konzept, Zed-Vergleich, LSP-Überarbeitung); `docs/ideas/extensions-system.md` (Git-Historie, gelöscht in 2b74844); ADR 0012; `docs/product.md` Entscheidung vom 2026-12-02 |
| Abhängigkeiten | keine (Teil 1 ist die Basis) |
| Berechtigungen | Neue Crates, neue ADRs, Änderung von ADR 0012 und 0015, Änderung von `docs/product.md` und `docs/security.md`. Kein Push, kein PR, kein Release, kein GitHub-Repo anlegen (ausdrückliche Freigabe nötig) |
| Standardzustand | Alle heutigen Themes, Icon-Themes und das heutige Verhalten des Editors bleiben unverändert sichtbar. Neu sind nur der Extensions-Tab und der Ordner `~/.config/labonair/extensions/` |

## Entscheidungen des Nutzers (verbindlich)

1. Extensions liegen unter `<config_dir>/extensions/<id>/` (macOS: `~/.config/labonair/extensions/`). **Jeder Unterordner ist eine Extension mit einem Manifest.** Es gibt kein einzelnes `init.lua` mehr (Teil 2 migriert es).
2. Das Manifest bestimmt die **Art** (`kind`) der Extension: Theme, Icon-Theme, Snippets, Keymap, Sprache, Language Server, Code (Lua). Welche Arten es gibt, richtet sich danach, was gebraucht wird.
3. Code-Extensions laufen in Lua (Luau) und unterliegen einem **Permission-Layer**: nur was im Manifest steht und vom Nutzer erlaubt wurde, ist möglich; ein Verstoß blockiert, deaktiviert die Extension und meldet es (Teil 2).
4. Verwaltung in einem **eigenen Tab** (nicht Settings): installieren, deinstallieren, aktivieren, deaktivieren, aktualisieren, Details samt README (hier: lokal; Marketplace in Teil 4).
5. Alles, was heute hartcodiert ist (Sprachen, Grammatiken, Language Server, Themes, Icon-Themes), wird **eingebaute Extension im selben Format** und ist langfristig auch per Extension nachladbar (Teile 3 und 4).
6. Der Marketplace ist ein GitHub-Repo, in das jeder per PR seine Extension einträgt, mit Bereichen je Art, Index und lokalem Cache (Teil 4).
7. Der Nutzer sieht beim Installieren **alle angefragten Berechtigungen** und entscheidet selbst.

Annahmen des Spec-Autors (im Protokoll bestätigen oder ändern): genau eine Art pro Paket; Manifest ist striktes JSON (`extension.json`); Id ist kebab-case ohne Herausgeber-Präfix; Nutzer-Themes aus dem Theme-Editor bleiben in `<config_dir>/themes/` und werden nicht zu Extensions; Safe-Mode lädt keine Nicht-Built-in-Extension. **Annahmen gelten als Entscheidung, bis der Nutzer im Protokoll oder im Gespräch widerspricht; der Agent fragt nicht nach.**

## Regeln für den ausführenden Agent

- `CLAUDE.md` (Repo) gilt: kein `unwrap()` für vorhersehbare Fehler, GPUI-Vordergrundthread nie blockieren (Dateizugriffe über Hintergrund-Tasks), kein `#[allow]` ohne `reason`, Kommentare nur "warum" in Gegenwartsform, jede Crate-Wurzel hat ein `//!`.
- **ADRs vor der Umsetzung.** EXT-0 schreibt ADR 0028 (Extensions: Paketformat, Lebenszyklus, Vertrauen) und passt ADR 0012 und ADR 0015 an, bevor Code entsteht. ADR-Regeln aus `docs/adr/README.md` (kein "Superseded", keine Änderungsnotizen, unter 60 Zeilen, jede genannte Struktur existiert).
- **Jeder Schritt löscht seinen alten Weg** (Nutzerregel). Beispiel: Wenn Themes aus Built-in-Paketen kommen, wird `bundled.rs`-Direktladen gelöscht, nicht daneben behalten.
- Neue Crates tragen Namen `labonair-extensions-core`, `labonair-extensions`, `labonair-extensions-ui` (Tabelle "Integration"). Jede neue Kante in `scripts/crate-graph.toml` eintragen und `scripts/check-crate-deps.sh` ausführen.
- **Pakete teilen:** Ein Paket, das erkennbar mehr als eine Session braucht, teilt der Agent in a/b/c (Protokollzeile mit Begründung, jedes Teilstück mit eigenem "Fertig, wenn"). Vorschläge: EXT-3 in 3a Quelle und Konsumenten, 3b Built-in-Migration, 3c Editor-UI; EXT-4 in 4a `PaneKind` und leerer Tab, 4b Liste und Detail, 4c Zustimmungsdialog und Notification.
- Vor EXT-1 `crates/cli/Cargo.toml` und `docs/specs/remote-servers.md` lesen: Binary- und Crate-Name des CLI (`labonair` aus `labonair-cli`) und geplante CLI-Änderungen festhalten; `ext` wird dort als Subcommand ergänzt.
- Jede Fehlerklasse bekommt eine Schutzvorrichtung (Test, Clippy-Lint oder `scripts/lint-repo.py`-Regel) und einen Eintrag in `docs/lint-rules.md` (Repo-Regel "Fix → guard").
- Das Tauri-Vorgänger-Repo `reference/` ist nur lesbar. `open -a Labonair` ist verboten; die App läuft über `scripts/dev.sh`.
- **Anhalten und fragen** bei: Änderungen an Release/Signing (`release.yml`, Versionen), Schreiben in echte Nutzerdaten außerhalb von Test-Verzeichnissen (`~/.config/labonair`, `~/Library/Application Support/Labonair`), `git push`, `gh repo create`, jedem Netzzugriff gegen echte Hosts in Tests.
- Tests nutzen temporäre Verzeichnisse (Muster: `theme_loader`-Tests in `crates/theme/src/registry.rs` mit `tempfile`-artigen Dirs, `crates/scripting/src/tests.rs`). Kein Test liest oder schreibt `~/.config/labonair`.
- Gate je Paket: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p <betroffene Crates>`, am Ende `scripts/check.sh`. UI-Pakete zusätzlich sichtbare Prüfung des laufenden Fensters (`scripts/dev.sh`); ist Aufnahme nicht möglich, steht im Protokoll "nicht verifizierbar".

## Ziel

Labonair bekommt ein einheitliches Erweiterungs-Paketformat. Ein Paket ist ein Ordner mit `extension.json`. Ein zentraler Host liest alle Pakete (eingebaute und installierte), prüft sie, hält ihren Zustand (aktiv, deaktiviert, braucht Zustimmung, abgelehnt) und verteilt die Inhalte an die jeweiligen Besitzer (Theme-Registry, Keymap, Editor, Scripting). Ein Tab "Extensions" zeigt und verwaltet sie.

**Grundsätze.**
- Eine Art pro Paket, deklarativ vor Code. Daten-Pakete (Theme, Icon-Theme, Keymap, Snippets, Sprache) brauchen keine Berechtigung und führen nichts aus.
- Der Besitzer einer Fähigkeit bleibt der Besitzer (Theme-Crate lädt Themes, Editor lädt Sprachen). Der Extensions-Host kennt Pakete, Zustand und Zustimmung, nicht deren Verhalten.
- Zustimmung (`Consent`) wird aus dem Manifest **abgeleitet**, nie frei eingegeben: Wer exec, Download oder Code braucht, erscheint in der Liste.
- Ein ungültiges oder inkompatibles Paket ist ein Eintrag mit Grund in der Liste, kein Absturz und kein stilles Verschwinden.
- Der Nutzer kann jede Extension jederzeit deaktivieren; der Host entfernt deren Beiträge atomar.

**Nicht-Ziele.** Code-Laufzeit und Permissions (Teil 2), Sprachen/LSP (Teil 3), Netzwerk/Marketplace (Teil 4). Beliebige UI aus Extensions (Panels, Pane-Typen, Statusbar-Items, Ghost-Text; Idee, siehe "Neue Ideen"). Profile, Workspace-Empfehlungen, Telemetrie, Bewertungen, Konten.

## Ist-Stand (nichts doppelt bauen)

| Pfad | Fakt | Schicksal |
|---|---|---|
| `crates/scripting/` (`lib.rs` 778 Zeilen plus `handles.rs`, `lab_api.rs`, `require.rs`, `host_calls.rs`) und `crates/scripting-ui/` | Ein Luau-Worker für `<config_dir>/init.lua`; `ScriptWorker::spawn(config_dir)` (`lib.rs:336`); GPUI-Seite mit `ScriptSink`, `install`, `start_host_pump` | Teil 2 |
| `crates/app/src/main.rs:34,79,152,180` | `labonair_scripting_ui::load(safe_mode)`, `install`, `report_initial_error`, `start_host_pump` | Teil 2 ersetzt durch Extension-Host |
| `crates/shell/src/theme_loader.rs:24` `themes_dir()` = `<config_dir>/themes` | Nutzer-Themes werden hier geladen, mit Live-Reload und `RejectedTheme`-Notification (`OPEN_THEMES_FOLDER`) | bleibt für Nutzer-Themes; Extension-Themes kommen als zusätzliche, schreibgeschützte Quelle (EXT-3) |
| `crates/theme/src/registry.rs:518` `ThemeRegistry::load_user_themes(dir)`, `ThemeFamilyContent`, `validate` (je ein light und dark Variant) | JSON-Familien-Format, `RejectedTheme` | wird um Quelle erweitert (EXT-3) |
| `crates/theme/src/bundled.rs` (`BUNDLED_THEMES`), `crates/theme/assets/themes/{labonair.json,builtin/}`, `crates/theme/assets/icon_themes/{labonair.json,material-icon-theme.json}` | Eingebettete Themes und Icon-Themes | werden Built-in-Pakete (EXT-3) |
| `crates/theme/src/icon_theme.rs` `IconThemeRegistry::builtin()`, `IconThemeMeta`, `IconThemeContent` | Icon-Theme-Registry ohne Nutzer-Verzeichnis | erhält Extension-Quelle (EXT-3) |
| `crates/theme/src/store.rs` `ThemeStore::reload_user_themes`, `replace_user_themes`, `list_themes`, `list_icon_themes` | Zustand, Vorschau, Auswahl | bleibt Besitzer (EXT-3) |
| `crates/workspace/src/pane_kind.rs` `PaneKind` (6 Varianten, `ALL`, `is_singleton`) | Geschlossenes Enum; `Onboarding` ist das Muster für einen vom Shell gelieferten Singleton-Tab | `PaneKind::Extensions` neu (EXT-4) |
| `crates/commands/src/registry.rs` `register_runtime`, `replace_runtime`, `remove_source` | Laufzeit-Commands mit Namespace `user::` oder `ext_<id>::` (ADR 0005 Punkt 21) | wird genutzt (Teil 2, EXT-2 für `extensions::`) |
| `crates/filesystem/src/paths.rs` `config_dir()`, `data_dir()` | `~/.config/labonair` (0700), macOS `~/Library/Application Support/Labonair` (0700) | einzige Pfadquelle |
| `crates/keymap` (`adapter.rs`, `file.rs`, `runtime.rs`), `crates/shell/src/keymap_loader.rs` | Ebenen: ausgeliefert, Owner-Defaults, Nutzer-`keymap.json`, Script-Ebene (`KeybindSource::Script`) | Extension-Ebene (EXT-5) |
| `crates/editor/src/editing/snippet.rs` | Snippet-Expansion im Editor | Snippets-Art (EXT-6, nach Prüfung) |
| `crates/snippets` | Terminal-Befehlssnippets in SQLite (`snippets_get_all`), **nicht** Editor-Snippets | unberührt |
| `docs/product.md:18,54` | Lokale Lua-Skripte und lokale Extension-Pakete sind erlaubt (2026-12-02). Marketplace, Konten, Remote-Index "nicht freigegeben" | EXT-0 / Teil 4 REG-0 dokumentiert die neue Nutzerentscheidung |
| `docs/adr/0012-luau-scripting.md` | "This is not an extension sandbox ... must not be reused" | wird in Teil 2 umgeschrieben |
| `docs/ideas/power-user-deferred.md` letzte Zeile | Verweis auf nicht mehr vorhandene `extensions-system.md` | Zeile löschen (EXT-0) |

## Architektur

Neue Crates (je ein Besitzer, Gründe nach `docs/modules.md` Abschnitt 2):

- `labonair-extensions-core` (GPUI-frei): Manifest-Typen, Validierung, Paket-Leser, `ExtensionId`, `Kind`, `Consent`, Zustandsdatei, Versionen. Der Core ist getrennt, weil CLI und Registry-CI ihn ohne GPUI brauchen.
- `labonair-extensions`: GPUI-Seite (`ExtensionHost` als `Global`), Scan, Watch, Verteilung an Besitzer, Commands `extensions::*`, Einstellungs-Anbindung.
- `labonair-extensions-ui`: der Tab (View, Detailseite, Zustimmungsdialog) mit `labonair-ui-kit`.

Datenfluss:

```
Ordner (Built-in eingebettet, <config>/extensions/*)  ->  Scan (Hintergrund)  ->  Manifest-Parse + Validierung
   -> ExtensionState (state.json)  ->  Status je Paket  ->  Verteilung: pro Kind ein Beitrags-Konsument des Besitzers
   <- Änderungen: Tab-Aktionen, Datei-Watch (300 ms Entprellung), Neustart
```

Invarianten:
- I1: Eine Id kommt höchstens einmal vor. Built-in gewinnt gegen einen Ordner gleicher Id (der Ordner wird `Rejected` mit Grund "id belongs to a built-in extension").
- I2: Der Ordnername ist gleich `manifest.id`; sonst `Rejected`.
- I3: Beiträge einer Extension werden **vollständig neu** an den Besitzer übergeben (Snapshot aller aktiven Pakete einer Art). Der Besitzer ersetzt atomar (Muster `replace_runtime`). Kein Delta-Protokoll.
- I4: Der Host schreibt nie in den Paketordner. Zustand liegt in `<data_dir>/extensions/state.json`, Paketdaten in `<data_dir>/extensions/data/<id>/`.
- I5: Disk-Zugriffe des Scans geschehen nie auf dem Vordergrundthread.
- I6: Beiträge einer Art werden nur an den Besitzer geliefert, wenn der Status `Enabled` ist.

Beitrags-Konsumenten: Besitzer registrieren sich beim Start über eine typisierte Funktion (`ExtensionHost::register_consumer::<K>(...)`, Registrierung nach `docs/registries.md` "Registration rules": explizit beim Start, Duplikat ist ein Startfehler). Die Composition Root (`labonair-shell`) ruft nur die Registrierungsfunktionen der Besitzer auf.

Verworfene Varianten: (a) eine Kind-Liste pro Paket ("Language + Server in einem Paket"): macht Zustimmung und Registry-Bereiche unscharf; Server hängen stattdessen per Sprach-Id an Sprachen (Teil 3). (b) Themes zu Lua-Extensions machen: Daten brauchen keine VM, Vorschau und CI-Validierung gehen nur statisch. (c) Nutzer-Themes aus dem Theme-Editor in Extensions verschieben: der Editor schreibt dorthin, ein zweiter Besitzer entstünde.

## Sicherheitsregeln

1. Ein Paket wird nie ausgeführt oder dessen Code geladen, solange sein Status nicht `Enabled` ist.
2. Daten-Pakete ohne Zustimmungsposten (`Consent::none`) werden beim Fund sofort `Enabled` (ein JSON-Theme kann nichts tun). Pakete mit Zustimmungsposten stehen bis zur ausdrücklichen Zustimmung auf `NeedsConsent`.
3. Pfade im Manifest sind relativ zum Paketordner, ohne `..`, ohne absolute Pfade, ohne Symlinks, die aus dem Paketordner zeigen. Der Leser öffnet sie nur über `read_package_file(root, rel)` (kanonisiert, prüft Präfix, Obergrenze 8 MiB je Datei, 64 MiB je Paket, 2000 Dateien).
4. Ändert sich nach der Zustimmung die Zustimmungsliste (Hash der sortierten `Consent`-Posten: SHA-256 über das kanonische JSON der sortierten Posten, gespeichert als `v1:<hex>`), wird die Extension `NeedsConsent` und deaktiviert, bis erneut zugestimmt wird.
5. `state.json` ist Nutzerzustand: nie aus einem Paket oder Projekt lesbar oder schreibbar. Geschrieben mit `0600`, atomar (temp + rename).
6. Extension-Namen und Beschreibungen sind Fremdtext: im UI ohne Markup gerendert, Steuerzeichen entfernt, Länge begrenzt (name 64, description 280 Zeichen).
7. Safe-Mode (`--safe-mode`, `LABONAIR_NO_EXTENSIONS=1`): nur Built-ins werden geladen.
8. Fehlermeldungen nennen den Paketpfad und den Grund, nie Dateiinhalte.

## Datenmodell

```rust
// labonair-extensions-core
pub struct ExtensionId(String);          // ^[a-z][a-z0-9-]{1,63}$ , validiert im Konstruktor (FromStr)
pub struct Version(semver::Version);

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum KindSpec {
    Theme       { themes: Vec<RelPath> },                 // ThemeFamilyContent-JSON, Format: crates/theme/src/registry.rs
    IconTheme   { icon_themes: Vec<RelPath> },            // IconThemeContent-JSON, Format: crates/theme/src/icon_theme.rs
    Keymap      { keymaps: Vec<KeymapRef> },              // JSONC im Format der Nutzer-keymap.json
    Snippets    { snippets: Vec<SnippetFileRef> },        // { language: LanguageId, path: RelPath }
    Language    { languages: Vec<RelPath>, grammars: BTreeMap<String, GrammarSpec> },  // Teil 3
    LanguageServer { language_servers: Vec<ServerSpec> }, // Teil 3
    Code        { main: RelPath, api: u32, permissions: Vec<Permission>, activation: Vec<Activation>,
                  commands: Vec<CommandSpec>, config: Vec<ConfigField> },               // Teil 2
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,                 // 1
    pub id: ExtensionId,
    pub name: String,                        // 1..=64
    pub version: Version,
    pub description: String,                 // 1..=280
    pub authors: Vec<String>,                // 1..=8
    pub license: String,                     // SPDX-Ausdruck, nur Text
    pub repository: Option<Url>,             // https
    pub min_app_version: Option<Version>,    // gegen Workspace-Version (Cargo.toml version.workspace)
    pub platforms: Option<Vec<Platform>>,    // macos | linux ; None = alle
    pub readme: Option<RelPath>,             // Standard "README.md", sonst keine
    pub icon: Option<RelPath>,               // PNG <= 128 KiB, <= 256x256
    pub tags: Vec<String>,                   // 0..=8, je 1..=24 Zeichen, [a-z0-9-]
    pub kind: KindSpec,                      // zweistufig geparst (siehe unten)
}

pub enum Source { Builtin, Local, Registry { version: Version, sha256: String } }

pub enum Status {
    Enabled,
    Disabled(DisabledBy),                    // siehe DisabledBy
    NeedsConsent,
    Incompatible(String),                    // min_app_version, platform, api
    Rejected(String),                        // Manifest ungültig, Id-Konflikt, Pfadfehler
}

pub enum DisabledBy { User, Violation { permission: String, api: String }, Failures, Blocked { reason: String } }

pub struct Consent(Vec<ConsentItem>);        // abgeleitet: Code -> permissions, LanguageServer -> Exec/Download, sonst leer
pub enum ConsentItem { Permission(Permission), RunsProgram(String), Downloads(Url) }

// <data_dir>/extensions/state.json  (versioniert, ADR 0014: eingefrorene Fixture; Version 1 enthält ALLE Felder der Teile 1 bis 4)
pub struct StateFile {
    pub version: u32,                                  // 1
    pub migrations: Vec<String>,                       // z. B. "init-lua-v1" (Teil 2)
    pub registry: RegistryState,                       // { consent: bool, last_generated_at: Option<String>, last_update_notice: Option<String> } (Teil 4)
    pub extensions: BTreeMap<ExtensionId, StoredState>,
}
pub struct StoredState {
    pub enabled: bool,
    pub disabled: Option<DisabledBy>,                  // Grund typisiert
    pub consent: Option<StoredConsent>,                // { hash: String, items: Vec<ConsentItem>, granted_by: User | Migration }; die Menge ist gespeichert, nicht nur der Hash
    pub source: StoredSource,                          // Builtin | Local | Registry { version, sha256, installed_at }
    pub notified_hash: Option<String>,                 // letzter gemeldeter Consent-Hash (V7: eine Notification je Id und Hash)
}
```

**Parsing zweistufig** (serde erlaubt `deny_unknown_fields` nicht zusammen mit `flatten`): Stufe 1 liest `kind` aus dem rohen JSON-Objekt, Stufe 2 deserialisiert das Objekt in eine Struct je Art (`ThemeManifest`, `CodeManifest`, ... jeweils `#[serde(deny_unknown_fields, rename_all = "camelCase")]`, mit gemeinsamen Kopffeldern als `#[serde(flatten)]`-freier Wiederholung über ein Makro). Ein Tippfehler im Manifest ist ein Fehler, kein stilles Ignorieren; Tests belegen camelCase-Namen (`iconThemes`, `languageServers`, `minAppVersion`) und die Ablehnung unbekannter Felder. `Permission`, `GrammarSpec`, `ServerSpec`, `CommandSpec`, `ConfigField`, `Activation` definieren Teile 2 und 3; in Teil 1 reichen für `Code` und `Language*` Platzhalter-Typen, die Parsing und Hashing erlauben (siehe EXT-1), und der Host liefert diese Arten noch an keinen Konsumenten.

## Verhalten

**V1 Scan beim Start.** Der Host liest in einem Hintergrund-Task zuerst die eingebetteten Built-in-Pakete, dann jeden Unterordner von `<config_dir>/extensions/` (Dateien und Ordner mit führendem Punkt werden übersprungen). Fehlt das Verzeichnis, wird es mit `0700` angelegt. Je Ordner: `extension.json` lesen (max 256 KiB), parsen, validieren (Tabelle "Validierung"), Status bestimmen:
1. Parse- oder Validierungsfehler: `Rejected(grund)`.
2. `min_app_version` höher als die App oder Plattform nicht gelistet: `Incompatible`.
3. `state.json` kennt die Id nicht: bei `Consent::none` wird sie `Enabled` und gespeichert (`source: Local`), sonst `NeedsConsent`.
4. `enabled == false`: `Disabled(User)` (bzw. gespeicherter Grund).
5. Zustimmungs-Hash passt nicht zum aktuellen Manifest: `NeedsConsent`.
6. sonst `Enabled`.

**V2 Verteilung.** Nach dem Scan ruft der Host je Art den registrierten Konsumenten mit dem Snapshot aller `Enabled`-Pakete dieser Art. Ein Konsumentenfehler wird zum Statuswechsel dieses Pakets (`Rejected` mit Grund) und einer Notification, die anderen Pakete bleiben.

**V3 Live-Reload.** Ein Datei-Watch auf `<config_dir>/extensions/` (rekursiv, entprellt 300 ms; Muster: `crates/settings/src/watch.rs`) löst einen neuen Scan aus. Ein Reload ist transaktional: erst vollständiger neuer Snapshot, dann Verteilung. Die Auswahl im Tab bleibt über den Reload erhalten.

**V4 Validierungsregeln (Manifest).**

| Feld | Regel |
|---|---|
| `schemaVersion` | genau 1, sonst `Incompatible("schema N not supported")` |
| `id` | Regex, gleich Ordnername, nicht reserviert (`labonair`, `user`, `ext`, `builtin`) |
| `version` | gültiges SemVer |
| `name`, `description`, `authors`, `license` | nicht leer, Längen, keine Steuerzeichen |
| `repository` | `https` |
| Pfadfelder | Sicherheitsregel 3, Datei muss existieren und die Größengrenze einhalten |
| `themes`/`iconThemes`/... | mindestens ein Eintrag; Inhalt wird vom Besitzer geprüft (EXT-3 nutzt `ThemeFamilyContent::validate`), Fehler im Inhalt eines Eintrags lehnen **nur diesen Eintrag** ab (wie `RejectedTheme`), das Paket bleibt `Enabled` und zeigt die Ablehnungen in der Detailansicht |
| unbekannte Felder | `Rejected` |
| `Rejected` vs. `Incompatible` | `Rejected` = das Paket ist fehlerhaft (Autor kann es beheben: Parse-, Pfad-, Id-Fehler, unbekannte Felder). `Incompatible` = das Paket ist gültig, passt aber nicht zu dieser App (`schemaVersion`, `minAppVersion`, Plattform, `api`) |
| Id-Präfix `labonair-` | nur für Built-ins; ein Ordner oder Registry-Paket mit diesem Präfix wird `Rejected` |
| `license` | SPDX-Ausdruck als Text (`MIT`, `MIT OR Apache-2.0`); der Client prüft nur Länge und Zeichen, die Registry-CI die Allowlist |

**V5 Extensions-Tab (Zustand "Installed").** Aufbau (neue Oberfläche, `labonair-ui-kit`-Komponenten, kein lokaler Stil):

```
+-------------------------------------------------------------------------------+
| Extensions            [ Installed ] [ Marketplace ]            [Open folder] [⟳]|
| [ Search installed…                      ]  Kind: [All v]  Status: [All v]      |
|-------------------------------------+-----------------------------------------|
| ▸ Built-in (14)                     |  Nord                         v1.2.0     |
| ▾ Installed (3)                     |  Theme · by Name · MIT · Local           |
|   ● Nord          Theme      Local  |  Arctic color theme with two variants.   |
|   ● Gruvbox       Theme      Local  |                                          |
|   ◌ Tools         Code  Needs consent|  [ Disable ] [ Uninstall ]              |
|                                      |  ── Permissions ─────────────────────   |
|                                      |  none                                    |
|                                      |  ── README ──────────────────────────   |
|                                      |  (Text)                                  |
+-------------------------------------------------------------------------------+
```

- Listenzeile: Statuspunkt (aktiv ●, deaktiviert ○, Zustimmung nötig ◌, Fehler !), Name, Art, Quelle (Built-in, Local, Registry).
- Detailseite: Name, Version, Autor, Lizenz, Quelle, Beschreibung, Status mit Grund, Berechtigungen (Teil 2 liefert die Rendering-Daten, hier ist die Liste leer oder "none"), abgelehnte Einträge, README (siehe unten), Aktionen.
- Aktionen: `Enable`/`Disable` (Built-in: nur Disable/Enable, kein Uninstall; Ausnahmen in V9), `Uninstall` (Local/Registry; fragt über `confirm_dialog` aus ADR 0016 "Uninstall <name>? Its files in <path> are deleted."), `Reveal in Finder` (öffnet den Paketordner), `Open folder` (Kopfzeile: Extensions-Ordner).
- README: wird gelesen (max 256 KiB) und angezeigt. Gibt es in `labonair-ui-kit` einen Markdown-Renderer, wird er genutzt; liegt er nur in `crates/editor-ui/src/markdown.rs`, zeigt v1 den README-Text als Klartext (Annahme, im Protokoll vermerken; keine Abhängigkeit `extensions-ui` -> `editor-ui`).
- Im Safe-Mode zeigt der Tab oben "Safe mode: only built-in extensions are loaded" und alle Aktionen `Enable`/`Install` sind deaktiviert.
- Tab "Marketplace" ist in Teil 1 ein Leerzustand: "The Marketplace is not available yet." (Teil 4 füllt ihn; Teil 1 liefert die Hülle.)
- Leerzustand "Installed" ohne eigene Pakete: Text "No extensions installed. Add a folder to <path> or browse the Marketplace." mit Aktion `Open folder`.

**V6 Aktivieren und Deaktivieren.** Aktion setzt `enabled`, speichert `state.json`, stößt V2 an. Für Pakete mit `NeedsConsent` ersetzt "Enable" den Dialog: **Zustimmungsdialog** (`confirm_dialog_floating`-Muster aus ADR 0016, ui-kit): Titel "Allow <name> to…?", Liste der `ConsentItem`s als Zeilen mit Risikostufe (Teil 2 definiert Texte), Schaltflächen `Allow and Enable` und `Cancel`. Bei `Allow` wird der aktuelle Consent-Hash gespeichert.

**V7 Ordner-Fund ohne Zustimmung.** Taucht beim Scan oder Reload eine neue Extension mit `NeedsConsent` auf, erscheint genau eine Notification pro Id und Hash: "Extension <name> needs your permission" mit Aktion `Review` (öffnet den Tab auf dieser Extension).

**V8 Deinstallieren.** Löscht `<config_dir>/extensions/<id>/` (rekursiv, nur wenn der kanonische Pfad direkt unter dem Extensions-Ordner liegt und kein Symlink ist; ist der Ordner ein Symlink, wird nur der Link entfernt), `<data_dir>/extensions/data/<id>/` nur nach zweiter Frage "Also delete the extension's data?" (Standard: behalten), und den Eintrag in `state.json`.

**V9 Built-in-Pakete.** Eingebettet (kein Ordner auf der Platte), `Source::Builtin`. Nicht deinstallierbar. Deaktivierbar außer dem Theme `labonair` und dem Icon-Theme `labonair` (Standard; sonst gäbe es kein Fallback). Ist ein deaktiviertes Built-in-Theme aktiv ausgewählt, fällt die Auswahl auf das Standard-Theme zurück und eine Notification nennt das.

**V10 Commands (Besitzer: `labonair-extensions`, Namespace `extensions::`).**

| Id | Titel | Argumente | Verhalten |
|---|---|---|---|
| `extensions::Open` | Extensions: Open | `extension?` (Id), `tab?` (`installed`/`marketplace`) | öffnet oder fokussiert den Singleton-Tab |
| `extensions::Enable` / `Disable` | Extensions: Enable… / Disable… | `extension` | wie V6; Automation bei `NeedsConsent` ergibt `denied` (Zustimmung nur über die UI) |
| `extensions::Uninstall` | Extensions: Uninstall… | `extension`, `deleteData?` | `Destructive`, `confirms`; Automation braucht `force` |
| `extensions::Reload` | Extensions: Reload | | Neuer Scan |
| `extensions::OpenFolder` | Extensions: Open Folder | | Finder auf dem Extensions-Ordner |
| `extensions::List` | Extensions: List | | JSON: id, name, kind, version, status, source (ohne Pfade) |

Die Palette bietet `Enable…`/`Disable…`/`Uninstall…` als Untermenü mit den Paketen (Muster: Themen-Untermenü in `crates/theme/src/command_provider.rs`). Einstieg zusätzlich: Eintrag im globalen Titelleistenmenü ("Extensions") und Statusbar? **Nein** (keine neue permanente Chrome, `docs/product.md`).

## Einstellungen

| Ort | Schlüssel | Typ | Standard |
|---|---|---|---|
| keine in Teil 1 | | | |

Teil 4 ergänzt `extensions.checkForUpdates`. Zustand (aktiv, Zustimmung) ist kein Setting (Besitzer: Extensions-Host, `state.json`).

## Einstiege

Palette: `extensions::Open`. Titelleistenmenü: Eintrag "Extensions". Notification-Aktion `Review`. Tastenkürzel: keines in der Standard-Belegung. CLI: `labonair ext list|check <path>` (EXT-1 liefert `check`, `list` über `command.run extensions::List`).

## Berechtigungen, Datenschutz, Leistung

- Kein Netz in Teil 1.
- Scan und Watch dürfen den Start um höchstens 20 ms verzögern (Scan läuft im Hintergrund; Built-in-Verteilung vor dem ersten Fenster, Ordner-Pakete danach). Ziel: 50 installierte Pakete scannen in unter 100 ms (Messung als Test mit synthetischen Paketen, im Protokoll belegen).
- Pro Paket Speicher: nur Manifest und Pfade; Dateiinhalt wird erst vom Besitzer gelesen.
- Der Tab wird nur beim Öffnen gebaut.

## Randfälle (Verhalten festgelegt)

| Fall | Verhalten |
|---|---|
| Ordnername ungleich `id` | `Rejected("folder name must equal id")` |
| Zwei Ordner mit derselben Id (z. B. Symlink) | der erste in Namensreihenfolge gewinnt, der zweite `Rejected` |
| Extension-Id gleich Built-in | Ordner `Rejected` (I1) |
| `extension.json` fehlt | Ordner wird ignoriert und im Tab als `Rejected("missing extension.json")` gezeigt |
| Manifest wird beim Reload ungültig | Status `Rejected`, Beiträge verschwinden, Notification "Extension <id> is invalid: <grund>" mit Aktion `Reveal` |
| Thema enthält Eintrag ohne dark/light Variante | Eintrag abgelehnt (`RejectedTheme`-Muster), Rest bleibt |
| `state.json` unlesbar/korrupt | nichts wird überschrieben; alle Nicht-Built-in-Pakete mit Zustimmungsposten stehen `NeedsConsent`, Daten-Pakete ohne Posten bleiben `Enabled` (laufen aus der Ordnerlage), eine Notification meldet den Fehler einmal |
| Paketordner während des Betriebs gelöscht | Reload entfernt das Paket und seine Beiträge, Zustandseintrag bleibt (Wiederkehr = alter Zustand) |
| Extension ist ein Symlink auf einen Ordner außerhalb | zulässig (Entwicklung); Pfadregeln gelten relativ zum aufgelösten Ordner |
| Aktives Theme einer Extension wird deaktiviert/deinstalliert | Auswahl fällt auf das Standard-Theme zurück (V9-Meldung) |
| Platzbedarf-Grenzen verletzt (Dateigröße, Anzahl) | `Rejected` mit Angabe der Grenze |
| App-Version zu alt für `minAppVersion` | `Incompatible`, in der Liste sichtbar, nie aktiv |
| Tab wird zweimal geöffnet | Singleton: fokussiert den vorhandenen |

## Integration in den Code (verbindlich)

Alle Pfade vor dem Edit mit `grep` prüfen; Neues ist "neu".

- **Neu** `crates/extensions-core`, `crates/extensions`, `crates/extensions-ui` in `Cargo.toml` (`members`, Zeile um 52 der Workspace-Liste) und `scripts/crate-graph.toml`. Abhängigkeiten: `serde`, `serde_json`, `semver` (im Lockfile vorhanden, als Workspace-Dependency eintragen), `thiserror`, `sha2` (im Lockfile), `url` (vorhanden prüfen). `extensions-core` hängt von `labonair-filesystem` nicht ab (Pfade kommen als Parameter).
- **`crates/workspace/src/pane_kind.rs`**: `PaneKind::Extensions` (neu), in `ALL` (Länge 7), `plural_label`, `default_title` = "Extensions", `is_singleton` = true. Muster für Verdrahtung: alle Fundstellen von `Onboarding` in `crates/workspace` und `crates/shell` (`grep -rn Onboarding crates/workspace crates/shell`), der Shell liefert die View. Persistenz: Das Hinzufügen einer Variante muss `workspace.db` (crates/workspace-storage, ADR 0007/0014) alter Stände lesbar lassen; ein eingefrorener Fixture-Test deckt eine Tab-Zeile mit `Extensions` ab. Prüfe, wie `PaneKind` serialisiert wird, bevor du die Variante einfügst.
- **`crates/theme`**: `ThemeRegistry` und `IconThemeRegistry` erhalten eine Quelle je Eintrag (neu: `ThemeSource::{Builtin, User, Extension(ExtensionId)}` in `ThemeMeta`/`IconThemeMeta`); der Theme-Editor in `crates/theme-ui` bearbeitet nur `User` (Extension-Themes: Aktion "Duplicate to edit").
- **`crates/shell`**: Registrierungsaufrufe der Besitzer (Theme, Keymap, Editor, Scripting) in `bootstrap.rs`; **kein** Beitragswissen im Shell. `crates/app/src/main.rs` ruft den Host statt `labonair_scripting_ui::load` (Teil 2).
- **`crates/commands`**: `extensions::`-Descriptoren über `Commands::register` mit `command_ids`-Modul im Besitzer (`crates/extensions/src/command_ids.rs`, neu), `Access`/`Scope::App`; Id-Regex `^[a-z_]+::[A-Z][A-Za-z0-9]*$`.
- **Settings**: keine Änderung in Teil 1.
- **CLI** `crates/cli`: Unterbefehl `ext check <path>` (neu; GPUI-frei über `extensions-core`; Ausgabe: gültig oder Liste der Fehler, Exitcode 0/1; `--json`).
- **Dokumentation**: `docs/extensions.md` (neu, normativ: Paketformat, Zustände, Pfade), `docs/modules.md` (Zeile Extensions in der Fähigkeiten-Matrix), `docs/registries.md` (Abschnitt "Extension registry"; ersetzt den Satz "Downloaded and user-authored theme extensions are deferred ..."), `docs/product.md` (Entscheidung), `docs/security.md` (Abschnitt "Extensions"), `docs/lint-rules.md`, `docs/ideas/power-user-deferred.md` (letzte Zeile löschen), `docs/README.md` (Index).
- **Texte**: UI-Texte Englisch (Repo-Regel), Spec Deutsch.
- **Lint-Regel** in `scripts/lint-repo.py` (neu): `labonair-extensions-core` darf `gpui` nicht importieren (zusätzlich zu `check-crate-deps.sh`, falls dort schon abgedeckt, nicht doppelt).

## Prüfstellen

Vorhandene Muster zuerst: Registry-Tests in `crates/theme/src/registry.rs` (Verzeichnisse, `RejectedTheme`), `crates/scripting/src/tests.rs`, Workspace-Tests mit `TestAppContext` (`crates/editor-ui/src/editor/tests.rs`).

1. Manifest-Validierung (Core, ohne GPUI): gültig, jeder Regelverstoß aus V4, `deny_unknown_fields`, Pfadregeln (`..`, absolut, Symlink hinaus, Größe).
2. Status-Ableitung aus (Manifest, StateFile): alle Zweige von V1 inklusive Hash-Wechsel.
3. Host-Integration: temporäres Extensions-Verzeichnis, Scan, Verteilung an einen Test-Konsumenten, Reload nach Datei-Änderung, Deinstallation.
4. Command-Dispatcher-Test für `extensions::Enable` mit `Actor::Automation` auf einem `NeedsConsent`-Paket (`denied`).
5. Theme-Integration: ein Extension-Theme erscheint in `ThemeStore::list_themes` mit Quelle, ein defektes nicht.
6. Frozen Fixtures (ADR 0014): `state.json` Version 1; `workspace.db`-Zeile mit `Extensions`-Tab.
7. UI-Zustände (`TestAppContext`): Liste, Detail, Zustimmungsdialog, Leerzustand; plus manuelle Sichtprüfung.
8. Leistungstest V (50 Pakete) als `#[test]` mit großzügiger Obergrenze (200 ms), Messwert im Protokoll.

## Arbeitspakete

Reihenfolge = Abhängigkeit.

- [ ] **EXT-0 ADRs und Crate-Gerüst.** ADR 0028 "Extensions: package format, lifecycle and consent" schreiben (Entscheidungen 1 bis 5 und 7, Invarianten I1 bis I6, Sicherheitsregeln 1 bis 8); ADR 0012 und ADR 0015 **noch nicht** ändern (kommt in Teil 2 und 3), aber ADR 0028 verweist nur auf sie. `docs/product.md` nur den Teil zu **lokalen** Extensions (Zeile 54) aktualisieren; die Marketplace-Klauseln (Zeilen 18, 54) fasst ausschließlich REG-0 an; `docs/ideas/power-user-deferred.md` letzte Zeile löschen. Leere Crates mit `//!`, Eintrag in `Cargo.toml` und `scripts/crate-graph.toml`. Erfüllt: Entscheidungen 1 bis 7 (Grundlage). **Fertig, wenn** `scripts/check-crate-deps.sh` grün, `python3 scripts/lint-repo.py` (oder der in `scripts/check.sh` genutzte Aufruf) grün, `cargo check --workspace` grün, ADR 0028 enthält nur Aussagen, die zum Code passen (Crates existieren), und `grep -rn "extensions-system" docs --exclude-dir=specs` findet nichts.
- [ ] **EXT-1 Manifest, Paket-Leser, Zustand (Core).** Typen aus "Datenmodell" in `labonair-extensions-core` (Platzhalter für `Permission`, `GrammarSpec`, `ServerSpec`, `CommandSpec`, `ConfigField`, `Activation` als opake Typen mit Parsing), Validierung V4, Pfadleser (Sicherheitsregel 3), `Consent`-Ableitung (Code: aus `permissions`; Server: aus Descriptor; sonst leer) und Hash, `StateFile` lesen/schreiben (atomar, 0600, versioniert), Statusermittlung V1 als reine Funktion `resolve_status(manifest, state, app_version, platform)`. CLI `ext check`. Erfüllt: V1 (Status), V4, Sicherheitsregeln 3 bis 6, Randfälle zu Manifest und State. **Fertig, wenn** `cargo test -p labonair-extensions-core` die Prüfstellen 1, 2 und 6 (State-Fixture) abdeckt und grün ist; `cargo run -p labonair-cli -- ext check <temp-paket>` gibt für ein gültiges Beispiel Exitcode 0 und für ein Beispiel mit unbekanntem Feld Exitcode 1 mit dem Feldnamen aus.
- [ ] **EXT-2 Extension-Host (GPUI).** `ExtensionHost`-Global: Scan im Hintergrund (V1), Built-in-Quelle (eingebettet über `rust-embed`, Struktur zunächst leer), Watch (V3), Konsumenten-Registrierung und Verteilung (V2), Status-Snapshot für die UI, Commands `extensions::Enable/Disable/Reload/OpenFolder/List/Uninstall` (V6, V8, V10) ohne Tab-Dialoge (Zustimmung per Konsole nicht möglich: Enable bei `NeedsConsent` ergibt `denied`). Safe-Mode (Sicherheitsregel 7) und `LABONAIR_NO_EXTENSIONS`. Shell-Verdrahtung in `bootstrap.rs`. Erfüllt: V1 bis V3, V6 (ohne Dialog), V8, V10, Sicherheitsregel 7, Leistungsziel Scan. **Fertig, wenn** `cargo test -p labonair-extensions` Prüfstellen 3, 4 und 8 grün meldet und `scripts/dev.sh` mit einem Testpaket in einem temporären `HOME`-ähnlichen Verzeichnis (Umgebung nur über die Test-API, nicht über echte Nutzerdaten) im Log `extensions scanned` mit Anzahl zeigt (Protokoll: Ausgabezeile einfügen; ist kein GUI-Lauf möglich, "nicht verifizierbar").
- [ ] **EXT-3 Theme und Icon-Theme als Arten; Built-ins migrieren.** Konsumenten in `crates/theme` registrieren (Besitz bleibt beim Theme-Crate); `ThemeSource` und Extension-Quelle in `ThemeRegistry`/`IconThemeRegistry`/`ThemeMeta`/`IconThemeMeta`; Theme-Editor schreibgeschützt für Extension-Themes plus "Duplicate to edit"; Auswahl-Rückfall (V9). Die gebündelten Themes (`BUNDLED_THEMES`, `assets/themes/**`) und Icon-Themes (`assets/icon_themes/**`) werden Built-in-Pakete (je ein `extension.json` mit Id, z. B. `labonair-theme`, `material-icon-theme`; Ids der Themes im Settings-Bestand bleiben unverändert: **die Theme-Ids, die in `settings.json` stehen, dürfen sich nicht ändern**, Test mit einem Fixture) und `bundled.rs` lädt über den Host-Snapshot; der alte Direktpfad wird gelöscht. Erfüllt: Entscheidung 5 (Themes), Randfälle zu Themes. **Fertig, wenn** `cargo test -p labonair-theme -p labonair-theme-ui -p labonair-extensions` grün ist (inkl. Prüfstelle 5 und einem Test, dass alle vor der Migration verfügbaren Theme-Ids und Icon-Theme-Ids danach identisch in `list_themes()`/`list_icon_themes()` stehen), und im laufenden Fenster die Theme-Palette dieselben Einträge wie vorher zeigt (Sichtprüfung oder "nicht verifizierbar").
- [ ] **EXT-4 Extensions-Tab (Installed).** `PaneKind::Extensions` samt Persistenz-Fixture, `labonair-extensions-ui`: View, Detailseite, Zustimmungsdialog (V5, V6, V7), Marketplace-Hülle, Palette-Untermenü und Menüeintrag, Notification bei neuem Fund. Erfüllt: Entscheidung 4, V5 bis V7, Einstiege. **Fertig, wenn** `cargo test -p labonair-extensions-ui -p labonair-workspace` die UI-Zustände (Prüfstelle 7) und den `PaneKind`-Fixture abdeckt, `scripts/dev.sh` den Tab per Palette `Extensions: Open` öffnet und ein zweites Öffnen denselben Tab fokussiert, ein im Test-Extensions-Ordner abgelegtes Theme-Paket in der Liste erscheint und über `Disable` aus der Theme-Palette verschwindet (Sichtprüfung, sonst "nicht verifizierbar").
- [ ] **EXT-5 Keymap-Art.** Neue Ebene im Keymap-Adapter zwischen Owner-Defaults und Nutzer-Layer (`crates/keymap/src/adapter.rs`, Reihenfolge laut `docs/registries.md` "Keymap registry"); mehrere Keymap-Extensions werden in Namensreihenfolge der Id geschichtet; Quelle `KeybindSource::Extension(id)` (neu) im Keymap-Editor sichtbar und dort nicht editierbar (Muster: Script-Zeilen, `docs/scripting.md`). Erfüllt: Entscheidung 2 (Keymap). **Fertig, wenn** `cargo test -p labonair-keymap -p labonair-keymap-ui` einen Test enthält, in dem ein Extension-Binding ein Owner-Default überschreibt und von einer Nutzer-Zeile überschrieben wird, und `unbind` im Nutzer-Layer ein Extension-Binding entfernt.
- [ ] **EXT-6 Snippets-Art (darf als "entfallen" abgeschlossen werden, siehe unten).** Zuerst lesen: `crates/editor/src/editing/snippet.rs` und `crates/editor/src/completion_context.rs`; bestimme, wie Snippet-Vervollständigungen heute entstehen. Dateiformat: JSON-Objekt `{ "<name>": { "prefix": "fn", "body": ["fn ${1:name}() {", "\t$0", "}"], "description": "…" } }` (VS-Code-Snippet-Format, Syntax der Expansion = die des Editors; nicht unterstützte Platzhalter lehnen den Eintrag ab). Der Editor führt die Einträge der aktiven Sprache als Vervollständigungen mit Art `Snippet` zusammen. **Gibt es in `completion_context.rs` keinen Einstieg für Fremdeinträge, ist dieses Paket "nicht umsetzbar ohne Editor-Umbau": im Protokoll als "entfallen: kein Einstieg" vermerken, die Art `snippets` aus `KindSpec` und Docs streichen und mit dem nächsten Paket fortfahren (kein Umgehen, kein Editor-Umbau).** Erfüllt: Entscheidung 2 (Snippets). **Fertig, wenn** `cargo test -p labonair-editor` einen Test enthält, in dem ein Extension-Snippet für `rust` bei Präfix `fn` unter den Vervollständigungen erscheint und beim Annehmen den Body expandiert, und für `python` nicht erscheint.
- [ ] **EXT-7 Dokumentation und Schutz.** `docs/extensions.md`, `docs/modules.md`, `docs/registries.md`, `docs/security.md`, `docs/lint-rules.md` (Regel: Extensions-Core ohne GPUI; Test `deny_unknown_fields`), Aufräumen aller Texte, die "Downloaded ... theme extensions deferred" behaupten. Erfüllt: Grundsätze. **Fertig, wenn** `scripts/check.sh` vollständig grün ist und `docs/extensions.md` den Namen `init.lua` höchstens im von Teil 2 EXC-8 ergänzten Migrationsabschnitt enthält (in Teil 1 noch gar nicht).

## Abdeckung

| Auftrag, Verhalten, Randfall | Pakete |
|---|---|
| Entscheidung 1 (Ordnerstruktur) | EXT-1, EXT-2 |
| Entscheidung 2 (Arten) | EXT-1, EXT-3, EXT-5, EXT-6 (Code und Sprachen in Teilen 2 und 3) |
| Entscheidung 4 (Tab) | EXT-4 |
| Entscheidung 5 (Built-ins) | EXT-3 |
| Entscheidung 7 (Zustimmungsliste) | EXT-1 (Ableitung), EXT-4 (Dialog) |
| V1 bis V3 | EXT-1, EXT-2 |
| V4 | EXT-1 |
| V5 bis V7 | EXT-4 |
| V8, V9 | EXT-2, EXT-3, EXT-4 |
| V10 | EXT-2, EXT-4 |
| Sicherheitsregeln 1 bis 8 | EXT-1, EXT-2 |
| alle Randfälle | EXT-1, EXT-2, EXT-3 |

## Feature-Parität (bei Umbauten)

Unverändert: alle heute wählbaren Color- und Icon-Themes mit gleichen Ids; Auswahl, Vorschau, Theme-Editor für Nutzer-Themes, `<config_dir>/themes/` samt Live-Reload und Ablehnungs-Notification; Keymap-Verhalten ohne Extensions; Safe-Mode-Verhalten (keine Nutzerskripte; Teil 2).

## Ausführung

- Stand steht in Häkchen, Protokoll und `git log`, so ist ein Lauf wiederaufnehmbar.
- Je Paket: umsetzen, "Fertig, wenn" ausführen, Checks grün, Häkchen, Protokollzeile, Commit `extensions-platform: <ID> <Titel>` auf einem Feature-Branch (nie auf `main`). Kein Push.
- Lücke: konservativste Variante bauen, "Annahme: …" protokollieren.
- Anhalten bei Datenverlust-, Sicherheits- oder Berechtigungsfragen, bei Unumkehrbarem oder nach außen Gerichtetem und wenn die Spec dem Code grundlegend widerspricht.
- Am Ende prüft ein frischer Agent gegen die Spec (PASS/FAIL). Nach zwei FAIL in Folge anhalten.
- Letzte Zeile: `SPEC-DONE extensions-platform` oder `SPEC-BLOCKED <Grund>`.

## Neue Ideen (später)

- Extension-UI: Panels, Pane-Typen, Statusbar-Items, Quick-Pick, Ghost-Text, Dekorationen (braucht dynamische Registries und Owner-Verträge laut ADR 0012 Punkt 12).
- `dependsOn` zwischen Paketen; Extension-Packs (Bündel).
- Workspace-Empfehlungen (`.labonair/extensions.json`) als reine Hinweise, nie automatisch installierend.
- Rendering von README per gemeinsamer ui-kit-Markdown-Komponente.

## Protokoll

| Datum | Paket | Entscheidung oder Annahme | Grund | Beleg | Ergebnis |
|---|---|---|---|---|---|

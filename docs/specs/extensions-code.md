# Spec: Code-Extensions (Lua) und Permission-Layer

Teil 2 von 4. Setzt [extensions-platform.md](extensions-platform.md) bis einschließlich EXT-4 voraus (Paketformat, Host, Zustand, Zustimmungsdialog, Tab). Entscheidungen, Invarianten I1 bis I6, Sicherheitsregeln und "Regeln für den ausführenden Agent" aus Teil 1 gelten unverändert.

## Steckbrief

| | |
|---|---|
| Status | Entwurf |
| Herkunft | Gespräch vom 2026-12-22 (Permission-Layer), ADR 0012, `docs/scripting.md` |
| Abhängigkeiten | Teil 1: EXT-0 bis EXT-4 |
| Berechtigungen | Ändert ADR 0012, `docs/security.md`, Dispatcher-Akteure (ADR 0005). Fasst `~/.config/labonair/init.lua` des Nutzers an (Migration, EXC-7): nur mit der Absicherung aus Verhalten V9 |
| Standardzustand | Eine Code-Extension tut nichts, bis der Nutzer ihren Berechtigungen zugestimmt hat. Bestehende `init.lua`-Nutzer behalten ihr Verhalten durch die Migration |

## Entscheidungen des Nutzers (verbindlich)

1. Code-Extensions sind Lua (Luau) mit einer **großen, gut nutzbaren API** (Ausbau der heutigen `lab.*`-API).
2. Das Manifest listet die **Berechtigungen**, die die Extension haben will. Nur diese Funktionen sind nutzbar. Beim Installieren/Aktivieren sieht der Nutzer die komplette Liste und entscheidet.
3. Versucht eine Extension im Code etwas ohne Berechtigung, wird der Aufruf **blockiert**, die Extension **sofort deaktiviert** und der Nutzer **benachrichtigt**.
4. Beispiele, die der Nutzer nannte: Datenspeicherung (`storage`), neue Sidebars (UI-Berechtigung; die UI-Beiträge selbst kommen später, siehe Nicht-Ziele).
5. Das einzelne `init.lua` entfällt; es wird eine normale Extension des Nutzers.

Annahmen (im Protokoll bestätigen oder ändern): eine eigene Lua-State, ein eigener Thread und ein eigenes Speicherlimit (128 MiB) je Extension; Aktivierung standardmäßig beim Start (`onStartup`), optional lazy per Command; Netzwerkzugriff gibt es in v1 gar nicht (keine `lab.http`); `exec` und Dateizugriff sind immer gescoped.

## Regeln für den ausführenden Agent

Alle aus Teil 1, zusätzlich:
- **Kein Lua-Objekt verlässt seinen Thread, GPUI wartet nie auf Lua** (ADR 0012). Jede Interaktion läuft über die typisierte Host-Bridge (`ScriptHostRequest`, `crates/scripting/src/lib.rs:203`).
- **ADR 0012 wird in EXC-1 umgeschrieben (Reihenfolge der Pakete: siehe README und Teil 1)** (nicht ergänzt): er beschreibt danach den Extension-Worker, nicht `init.lua`. Punkt "This is not an extension sandbox ... must not be reused" wird durch die neue Wahrheit ersetzt (siehe Sicherheitsregeln); keine "Superseded"-Notiz.
- Jede `lab.*`-Funktion hat genau eine Zeile in der **Berechtigungstabelle** `API_PERMISSIONS` (`labonair-extensions-core`). Ein Test iteriert alle im Lua-State registrierten Funktionen und schlägt fehl, wenn eine fehlt (Schutz gegen "neue API ohne Berechtigungsentscheidung"; eintragen in `docs/lint-rules.md`).
- **Pakete teilen:** erkennbar zu große Pakete teilt der Agent in a/b/c (Protokoll). Vorschläge: EXC-1 in ADR und Typen / Worker-Umbau / UI-Adapter; EXC-2 in Spike, Core-Typen und `authorize`, Lua-Bindung und Stubs, Host-Prüfung und CLI; EXC-6 in Storage, Config, Dialog und Notification.
- Ändere keine Teile von `labonair-scripting`, die nicht in "Integration" stehen. Die heutigen Grenzen (2 s Laden, 5 s Event/Timer, 30 s Aktion, drei Fehler, Warteschlange) bleiben, siehe `docs/scripting.md`.
- Echte Nutzerdaten: `~/.config/labonair/init.lua` und `lua/` darf nur der Migrationscode (EXC-7) anfassen, und nur über die Schritte in V9; Tests verwenden temporäre Verzeichnisse.

## Ziel

Aus dem einen `init.lua`-Worker wird eine **Laufzeit für N Extensions**: je Extension eine isolierte Luau-State mit eigenem Thread, eigenen Beiträgen und eigener Berechtigungsmenge. Jede Berührung der Außenwelt läuft durch eine **Berechtigungsmembran** an zwei Stellen: in der Lua-Bindung und erneut im Host. Das Manifest deklariert Commands und Konfigurationsfelder, damit Palette und Einstellungen auch ohne laufenden Code funktionieren.

**Grundsätze.**
- Fähigkeit = Berechtigung = Funktion. Was nicht im Manifest steht, ist nicht erlaubt. Es gibt keine Wildcard für "alles" außer `exec:*`/`fs.*:/**`/`invoke:*`, die als **kritisch** markiert sind.
- Der Host vertraut der Lua-Bindung nicht; er prüft jede Host-Anfrage erneut anhand der Extension-Id.
- Ein Verstoß wird nicht abgefangen: Er ist nicht mit `pcall` überlebbar.
- Berechtigungen sind für Nutzer lesbar (Klartext, Risikostufe) und für die Registry-CI maschinenlesbar.

**Nicht-Ziele.** UI-Beiträge (Sidebar-Panels, Pane-Typen, Statusbar-Items, Quick-Pick/Eingabe, Ghost-Text, Dekorationen, Menüs): Berechtigungsnamen `ui.*` sind reserviert und werden vom Parser abgelehnt (`Rejected("permission not available yet")`), bis ein Folge-Spec die dynamischen Registries und Owner-Verträge schafft (ADR 0012 Punkt 12). Netzwerk (`http`). Native Module. Prozess-Isolation je Extension (Idee). Debugger.

## Ist-Stand (nichts doppelt bauen)

| Pfad | Fakt | Schicksal |
|---|---|---|
| `crates/scripting/src/lib.rs` | 778 Zeilen (daneben `handles.rs`, `lab_api.rs`, `require.rs`, `host_calls.rs`): `ScriptWorker` (`spawn(config_dir)` `:336`), `reload`, `invoke`, `publish_event`, `try_recv_host_request`, `snapshot`; `LUA_MEMORY_LIMIT` = 256 MiB (`:25`), `SCRIPT_API_VERSION` = "1" (`:29`), Lua-API `lab.set/get/bind/unbind/invoke/pane/tab/space/notify/action/on/after/every/exec/fs/json/log/version/platform/has` | Worker je Extension; Memory 128 MiB; Berechtigungsprüfung; `require` im Paketordner |
| `crates/scripting/src/host_calls.rs` | `script_exec_args`, `run_script_process`, `script_command_args`, `script_workspace_list_kind` (Grenzen: argv 1 bis 256, timeout 0.1 bis 25 s, 1 MiB Ausgabe) | bleibt, Zugriff erst nach `authorize` |
| `crates/scripting/src/command_provider.rs` (15 Zeilen) | Hilfsfunktion für Command-Anbieter | prüfen, ggf. aufgehen in `scripting-ui/commands.rs` |
| `crates/scripting-ui/src/{lib,runtime,reload,client,host_pump,event_pump,commands}.rs` | `ScriptSink`, `load(safe_mode)` (`runtime.rs:20`), Reload per Datei-Watch, Host-Pump (`workspace.list`, `command.invoke`, `process.exec`), Event-Pump, `sync_script_commands` (`user::`-Commands, `Scope::App`, `Access::Execute`, Ergebnis `{queued: true}`) | wird zum Extension-Runtime-Adapter; Namespace `ext_<id>::` |
| `crates/app/src/main.rs:34,79,152,180` | Start (`load`), `install`, `report_initial_error` (`:152`), `start_host_pump` | durch `ExtensionHost` ersetzt |
| `crates/shell/src/shell.rs:69` `ShellScriptSink` (`impl ScriptSink` `:71`) | wendet Settings-Layer und Bindings an, Notification bei Fehlern, Datei-Watch | wird pro Extension aufgerufen, Quelle trägt die Extension-Id |
| `crates/commands-core/src/invocation.rs:27` `enum Actor { User, Automation }` | Lua läuft heute als `Automation` | `Actor::Extension(ExtensionRef)` neu (`ExtensionRef` = kleiner `Arc<str>`-Newtype in `labonair-commands-core`, damit `commands-core` nicht von `extensions-core` abhängt); SSH-Sperre wie Automation |
| ADR 0012 Punkte 1 bis 17 | Entscheidungen zum `init.lua`-Worker | umschreiben (EXC-1) |
| `docs/scripting.md`, `docs/security.md` (Abschnitt "User scripting") | Beschreiben `init.lua`, `LABONAIR_INIT`, `--safe-mode` | neu schreiben (EXC-8) |
| `docs/automation.md` Event-Katalog (`:101`) | öffentliche Ereignisse (`app.*`, `config.*`, `terminal.*`, `tab.*`, `pane.*`, `workspace.*`, `theme.changed`, `space.switched`) | Grundlage der `events`-Berechtigung (Gruppen = Teil vor dem ersten Punkt) |

## Architektur

- **`labonair-scripting`** bleibt die Luau-Laufzeit (kein GPUI, keine Abhängigkeit auf Shell/Workspace/Settings UI). Neu: `ScriptWorker::spawn(ExtensionRuntimeSpec)` mit `ExtensionRuntimeSpec { id, dir, main, data_dir, api, permissions: PermissionSet, config: Value }`. Es hängt von `labonair-extensions-core` ab (Typen `ExtensionId`, `Permission`, `PermissionSet`, `authorize`).
- **`labonair-scripting-ui`** wird der GPUI-Adapter für **alle** Worker: eine `ExtensionRuntime`-Verwaltung (Map Id -> Worker), eine gemeinsame Host-Pump, die jede `ScriptHostRequest` mit `origin = ext:<id>` entgegennimmt.
- **`labonair-extensions`** (Teil 1) entscheidet, welche Extensions laufen (Status `Enabled`, Art `Code`) und startet/stoppt sie über `ExtensionRuntime`. Es kennt Berechtigungen als Daten, nicht Lua.
- **Berechtigungsmembran** (`authorize`, reine Funktion in `labonair-extensions-core`): `authorize(&PermissionSet, &Request) -> Result<(), Violation>`. `Request` ist das typisierte Abbild eines API-Aufrufs (`Request::Exec { argv0 }`, `Request::FsRead { path }`, `Request::Invoke { command }`, ...). Wird **zweimal** aufgerufen: (1) in der Lua-Bindung jeder `lab.*`-Funktion vor der Host-Anfrage, (2) im Host beim Empfang. Die Lua-Bindung stubbt **jede** Funktion immer ein (nicht erlaubte Funktionen fehlen nicht), damit ein Aufruf als Verstoß erkennbar ist und nicht als `attempt to call a nil value`.
- **Verstoß-Weg (verbindlich, kein Thread-Kill):** Bindung oder Host melden `Violation { extension, permission, api }`. Der Worker setzt ein Flag `violated`, der VM-Interrupt (`set_interrupt`) bricht danach jede weitere Ausführung mit einem nicht fangbaren Fehler ab (auch `pcall` hilft nicht, weil der Interrupt wiederholt feuert), alle weiteren Host-Anfragen werden abgelehnt. `ExtensionHost` setzt `Status::Disabled(Violation)`, speichert den Grund in `state.json`, stoppt den Worker, entfernt die Beiträge, und es erscheint **eine** Notification (Text in V6).
- **Beiträge je Extension:** Aktionen (`ext_<id mit _>::<Name>`), Events, Timer, Settings-Werte, Key-Bindings. Mehrere Extensions werden pro Besitzer geschichtet (siehe V8). Commands werden mit `replace_runtime`/`remove_source` je Quelle (`ext:<id>`) verwaltet.
- **Verworfene Varianten:** ein Worker für alle Extensions (ein Fehler oder Hänger trifft alle; ADR 0012 verlangt Trennung); Berechtigungen nur im Host (kein Schutz gegen Fehler im Host-Handler) oder nur in Lua (ein Bug in der Bindung hebelt alles aus); Funktionen bei fehlender Berechtigung weglassen (Verstoß wäre nicht von Tippfehlern unterscheidbar).

## Sicherheitsregeln

1. Eine Extension erreicht die Außenwelt ausschließlich über `lab.*`. Die Luau-Bibliotheken bleiben die sicheren Standardbibliotheken (kein `io`, `os`, `debug`, `package`, keine nativen Module).
2. **`require`** löst nur Dateien **im Paketordner der Extension** auf (kanonisiert, Präfixprüfung, keine Symlinks hinaus); `<config_dir>/lua/` und `<config_dir>/` sind keine Quellen mehr.
3. Projekt-Dateien werden nie ausgeführt (unverändert).
4. Jede Host-Anfrage trägt `origin = ext:<id>`; ein Host-Handler akzeptiert nur Ids bekannter, laufender Extensions und ruft `authorize` mit der gespeicherten, **zum Zeitpunkt der Zustimmung gültigen** Berechtigungsmenge (nicht dem aktuellen Manifest).
5. **Dispatcher:** Aufrufe über `lab.invoke` laufen mit `Actor::Extension(id)`. Der Dispatcher wendet die SSH-Sperre (`block_agent_access`) wie bei `Automation` an (`HostAccess`-Snapshot je Aufruf, Verweigerung bei unlesbarem Snapshot). Befehle ohne Argumente für Credentials bleiben so wie in `docs/security.md` beschrieben; keine Extension erhält Tokens, Passwörter, Resume-Argumente.
6. `confirmation_required` und `force` gelten wie bei Automation; `force = true` aus Lua wird **ignoriert**, es sei denn die Extension hat die Berechtigung `invoke.force` (Risiko: kritisch).
7. `exec` führt nie Shell-Quelltext aus (argv-only, unverändert), und das Programm muss durch `exec:<programm>` freigegeben sein. `argv[0]` wird als Basename verglichen, wenn die Berechtigung ein Basename ist; ist sie ein absoluter Pfad, muss `argv[0]` genau dieser kanonische Pfad sein. Ausgeführt wird, was die Login-Shell-`PATH`-Suche (wie ADR 0015 Punkt 3, außerhalb von Projektordnern) ergibt, nicht ein relativer Pfad.
8. Dateizugriff: Pfade werden kanonisiert (Symlinks aufgelöst) und gegen die Scopes der Berechtigung geprüft; der eigene Datenordner `<data_dir>/extensions/data/<id>/` ist **nur** über `lab.storage` erreichbar, nicht über `lab.fs`.
9. Geheimnisse: Es gibt keine API, die Credentials, SSH-Passwörter, Passphrasen, Tokens oder die Zwischenablage liefert. Terminal-Inhalt (`terminal.read`) ist als **hoch** eingestuft, weil er Geheimnisse enthalten kann.
10. Event-Nutzlasten bleiben, was `labonair-automation-core` freigibt (keine Resume-Argumente, keine Command-Texte).
11. Speicherlimit 128 MiB, Interrupt-Budgets wie bisher; zusätzlich Obergrenze **8 gleichzeitige Host-Anfragen** je Extension und **64 registrierte Aktionen**, **64 Event-Handler**, **16 Timer**. Überschreitung ist **kein Verstoß**: der Aufruf liefert `nil, "limit exceeded: <name>"` (je Grenze ein Test).
12. Ein Verstoß deaktiviert die Extension **dauerhaft** (bis zur Nutzeraktion "Enable" nach erneuter Zustimmung). Wiederholte Fehler (nicht Verstöße) deaktivieren nur den Callback (heutiges Verhalten, drei Fehler).

## Datenmodell

```rust
// labonair-extensions-core
pub enum Permission {
    Notify, Commands, Keybindings, Timers, Storage,
    Settings   { keys: Vec<KeyPattern> },                 // "terminal.*", "editor.tabSize"
    Events     { groups: Vec<EventGroup> },               // "terminal", "tab", "*" 
    WorkspaceRead, WorkspaceControl,
    TerminalRead, TerminalWrite,
    Invoke     { commands: Vec<CommandPattern>, force: bool },   // "tab::*", "pane::Zoom"
    Exec       { programs: Vec<Program> },                // Basename oder absoluter Pfad, "*" = kritisch
    FsRead     { scopes: Vec<PathScope> },                // "~/src/**", absolut
    FsWrite    { scopes: Vec<PathScope> },
}
// Manifest-Schreibweise (Strings): "notify", "commands", "keybindings", "timers", "storage",
// "settings:terminal.*", "events:terminal", "workspace.read", "workspace.control",
// "terminal.read", "terminal.write", "invoke:tab::*", "invoke.force", "exec:git", "fs.read:~/src/**", "fs.write:~/notes/**"
pub struct PermissionSet(Vec<Permission>);
pub enum Risk { Low, Medium, High, Critical }

pub enum Request {                       // abgebildet von jedem lab.*-Aufruf
    Notify, RegisterAction, Bind, Unbind, SetSetting { key }, GetSetting, SubscribeEvent { name },
    Timer, StorageRead, StorageWrite, WorkspaceList, WorkspaceControl,
    PaneCapture, PaneSend, Invoke { command, force }, Exec { argv0 },
    FsRead { path }, FsWrite { path }, FsList { path }, Exists { path },
}
pub struct Violation { pub extension: ExtensionId, pub permission: String, pub api: &'static str }

pub fn authorize(set: &PermissionSet, request: &Request) -> Result<(), Violation>;
pub trait CommandRiskLookup { fn highest_access(&self, pattern: &CommandPattern) -> Option<Access>; }   // Trait im Core, Implementierung in `labonair-commands`
pub fn risk_of(permission: &Permission, commands: &dyn CommandRiskLookup) -> Risk;
pub fn consent_risk(item: &ConsentItem, commands: &dyn CommandRiskLookup) -> Risk;   // RunsProgram = High, Downloads = Medium, Permission(p) = risk_of(p)

pub struct CommandSpec { pub id: LocalCommandId, pub title: String, pub category: String,
                         pub args: BTreeMap<String, String> /* "string?" Syntax wie lab.action */, pub keywords: Vec<String> }
pub enum Activation { OnStartup, OnCommand }       // Standard [OnStartup]
pub struct ConfigField { pub key: String, pub title: String, pub description: String, pub kind: ConfigKind, pub default: Value }
pub enum ConfigKind { Bool, String, Integer { min: i64, max: i64 }, Number { min: f64, max: f64 }, Enum { options: Vec<String> } }
```

Berechtigungstabelle (`API_PERMISSIONS`; Quelle der Wahrheit für Doku, Dialog und Test):

| Lua-API | Request | Berechtigung | Risiko |
|---|---|---|---|
| `lab.log.*`, `lab.json.*`, `lab.version`, `lab.platform`, `lab.has`, `lab.extension`, `lab.config.get` | – | keine | – |
| `lab.notify` | `Notify` | `notify` | niedrig |
| `lab.action` (Name muss im Manifest `commands` stehen) | `RegisterAction` | `commands` | niedrig |
| `lab.after`, `lab.every` | `Timer` | `timers` | niedrig |
| `lab.storage.get/set/delete/keys` | `StorageRead`/`StorageWrite` | `storage` | niedrig (Grenzen V7) |
| `lab.on(event)` | `SubscribeEvent` | `events:<gruppe>` | niedrig; `events:*` mittel |
| `lab.get` | `GetSetting` | `settings:<muster>` | mittel |
| `lab.set` | `SetSetting` | `settings:<muster>` | mittel |
| `lab.bind`, `lab.unbind` | `Bind`/`Unbind` | `keybindings` | mittel |
| `lab.pane.list/current`, `lab.tab.list`, `lab.space.list` und Eigenschaften | `WorkspaceList` | `workspace.read` | niedrig |
| `pane:focus/close/zoom`, `tab:focus/close/rename`, `lab.tab.new` | `WorkspaceControl` | `workspace.control` | mittel |
| `pane:capture` | `PaneCapture` | `terminal.read` | hoch |
| `pane:send`, `pane:send_key` | `PaneSend` | `terminal.write` | kritisch (führt Eingaben aus, auch in SSH) |
| `lab.invoke` | `Invoke` | `invoke:<muster>` | je nach Treffer: höchste `Access`-Stufe der passenden Commands (Execute -> hoch, Destructive -> kritisch, sonst mittel); `invoke:*` kritisch |
| `lab.exec` | `Exec` | `exec:<programm>` | hoch; `exec:*` kritisch |
| `lab.fs.read/list/exists` | `FsRead` | `fs.read:<scope>` | mittel; Scope außerhalb `$HOME`-Projekte oder `/**` hoch |
| `lab.fs.write` | `FsWrite` | `fs.write:<scope>` | hoch |

`invoke` und andere Berechtigungen **überlappen** bewusst nicht: `pane::SendText` über `lab.invoke` verlangt `invoke:pane::SendText` **und** wird vom Dispatcher als Terminal-Eingabe klassifiziert; der Risikowert dort ist kritisch (`risk_of` schaut die `Access`-Stufe und `Scope::Terminal`-Kennzeichnung im Descriptor nach). Der Struktur-Test iteriert die Funktionen der Tabelle `API_PERMISSIONS` und prüft sie gegen den registrierten `lab`-State **einschließlich der Methoden der Handle-Typen** (`pane`, `tab`, `space`) über deren Metatabellen. Ein weiterer Test schützt: ein Command mit `Scope::Terminal` und `Access::Execute` kann nie unter `Medium` eingestuft werden.

## Verhalten

**V1 Manifest einer Code-Extension.**

```json
{
  "schemaVersion": 1,
  "id": "git-helper",
  "name": "Git Helper",
  "version": "0.3.0",
  "description": "Shows quick git actions.",
  "authors": ["Name"],
  "license": "MIT",
  "kind": "code",
  "main": "init.lua",
  "api": 1,
  "activation": ["onStartup"],
  "permissions": ["commands", "notify", "exec:git", "workspace.read", "events:terminal"],
  "commands": [
    { "id": "Status", "title": "Git: Quick Status", "category": "Git", "args": { "path": "string?" }, "keywords": ["status"] }
  ],
  "config": [
    { "key": "timeoutSeconds", "title": "Timeout", "description": "Seconds before git is stopped.", "kind": { "type": "integer", "min": 1, "max": 25 }, "default": 5 }
  ]
}
```

Validierung zusätzlich zu Teil 1 V4: `main` existiert und endet auf `.lua` oder `.luau`; `api` gleich `SCRIPT_API_VERSION` (heute 1; sonst `Incompatible("api N")`); Berechtigungen müssen parsen (unbekannte oder `ui.*`: `Rejected`); `commands[].id` passt `^[A-Z][A-Za-z0-9]*$` und ist je Extension eindeutig; `config[].key` passt `^[a-z][A-Za-z0-9]*$`, Standard passt zum Typ; höchstens 64 Commands, 64 Felder.

**V2 Aktivierung.** `onStartup`: Der Worker startet beim Host-Start (nach Scan, im Hintergrund). `onCommand`: Der Worker startet beim ersten Aufruf eines deklarierten Commands; der Aufruf wartet bis zu 2 s auf das Laden (Ladebudget) und läuft dann. Mit `onCommand` allein sind `lab.on`, `lab.every` und `lab.after` nur während der Lebensdauer des Workers aktiv, die Extension bleibt bis zum Beenden der App oder zum Deaktivieren geladen. Eine Extension mit beiden Einträgen startet beim Start.

**V3 Commands.** Die Palette zeigt die deklarierten Commands **vor** der Aktivierung (aus dem Manifest). Id im Registry: `ext_<id>::<Name>`, wobei `-` in der Id zu `_` wird (`git-helper` -> `ext_git_helper::Status`; da Ids kein `_` enthalten, ist die Abbildung eindeutig). Descriptor: `Scope::App`, `Access::Execute`, Ergebnis `{queued: true}` (wie `user::` heute). `lab.action{ name = "Status", run = function(ctx, args) ... end }` bindet den Handler; ein `name`, der nicht im Manifest steht, ist ein Ladefehler ("action `X` is not declared in the manifest"). Ein deklarierter Command ohne Handler nach dem Laden meldet beim Aufruf `unavailable("handler not registered")`.

**V4 API-Überblick (Lua).** Unverändert aus `docs/scripting.md` (jetzt mit Berechtigungsprüfung) plus Neuerungen:
- `lab.extension` = `{ id, version, dir, data_dir }` (Strings, schreibgeschützt).
- `lab.storage.get(key)`, `lab.storage.set(key, value)`, `lab.storage.delete(key)`, `lab.storage.keys()`; Werte sind JSON-kompatibel (Tabellen ohne Zyklen).
- `lab.config.get(key)` liefert den vom Nutzer gesetzten Wert oder den Standard des Manifests.
- `lab.has(name)` meldet zusätzlich `storage`, `config`, `extension`.
- Entfernt: `LABONAIR_INIT` und `LABONAIR_NO_INIT` (ersetzt durch `LABONAIR_NO_EXTENSIONS`); `require` auf `<config_dir>`; die `user::`-Namensraum-Registrierung (Namen jetzt lokal).

**V5 Zustimmungsdialog (Erweiterung von Teil 1 V6).** Liste je Berechtigung als Zeile: Risiko-Marke (`LOW`/`MEDIUM`/`HIGH`/`CRITICAL`) und Klartext, sortiert nach Risiko absteigend. Texte (Englisch):
- `notify`: "Show notifications"
- `commands`: "Add commands to the command palette"
- `timers`: "Run code on a timer in the background"
- `storage`: "Store data on this computer (own folder only)"
- `events:terminal`: "See when terminals change title, folder, run commands or ring the bell"
- `settings:terminal.*`: "Read and override settings matching `terminal.*`"
- `keybindings`: "Add or remove keyboard shortcuts"
- `workspace.read`: "See your spaces, tabs and panes (titles and folders)"
- `workspace.control`: "Focus, close, rename and open tabs and panes"
- `terminal.read`: "Read the text shown in your terminals (may contain secrets)"
- `terminal.write`: "Type into your terminals, including SSH sessions"
- `invoke:<muster>`: "Run these app commands: <muster> (<n> commands)"
- `exec:<programm>`: "Run the program `<programm>` with any arguments"
- `exec:*`: "Run ANY program on your computer"
- `fs.read:<scope>` / `fs.write:<scope>`: "Read / Write files in `<scope>`"
Unter der Liste: "Extensions run with your user rights. Only allow what you trust." Mit `CRITICAL`-Zeile ist die Schaltfläche `Allow and Enable` erst nach Setzen eines Häkchens "I understand" aktiv.

**V6 Verstoß.** Auslöser: Aufruf ohne passende Berechtigung (auch außerhalb des Scopes, z. B. `exec` mit nicht freigegebenem Programm, `fs.read` außerhalb der Scopes, `lab.on` mit nicht freigegebener Gruppe, `lab.set` auf nicht freigegebenen Schlüssel, `lab.action` mit Berechtigung `commands` fehlend). Ablauf: Aufruf wird **nicht** ausgeführt; Worker bricht ab; Status `Disabled(Violation)`; Beiträge verschwinden; Notification (Art Problem/Warning): Titel `Extension "<name>" was disabled`, Text `It tried to use "<permission>" (<api>) without permission.`, Aktionen `Review` (öffnet Tab auf der Extension) und `Open folder`. Pro Extension höchstens eine Notification pro Verstoß-Ereignis. Im Tab: Status "Disabled — permission violation" mit derselben Beschreibung; `Enable` erneut nur über den Zustimmungsdialog, der den Verstoß oben nennt (die Extension kann die Berechtigung nachtragen, wenn der Nutzer ein geändertes Manifest bestätigt).

**V7 Speicher (`lab.storage`).** Ablage `<data_dir>/extensions/data/<id>/storage.json` (0600, atomar). Grenzen: Schlüssel 1..=128 Zeichen, Wert höchstens 256 KiB serialisiert, höchstens 1000 Schlüssel, Gesamtgröße 4 MiB; Überschreitung ergibt `nil, "storage limit exceeded"`. Die Schreibvorgänge laufen im Host (Hintergrund), nie auf dem Vordergrundthread. Deinstallation fragt gemäß Teil 1 V8, ob Daten gelöscht werden.

**V8 Beiträge mehrerer Extensions.** Reihenfolge: aufsteigend nach Id, `user-init` zuletzt (höchste Priorität; Sonderregel über `ExtensionId::is_user_init()`, das Teil 1 `ExtensionId` bereitstellt).
- Settings: `SettingsLayer::Script` wird aus allen Beiträgen in dieser Reihenfolge gemischt (spätere gewinnen). Schlüssel, die laut Settings-Definition "nur Nutzer" sind (z. B. `general.controlSocket`), werden mit einer Warnung übersprungen (prüfe die vorhandene Behandlung in `Script`-Layer-Code; falls Script-Werte sie heute durchlassen, ist das ein Befund: im Protokoll melden und blockieren). Die Settings-Seite zeigt statt "init.lua line N" die Quelle "Extension <name>".
- Keymap: **Eine** Quelle für Extension-Bindings: `KeybindSource::Extension(id)` (Teil 1 EXT-5); `KeybindSource::Script` wird in EXC-5 gelöscht und alle Verwendungen darauf umgestellt. Gesamtreihenfolge niedrig nach hoch: ausgeliefert, Owner-Defaults, Keymap-Extensions (Id-Reihenfolge), Code-Extensions (Id-Reihenfolge, `user-init` zuletzt), Nutzer-`keymap.json`. Anzeige im Keymap-Editor "Extension <name>", nicht editierbar.
- Events und Timer sind je Worker getrennt.

**V9 Migration von `init.lua`.** Beim ersten Start mit der neuen Version, wenn `<config_dir>/init.lua` existiert und `<config_dir>/extensions/user-init/` nicht:
1. Erzeuge `extensions/user-init/`, schreibe `extension.json` (`id: "user-init"`, `name: "My init.lua"`, `version: "1.0.0"`, `description: "Your personal script, migrated from init.lua."`, `authors: ["You"]`, `license: "Unlicense"`, `kind: "code"`, `main: "init.lua"`, `api: 1`, `activation: ["onStartup"]`, `permissions` = die **vollständige Liste** der heutigen Fähigkeiten: `notify, commands, timers, storage, keybindings, settings:*, events:*, workspace.read, workspace.control, terminal.read, terminal.write, invoke:*, invoke.force, exec:*, fs.read:/**, fs.write:/**`, `commands: []`), da `init.lua` bisher voll vertrauenswürdig war.
2. Ein bisher in `init.lua` per `lab.action{ name = "user::X" }` registrierter Command muss deklariert sein. Weil `init.lua` dynamisch ist, gilt für `user-init` (nur diese Id) eine **Ausnahme**: Aktionen müssen nicht im Manifest stehen; sie werden beim Laden als `ext_user_init::<Name>` registriert, wobei ein Präfix `user::` aus dem Namen entfernt wird. Das ist dokumentierte Sonderregel in `docs/extensions.md`, im Code als `ExtensionId::is_user_init()`.
3. Zuerst legt der Code `init.lua.pre-extensions.bak` neben dem Original an (Kopie, bleibt liegen, wird nie gelöscht). Dann baut er das komplette Paket (Manifest, `init.lua` kopiert, `lua/` kopiert) in einem Staging-Ordner `<config_dir>/extensions/.user-init.staging`, prüft es mit dem Manifest-Parser und macht **einen** Rename auf `extensions/user-init/`; erst danach werden `init.lua` und `lua/` am alten Ort gelöscht (Löschen ist der letzte Schritt). Scheitert ein Schritt vor dem Rename, wird der Staging-Ordner gelöscht und nichts verändert und die Notification "Could not migrate init.lua: <grund>" erscheint; `init.lua` bleibt unberührt und wird **nicht** ausgeführt (kein Rückfallpfad).
4. `user-init` hat `Source::Local`, ist mit der abgeleiteten Zustimmung als erteilt gespeichert (Migrationsprotokoll in `state.json`: `granted_by: "migration"`), Status `Enabled`.
5. Ein Hinweis erscheint einmal: "Your init.lua is now the extension "My init.lua" (Extensions tab)."
6. Alte Verweise auf `user::`-Command-Ids in `keymap.json` des Nutzers: werden beim Laden als unbekannte Commands diagnostiziert (bestehendes Verhalten); die Migration schreibt `keymap.json` **nicht** um. Der Hinweis aus Schritt 5 nennt die Namensänderung.

`require("lua.x")`-Pfade bleiben gültig (der Paketordner enthält `lua/`; Test). Die Hinweis-Notification wird einmal gezeigt (`notified_hash`-Muster, Marker `init-lua-v1` in `migrations`). Der Migrationscode läuft höchstens einmal (Zustandsfeld `migrations: ["init-lua-v1"]` in `state.json`) und nur, wenn `ExtensionHost` im Nicht-Safe-Mode läuft.

**V10 Konfiguration je Extension.** Detailseite zeigt unter "Settings" je `config`-Feld ein Control (Schalter, Textfeld, Zahlenfeld mit Grenzen, Auswahl). Werte liegen in `<data_dir>/extensions/data/<id>/config.json`; die Änderung wird dem Worker per Nachricht mitgeteilt (`lab.config.on_change(fn)` nicht in v1; stattdessen Lua liest bei Bedarf `lab.config.get`). Ungültige Werte werden vom UI verhindert und beim Laden auf den Standard zurückgesetzt.

**V11 Laufzeit-Transparenz.** Detailseite zeigt "Last run: <ms>", Fehlerzähler und die letzte Fehlermeldung (gekürzt auf 300 Zeichen, ohne Event-Nutzlast) je Extension.

**V12 Safe-Mode.** Wie Teil 1; zusätzlich zeigt der Tab "Safe mode: extensions are not loaded" und deaktiviert die Aktionen `Enable`.

## Einstellungen

| Ort | Schlüssel | Typ | Standard |
|---|---|---|---|
| keine neuen | | | |

(Entfernt: Umgebungsvariable `LABONAIR_INIT`; die Dokumentation zu `LABONAIR_NO_INIT` wird durch `LABONAIR_NO_EXTENSIONS` ersetzt.)

## Einstiege

Palette: deklarierte Commands (`ext_<id>::…`) und `extensions::*` (Teil 1). Tab: Detailseite. CLI: `labonair do ext_git_helper::Status` (über `command.run`). `labonair ext check` erkennt Code-Manifeste und gibt die Berechtigungsliste mit Risiko aus (EXC-2).

## Berechtigungen, Datenschutz, Leistung

- Start: Eine `onStartup`-Extension verzögert das Fenster nie (Ladung im Worker; Ziel: Worker-Start unter 30 ms, Messung im Protokoll).
- Speicher je Worker begrenzt (128 MiB), Threads nur für aktivierte Code-Extensions.
- Berechtigungsprüfung je Aufruf unter 5 µs (reiner Vergleich; kein Test als Schwelle, nur Benchmark im Protokoll).
- Keine Telemetrie; Verstoß-Meldungen bleiben lokal.

## Randfälle (Verhalten festgelegt)

| Fall | Verhalten |
|---|---|
| Verstoß in einem `pcall` | Aufruf bricht ab, Worker bricht ab (nicht fangbar), Extension wird deaktiviert |
| Verstoß während eines laufenden Timers | Timer-Callback wird abgebrochen, alle Timer gelöscht |
| Zwei Extensions registrieren dasselbe Binding | spätere (V8-Reihenfolge) gewinnt; der Keymap-Editor zeigt beide Quellen |
| Extension ändert nach Zustimmung ihr Manifest (neue Berechtigung) | Status `NeedsConsent`; der alte Berechtigungsstand gilt nicht weiter, der Worker wird gestoppt |
| Extension wird während eines laufenden Aktions-Callbacks deaktiviert | Callback wird abgebrochen (Interrupt), Beiträge entfernt, Host-Anfragen der Extension ergeben `Err("extension disabled")` |
| `lab.invoke` auf Command einer anderen Extension | erlaubt, wenn `invoke:ext_…` passt |
| `lab.exec` auf Programm ohne `PATH`-Treffer | `nil, "program not found"` (kein Verstoß) |
| `lab.fs` Pfad existiert nicht | `nil, error` (kein Verstoß, wenn im Scope) |
| `main` fehlt oder Syntaxfehler | Fehler-Notification mit Aktion `Open file`, Status bleibt `Enabled` mit Fehlermerker, vorheriger Zustand bleibt (transaktional wie heute) |
| Manifest deklariert Command, `lab.action` fehlt | Aufruf ergibt `unavailable` |
| Mehr als 8 gleichzeitige Host-Anfragen | weitere ergeben `Err("too many pending requests")` |
| `onCommand`-Extension wird aktiviert und Laden dauert über 2 s | Aufruf ergibt Fehler "extension did not start in time"; das Laden wird abgebrochen und der Fehler wie ein Ladefehler behandelt |
| `user-init` ohne `commands` im Manifest | Sonderregel V9.2 |
| Migration, `extensions/user-init` existiert schon | Migration wird übersprungen, `init.lua` bleibt unangetastet (kein Doppelstart) |

## Integration in den Code (verbindlich)

- **`crates/extensions-core`**: `Permission`, `PermissionSet`, `Request`, `Violation`, `authorize`, `risk_of`, `API_PERMISSIONS`, Parser für die Schreibweise `kind:argument`, Ersetzung der Platzhalter-Typen aus Teil 1 EXT-1. Dateien: `permission.rs`, `authorize.rs`, `code_manifest.rs`.
- **`crates/scripting/src/lib.rs`** (aufteilen, wenn dabei sinnvoll: `lua_api.rs`, `worker.rs`, `permissions_bridge.rs`; die Datei ist bereits aufgeteilt (`handles.rs`, `lab_api.rs`, `require.rs`); weitere Aufteilung nur soweit nötig): `ScriptWorker::spawn(ExtensionRuntimeSpec)`; `LUA_MEMORY_LIMIT` = 128 MiB; `require` im Paketordner; `lab.extension`, `lab.storage.*`, `lab.config.get`; jeder `lab.*` ruft `authorize` über eine Hilfsfunktion; VM-Interrupt prüft `violated`; `ScriptHostRequest.origin` = `ext:<id>`; `ScriptHostRequest` erhält `extension: ExtensionId`.
- **`crates/scripting/src/host_calls.rs`**: unverändert in der Logik; `authorize` vor `run_script_process`, `script_command_args`.
- **`crates/scripting-ui`**: `runtime.rs` statt `load(safe_mode)` die Funktion `start(spec)`; `reload.rs` pro Extension (Datei-Watch auf Paketordner; die Watch-API `ScriptSink::watch` bekommt die Extension-Id); `host_pump.rs` ersetzt die Prüfung `request.origin != "lua"` durch Auflösung der Extension-Id und `authorize`; `commands.rs` registriert `ext_<id>::` aus dem Manifest (V3), `sync_script_commands` benutzt `register_runtime`/`replace_runtime` mit Quelle `ext:<id>`; `lib.rs` verliert `load(safe_mode)`, `report_initial_error`, die Globals für genau einen Worker.
- **`crates/commands-core/src/invocation.rs`**: `Actor::Extension(ExtensionId)`; Dispatcher in `crates/commands` behandelt die Variante wie `Automation` für die SSH-Sperre und das `force`-Verhalten (Sicherheitsregel 6). Alle `match` auf `Actor` (`grep -rn "Actor::" crates`) werden angepasst; kein `_ =>`-Fallthrough, der die neue Variante stillschweigend wie `User` behandelt. ADR 0005 (Akteure) anpassen.
- **`crates/shell/src/shell.rs`** (`ShellScriptSink`) und Settings/Keymap-Anbindung: Quelle je Extension; `SettingsLayer::Script` wird aus der gemischten Menge gefüllt (V8); `KeybindSource::Script` bekommt die Id.
- **`crates/app/src/main.rs`**: Skript-Start entfernen, `ExtensionHost` startet Worker (Teil 1 EXT-2 hat die Hook-Stelle).
- **`crates/extensions`**: `CodeConsumer` (neuer Konsument der Art `Code`) ruft `ExtensionRuntime`; Verstoß-Weg; Migrationscode `migrate_init_lua` (V9) mit eingefrorenen Test-Fixtures.
- **`crates/extensions-ui`**: Zustimmungsdialog-Texte (V5), Konfigurations-Controls (V10), Laufzeit-Transparenz (V11).
- **CLI**: `labonair ext check` gibt für Code-Extensions die Berechtigungsliste samt Risiko aus.
- **Docs**: `docs/scripting.md` (API-Referenz, jetzt "Lua API of extensions"), `docs/extensions.md` (Code-Abschnitt), `docs/security.md` (Abschnitt "User scripting" ersetzen durch "Code extensions"), ADR 0012 (umgeschrieben), ADR 0005, `docs/automation.md` (Verweis `lab.invoke` -> `Actor::Extension`), `docs/lint-rules.md` (Test `every_lab_function_has_a_permission_row`).
- **Typdefinition für Autoren**: `docs/extensions/lab.d.luau` (neu, aus der API-Tabelle; keine Prüfung durch das Gate, aber ein Test prüft, dass jede Funktion der Tabelle darin vorkommt).

## Algorithmen im Detail

**Berechtigungsabgleich.**
- `events:<gruppe>`: Gruppe = Ereignisname bis zum ersten Punkt (`terminal.bell` -> `terminal`); `*` passt alle.
- `settings:<muster>` und `invoke:<muster>`: `*` am Ende steht für beliebig viele Zeichen (`terminal.*`, `tab::*`); ohne `*` exakter Vergleich; Muster, die nur aus `*` bestehen, sind kritisch (`settings:*` mittel-hoch, `invoke:*` kritisch).
- `exec:<programm>`: Basename (kein `/`) oder absoluter Pfad. Vergleich siehe Sicherheitsregel 7; `*` passt jedes Programm.
- Pfad-Scopes (`PathScope`): absolut oder mit `~/`; endet auf `/**` (Verzeichnis samt allem darunter) oder ist ein exakter Pfad. Prüfung: Pfad kanonisieren (bei Schreiben: kanonisierter Elternordner + Dateiname), danach Präfixvergleich auf Komponenten (nicht auf Strings, damit `/home/a` nicht `/home/ab` freigibt). Nicht existierende Pfade werden über den nächsten existierenden Vorfahren geprüft.

**Verstoß-Abbruch.** `violated` ist ein `AtomicBool` je Worker. Der Interrupt-Callback (`mlua::Lua::set_interrupt`) gibt bei gesetztem Flag `VmState::Yield` nicht, sondern einen Fehler zurück; da Luau Interrupts an jeder Funktionsgrenze und Schleifenkante auslöst, kehrt der Fehler auch aus `pcall` zurück. Der Interrupt feuert bei Luau an Funktionsaufrufen und Schleifenkanten; ein `pcall` kann einen Fehler daraus nur einmal fangen, der nächste Sicherheitspunkt löst ihn erneut aus, und jeder `lab.*`-Aufruf scheitert wegen des Flags. Ein Skript kann nach einem Verstoß also nichts mehr bewirken. **Spike zuerst (erster Schritt von EXC-2):** Test, in dem eine Extension den Verstoß in `pcall` fängt und danach weiterläuft; belegt der Test, dass sie weder weiter Host-Aufrufe absetzen noch länger als 50 ms weiterlaufen kann, gilt dieser Weg. Sonst wird der Worker über seinen Kanal abgekoppelt (State wird nicht mehr bedient, Host ignoriert alle seine Anfragen, Thread endet beim nächsten Interrupt oder bei App-Ende). Im Protokoll festhalten, welcher Weg gilt.

## Prüfstellen

Vorhandene Muster: `crates/scripting/src/tests.rs` (Worker-Tests mit temporärem Verzeichnis), `crates/scripting/src/host_calls.rs` Tests, `crates/scripting-ui/src/tests.rs`, Dispatcher-Tests (`labonair_commands::dispatch` mit `Actor::Automation`, Muster in `docs/specs/universal-commands.md`).

1. `authorize` tabellengetrieben: je Berechtigungsart erlaubt/verweigert, Scopes, Muster, Pfad-Komponentenvergleich (`/home/a` vs `/home/ab`), Symlink-Ausbruch.
2. Struktur-Test: jede im Lua-State registrierte `lab.*`-Funktion hat eine `API_PERMISSIONS`-Zeile (und umgekehrt keine tote Zeile).
3. Worker-Test je Verstoßart: Extension ohne Berechtigung ruft `lab.exec`, `lab.fs.read`, `lab.pane.current():send`, `lab.set`, `lab.on`, `lab.notify` -> Worker meldet Verstoß, weitere Aufrufe scheitern, `pcall` rettet nicht.
4. Host-Test: Host-Anfrage mit gefälschter Id oder mit Methode außerhalb der Berechtigungsmenge wird vom Host abgelehnt, selbst wenn die Lua-Bindung sie durchgelassen hätte (Bindung im Test umgangen).
5. Dispatcher: `Actor::Extension` mit gesperrtem SSH-Host -> `denied`; freier Host -> Erfolg; `force` ohne `invoke.force` -> `confirmation_required`.
6. Mehrere Extensions: Reihenfolge von Settings- und Keymap-Schichten (V8), eine Extension crasht, die andere läuft weiter.
7. Aktivierung: `onCommand` startet lazy, Zeitüberschreitung.
8. Speicher: Grenzen aus V7.
9. Migration (eingefrorene Fixtures, ADR 0014): `init.lua` + `lua/` -> `user-init`, Backup vorhanden, zweiter Lauf ändert nichts, Fehlerpfad lässt alles unberührt.
10. Zustimmungs-UI (`TestAppContext`): Sortierung nach Risiko, Häkchen bei kritisch, Verstoß-Anzeige.
11. Alle bisherigen Tests aus `crates/scripting/src/tests.rs` und `crates/scripting-ui/src/tests.rs` laufen weiter (auf die neue Spawn-API portiert, nicht gelöscht, nicht abgeschwächt).

## Arbeitspakete

- [ ] **EXC-1 Worker je Extension.** ADR 0012 umschreiben (Entscheidungen: Worker je Extension, Host-Bridge mit Extension-Id, `require` im Paketordner, Limits, Verstoß-Abbruch, Migration), `ExtensionRuntimeSpec`, `ScriptWorker::spawn(spec)`, `ExtensionRuntime` in `scripting-ui` (Map Id -> Worker, gemeinsame Host-Pump mit `origin = ext:<id>`), `CodeConsumer` im Host, Speicherlimit 128 MiB, Aufteilung der Datei nur soweit nötig. `init.lua`-Ladepfad und `LABONAIR_INIT` **noch nicht** löschen (EXC-7), aber `main.rs` startet nur noch über den Host, wenn `user-init` migriert ist. Erfüllt: Entscheidung 1, Sicherheitsregeln 1 bis 4, 11. **Fertig, wenn** `cargo test -p labonair-scripting -p labonair-scripting-ui -p labonair-extensions` grün ist, ein Test zwei Code-Extensions parallel laufen lässt (jede mit eigenem `lab.log`-Ereignis und eigener Aktion) und ein Test belegt, dass `require("x")` nur im Paketordner auflöst (Ausbruchsversuch `../x` scheitert).
- [ ] **EXC-2 Berechtigungen (Core) und Membran.** Typen, Parser, `authorize`, `risk_of`, `API_PERMISSIONS`, Struktur-Test, `ext check` mit Berechtigungsliste; Lua-Bindung ruft `authorize`, Stubs für alle Funktionen, Verstoß-Weg inklusive Nicht-Fangbarkeit (Annahme in "Algorithmen" prüfen und Ergebnis protokollieren), Host prüft erneut. Erfüllt: Entscheidungen 2 und 3, Sicherheitsregeln 7 bis 10, 12, V6 (ohne UI), Randfälle zu Verstößen. **Fertig, wenn** `cargo test -p labonair-extensions-core -p labonair-scripting` Prüfstellen 1 bis 4 grün meldet und `cargo run -p labonair-cli -- ext check <temp-code-paket>` die Berechtigungen mit Risiko ausgibt (Zeile für `exec:*` enthält `CRITICAL`).
- [ ] **EXC-3 Dispatcher-Akteur.** `Actor::Extension(ExtensionId)`; SSH-Sperre und `force`-Regel; alle `match` angepasst; ADR 0005 angepasst. Erfüllt: Sicherheitsregeln 5 und 6. **Fertig, wenn** `cargo test -p labonair-commands -p labonair-commands-core -p labonair-scripting-ui` Prüfstelle 5 (drei Fälle) grün meldet und eine neue `scripts/lint-repo.py`-Regel (in `docs/lint-rules.md` eingetragen) jedes `_ =>` in einem `match` über `Actor` beanstandet (Test der Regel mit einem Beispiel, das sie auslöst).
- [ ] **EXC-4 Manifest-Commands und Aktivierung.** `code_manifest.rs` (V1 Validierung), `ext_<id>::`-Registrierung vor der Aktivierung, lazy Aktivierung (V2), `lab.action` gegen Manifest (V3), `lab.extension`. Erfüllt: V1 bis V3. **Fertig, wenn** `cargo test -p labonair-extensions-core -p labonair-scripting-ui` Prüfstelle 7 und einen Test enthält, in dem `labonair`-Command `ext_demo_pack::Hello` (Extension `demo-pack`, `onCommand`) vor der Aktivierung in `Commands` steht und nach dem Aufruf den Handler ausführt.
- [ ] **EXC-5 Beiträge mehrerer Extensions.** Settings-Layer-Mischung, Keymap-Quelle mit Id, Anzeige "Extension <name>" in Settings und Keymap-Editor, Sperre nutzer-only Schlüssel (V8). Erfüllt: V8. **Fertig, wenn** `cargo test -p labonair-settings -p labonair-keymap -p labonair-keymap-ui -p labonair-scripting-ui` einen Test enthält, in dem zwei Extensions denselben Schlüssel setzen (spätere gewinnt) und `user-init` zuletzt gewinnt, sowie einen, in dem ein nutzer-only Schlüssel verworfen wird.
- [ ] **EXC-6 Speicher, Konfiguration, Transparenz.** `lab.storage.*` mit Grenzen, `lab.config.get`, Config-Controls in der Detailseite, Laufzeit-Anzeige (V7, V10, V11), Zustimmungsdialog-Texte und Verstoß-Notification (V5, V6) in `extensions-ui`/Host. Erfüllt: V5 bis V7, V10, V11, Entscheidung 2 und 3 (Benachrichtigung). **Fertig, wenn** `cargo test -p labonair-extensions -p labonair-extensions-ui` die Prüfstellen 8 und 10 grün meldet und im laufenden Fenster eine Test-Extension, die ohne Berechtigung `lab.exec` aufruft, deaktiviert wird und die Notification "Extension "<name>" was disabled" erscheint (Sichtprüfung, sonst "nicht verifizierbar").
- [ ] **EXC-7 Migration und Löschen des alten Pfads.** `migrate_init_lua` (V9) mit Fixtures; danach **löschen**: `LABONAIR_INIT`, Laden von `<config_dir>/init.lua` und `lua/`, `ScriptRuntime`-Einzelglobals, `report_initial_error` im alten Sinn, Texte "init.lua" in UI und Docs (außer im Migrationshinweis). Erfüllt: Entscheidung 5, V9, Randfälle zur Migration. **Fertig, wenn** `cargo test -p labonair-extensions` Prüfstelle 9 grün meldet, `grep -rn "LABONAIR_INIT\|LABONAIR_NO_INIT\|load(safe_mode)" crates docs --exclude-dir=specs` keinen Treffer außer in Fixture-Tests und dem Migrationshinweis liefert und `scripts/check.sh` grün ist.
- [ ] **EXC-8 Dokumentation.** `docs/scripting.md` (API mit Berechtigungsspalte), `docs/extensions.md` Code-Abschnitt, `docs/security.md`, `docs/lint-rules.md`, `docs/extensions/lab.d.luau`, ADR-Zitate prüfen. Erfüllt: Grundsätze. **Fertig, wenn** `scripts/check.sh` grün ist und der Test "jede Funktion der API-Tabelle steht in `lab.d.luau`" besteht.

## Abdeckung

| Auftrag, Verhalten, Randfall | Pakete |
|---|---|
| Entscheidung 1 (große API) | EXC-4, EXC-6 |
| Entscheidung 2 (Berechtigungsliste) | EXC-2, EXC-6 |
| Entscheidung 3 (Block, Deaktivieren, Meldung) | EXC-2, EXC-6 |
| Entscheidung 5 (`init.lua` entfällt) | EXC-7 |
| V1, V2, V3 | EXC-4 |
| V4 | EXC-4, EXC-6 |
| V5, V6 | EXC-6 |
| V7, V10, V11 | EXC-6 |
| V8 | EXC-5 |
| V9 | EXC-7 |
| V12 | EXC-1, EXC-6 |
| Sicherheitsregeln 1 bis 4, 11 | EXC-1 |
| Sicherheitsregeln 5, 6 | EXC-3 |
| Sicherheitsregeln 7 bis 10, 12 | EXC-2 |
| Randfälle | EXC-2 bis EXC-7 (je Zeile in den Tests der genannten Pakete) |

## Feature-Parität (bei Umbauten)

Das heutige `init.lua`-Verhalten bleibt für den migrierten Nutzer sichtbar gleich: `lab.set`, `lab.bind`, `lab.unbind`, `lab.invoke`, `lab.pane/tab/space`, `lab.notify`, `lab.action` (jetzt `ext_user_init::<Name>`), `lab.on`, `lab.after`, `lab.every`, `lab.exec`, `lab.fs`, `lab.json`, `lab.log`; Budgets (2 s, 5 s, 30 s), drei-Fehler-Regel, transaktionaler Reload, Warteschlange; Auto-Reload bei Dateiänderung; "Open init.lua"-Palettenbefehl wird zu "Extensions: Open Folder" (der Befehl `ext_labonair::OpenInitLua` (`crates/scripting/src/command_provider.rs:8`) entfällt; Bestandsprüfung `grep -rn "OpenInitLua\|OPEN_INIT_LUA" crates`). Der Review prüft jede Zeile.

## Ausführung

- Stand steht in Häkchen, Protokoll und `git log`, so ist ein Lauf wiederaufnehmbar.
- Je Paket: umsetzen, "Fertig, wenn" ausführen, Checks grün, Häkchen, Protokollzeile, Commit `extensions-code: <ID> <Titel>`. Kein Push.
- Lücke: konservativste Variante bauen, "Annahme: …" protokollieren.
- Anhalten bei Datenverlust-, Sicherheits- oder Berechtigungsfragen, bei Unumkehrbarem oder nach außen Gerichtetem und wenn die Spec dem Code grundlegend widerspricht.
- Am Ende prüft ein frischer Agent gegen die Spec (PASS/FAIL). Nach zwei FAIL in Folge anhalten.
- Letzte Zeile: `SPEC-DONE extensions-code` oder `SPEC-BLOCKED <Grund>`.

## Neue Ideen (später)

- UI-Beiträge (Spec "extensions-ui"): `ui.statusItem`, `ui.panel`, `ui.pane`, `ui.prompt`, deklarative View-Beschreibung (Elm-Stil) mit ui-kit-Komponenten, Menüs, Ghost-Text, Dekorationen.
- Netzwerk (`http:<host>`), mit Host-Allowlist und Grenzen.
- Prozess-Isolation je Extension (Extension-Host-Prozess wie `labonair-host`), echte Kill-Fähigkeit und Speicherlimit.
- `lab.config.on_change`, Extension-Aktionen mit Rückgabewerten für andere Extensions, Typdefinitionen per `luau-lsp`.
- Berechtigung "nur für dieses Projekt".

## Protokoll

| Datum | Paket | Entscheidung oder Annahme | Grund | Beleg | Ergebnis |
|---|---|---|---|---|---|

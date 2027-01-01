# Spec: Remote-Server, Origin und eine Server-API

Sprache der Spec: Deutsch. Code, Kommentare, Commits, ADRs und Docs: Englisch. Folge-Spec (nicht Teil dieser Spec): `remote-workspace-tools` (Dateien, Editor, Git, Explorer auf dem Server, siehe "Nicht-Ziele").

## Steckbrief

| | |
|---|---|
| Status | freigegeben |
| Herkunft | Planungsgespräch 2026-12-30 (Nutzer-Idee "labonair-server auf Remotes", Rex-Docs als Vorbild), ADR 0005/0006/0007/0008/0011/0012/0014/0018/0020, Specs `universal-commands*` |
| Abhängigkeiten | `universal-commands*` sind im Code (Crates `labonair-commands`, `labonair-commands-core`). Task `server-workspace-remaining` ist offen; RS-7 darf keine neuen direkten Mutationen einführen (siehe Offenes 1) |
| Berechtigungen | Commits auf einem Feature-Branch ohne Rückfrage. Kein Push, kein PR. Der Nutzer hat Änderungen an `scripts/package-macos.sh`, `release.yml` und ADR 0020 ausdrücklich erlaubt, soweit sie nur das Mitliefern der Server-Binaries betreffen (RS-8). **Rückfrage bleibt** für Versionen, Tags und Signing. Kein `open -a Labonair`, `reference/` bleibt read-only |
| Standardzustand | Für Nutzer ohne Remote-Server unverändert, außer: `general.serverLifetime` und `workspace.confirmQuitWithActiveSessions` entfallen (Host ist immer detached) |

## Entscheidungen des Nutzers (verbindlich)

1. **Remote-Server ist eine Erweiterung von SSH, kein Ersatz.** Auf einem SSH-Host kann bei Bedarf ein `labonair`-Server installiert werden. Danach ist der Host zusätzlich ein "Server": Terminals laufen dort in PTYs, die der Server hält. Verbindungsabbrüche beenden Tabs und Panes nicht. SSH und SFTP wie heute bleiben nutzbar.
2. **Derselbe Daemon.** Der Remote-Server ist der Host aus ADR 0006 mit Netz-Transport, kein zweites Konzept. Das Binary der App liefert ihn mit; die Installation versucht zuerst das mitgelieferte Binary.
3. **Origin.** Spaces, Tabs und Panes haben einen Origin: den Server, auf dem sie liegen. Spaces desselben Servers tauschen Tabs und Panes untereinander aus, Spaces verschiedener Server nicht. Remote-Spaces tragen ein kleines Badge mit dem Host-Namen. Der lokale Server ist ein normaler Server.
4. **Direkt statt Cluster.** Die App verbindet sich selbst mit jedem Server. Der lokale Host föderiert nichts und hält keine Verbindung zu Remote-Servern.
5. **Auf dem Server laufen** Terminals, SSH/SFTP-Sitzungen, Transfers, Forwards sowie später Explorer, Editor-Dateizugriff und Git (Folge-Spec).
6. **Frontend/Backend.** Die App ist nur Interface, der Server hält alle Sessions. `general.serverLifetime` und `workspace.confirmQuitWithActiveSessions` werden entfernt: Der Host läuft immer detached, Beenden ist ausdrücklich (`Quit and Stop All Sessions`) oder durch die Leerlauf-Regel (60 s ohne Sessions, Jobs, Clients).
7. **Versionen.** Es gilt das bestehende System: `API_REVISION` gleich = kompatibel, egal welcher Build. Keine Aushandlung, kein N-1.
8. **Eine API.** CLI und Lua sprechen dieselbe API wie die App; nichts wird doppelt geführt. Vorbild Rex: eine benannte Methodenliste mit Schemas (`api list`, `api describe`), IDs bleiben stabil.
9. **Ein Binary.** `labonair-host` und `labonair-cli` werden ein Binary (Unterbefehl `server …` für den Daemon).
10. **Server-Binaries liefert die App selbst mit.** Die App enthält vorgebaute, statisch gelinkte Server-Binaries für Linux (x86-64 und ARM64, musl) und nutzt für macOS ARM64 ihr eigenes Binary. Es gibt keinen Download und keine Abhängigkeit von Release-Assets zur Laufzeit.

## Regeln für den ausführenden Agent

- Lies zuerst `CLAUDE.md`, `.cstack/project.md`, ADR 0005/0006/0007/0008/0011/0012/0014/0018/0020, `docs/host-protocol.md`, `docs/automation.md`, `docs/security.md` und diese Spec. Fakten unter "Ist-Stand" sind am Code geprüft; prüfe jede, auf die du dich verlässt, erneut.
- **ADR vor Code** (RS-0). Nur was heute gilt, keine `Superseded`-Notizen, alle `ADR NNNN`-Zitate im selben Zug korrigieren. Widerspricht der Code einem ADR, anhalten und fragen.
- Ein Paket pro Agent, in Reihenfolge. Der alte Weg wird im Paket gelöscht, das den letzten Aufrufer migriert. Keine Aliase, keine Kompatibilitäts-Shims, keine Fallbacks, die niemand verlangt hat.
- Jede Änderung einer Nachricht, eines Wire-Typs oder seiner Bedeutung erhöht `API_REVISION` und aktualisiert `crates/terminal-host/api-revision.lock` (Lint-Regel R24). Das passiert genau einmal je Paket, nicht je Commit.
- Persistierte Formate (`hosts`-Tabelle): Migration plus eingefrorener Fixture-Test (ADR 0014).
- Kein `unwrap()` für vorhersehbare Fehler. Nie den GPUI-Vordergrund-Thread blockieren. Der Host bleibt GPUI-frei.
- Checks nie abschwächen. Kein `#[allow]` ohne `reason`. Ein durch die Migration ungültiger Test wird portiert, nicht gelöscht.
- Jede neu entdeckte Fehlerklasse bekommt Test oder `scripts/lint-repo.py`-Regel, eingetragen in `docs/lint-rules.md`.
- Keine zwei Cargo-Builds gleichzeitig. Parallele Agents nur lesend.
- Working Tree gehört auch dem Nutzer: `git status` notieren, `git add <Pfade>`, nie `-A`.
- Nach jedem Paket: `cargo fmt --check`, `cargo check --workspace --all-targets`, `cargo clippy -p <Crates> --all-targets -- -D warnings`, gezielte Tests, bei Abhängigkeiten `scripts/check-crate-deps.sh`, immer `python3 scripts/lint-repo.py`. Vor dem Abschluss `scripts/check.sh`.
- Kommentare: Warum, Gegenwart, keine Task-IDs (`RS-n` gehört nur in Commit-Nachrichten).
- UI-Änderungen haben keine automatische Verifikation. Was nur ein Mensch prüfen kann, kommt in `docs/tasks/native-verification.md`; keine visuelle Prüfung behaupten.
- **Binary-Namen.** Das Cargo-Binary heißt weiter `labonair-cli` (das GUI-Binary `labonair` liegt im selben `target/`-Ordner; zwei Binaries gleichen Namens kollidieren). `labonair` in Beispielen und Tabellen meint dieses Binary; im Bundle zeigt `Contents/Resources/bin/labonair` darauf (ADR 0011 Punkt 16), auf Remote-Rechnern heißt die installierte Datei `labonair`. Tests rufen `target/debug/labonair-cli`.
- **Reihenfolge der Clients.** RS-3 und RS-4 nutzen den vorhandenen `HostClient::new(data_dir, …)` und `shared_client` (nur lokal). RS-5 migriert sie auf `Endpoint` und `ServerRegistry`.
- Echte Remote-Rechner sind kein Testziel. Tests laufen gegen den In-Process-SSH-Server (Muster `forwards_e2e` in `crates/ssh-transport`) und gegen lokale Host-Prozesse.

## Ziel

**Problem.** Terminals und Sessions leben heute nur im lokalen Host. Wer auf einem Remote-Rechner arbeitet, hängt an einer SSH-Verbindung: bricht sie ab, sind Shell und Programm weg. Außerdem gibt es drei getrennte API-Wege (Host-Protokoll, App-Control-Socket, Luau-Bridge), und die Automation funktioniert nur bei laufender App und nur lokal.

**Ergebnis.**
1. Ein Host kann zum Server werden: Installation aus der App, Verbindung über SSH, eigene Spaces, Terminals und Sessions auf dem Remote, die Abbrüche überleben.
2. Die App verwaltet mehrere Server gleichzeitig. Spaces zeigen ihren Origin; Tabs wandern nur innerhalb eines Servers.
3. Eine Server-API mit Methodenkatalog. CLI (`-S server`) und Luau nutzen sie; ohne laufende App geht die CLI direkt an den Server.
4. Der Host ist immer detached; die Lifetime-Einstellung entfällt.

**Grundsätze.**
- Ein Besitzer je Fähigkeit: Der Server besitzt Sessions und Workspace-Zustand, die App besitzt UI-Zustand und Hosts-Datenbank.
- Ungültige Zustände nicht darstellbar machen: Ein Space gehört genau zu einem Server, also gibt es keinen Cross-Server-Move, den man verbieten müsste.
- Vertrauensgrenze bleibt der Socket des Benutzers; es gibt keinen TCP-Port und keine eigene Authentifizierung.
- Fail closed: unbekannte Policy, unbekannte Version, unbekannter Server verweigern.

**Nicht-Ziele.**
- Datei-, Editor-, Explorer- und Git-Zugriff über den Server. Die Folge-Spec `remote-workspace-tools` baut darauf auf (Mindestanforderungen unter "Neue Ideen").
- Layout-Schreibzugriffe über die Server-API (`new-tab`, `split`, `focus`, `close`, `zoom`, `rename`). Sie bleiben Commands der App und laufen über deren Control-Socket (siehe Verhalten 12).
- Agent-Forwarding von der App zum Remote-Server.
- Windows als Server. Linux (x86-64, ARM64) und macOS (ARM64) sind Ziele.
- Mehrere Benutzer je Server (Rex: Shared/Login-Server), TCP/Tailscale-Listener, Token-Authentifizierung.
- Editor-Puffer-Kollaboration (ADR 0006, Punkt 12 bleibt).
- Eine Cluster-Topologie mit föderierendem lokalen Host.

## Ist-Stand (nichts doppelt bauen)

Geprüft am Code am 2026-12-30, Branch `main`, Working Tree sauber.

| Pfad | Was dort liegt | Was damit geschieht |
|---|---|---|
| `crates/terminal-host/src/server.rs` (927), `server/{conn,session,ssh_host,outbox}.rs` | Daemon-Bibliothek: Sessions, SSH/SFTP/Transfers/Forwards, Workspace-Intents, `HostPaths::new(data_dir)` (Socket `<data_dir>/host/host.sock`, bei Überlänge `/tmp/labonair-<uid>/host-<hash>.sock`) | Bleibt. Neu: Server-API-Dispatch, Policy-Speicher, `WorkspaceRelease` |
| `crates/terminal-host/src/bin/labonair-host.rs` (206) | Binary `labonair-host` mit `status` | Geht im Binary `labonair` auf (RS-2) |
| `crates/terminal-host/src/client.rs` (1526) | `HostClient::new(data_dir, Hello)`, Verbindung per `UnixStream::connect(&paths.socket)` (`:438`), `rpc`, `workspace_*`, `subscribe_events`, `set_workspace_sink` | Verbindung wird über `Endpoint` abstrahiert (RS-5) |
| `crates/terminal-host/src/link.rs` | `Link` (Absent, Starting, Connected, Incompatible, Unresponsive, Failed), `ensure`/`observe`/`restart`/`stop`, Presence = `flock` auf `host.lock` | Lokal unverändert. Remote hat eigene Presence-Regel (Verhalten 4) |
| `crates/terminal-host/src/spawn.rs` (305) | `shared_client` (prozessweiter Singleton), `HELPER_ENV = LABONAIR_HOST_BIN`, Helper-Kopie mit Hash im Datenverzeichnis, `setsid`-Start | Singleton wird `ServerRegistry` (RS-5). Helper wird das Binary `labonair` (RS-2) |
| `crates/terminal-host/src/protocol.rs` (983), `protocol/ssh.rs` (519) | `protocol.rs`: `Message`, `API_REVISION` = 19, `Hello` (`tied_to_app` `:753`), `HelloAck`. `protocol/ssh.rs`: `RpcCall` (`:236`), `RpcValue` (`:429`). `server.rs:187-197`: `ExitReason::AppClosed` (genutzt in `server.rs:788`, `server/conn.rs:658`) | Erweiterung um `RpcCall::Api`, `RpcCall::SetHostPolicy` (`protocol/ssh.rs`) und `Message::WorkspaceRelease` (`protocol.rs`). `tied_to_app` und `AppClosed` entfallen |
| `crates/terminal-host/api-revision.lock` | Hash der Wire-Quellen (Regel R24) | Wird je Paket mit Revision-Änderung neu geschrieben |
| `crates/workspace/src/server_workspace.rs` (994) | `ServerWorkspace`, hält `HostClient`, Claim/Join/Intents | Wird je Server instanziiert bzw. serverbewusst (RS-7) |
| `crates/workspace/src/{spaces,spaces_state,spaces_ui,space_commands,space_transitions}.rs` | Space-Katalog, Picker, Space-Wechsel, Tab-Move | Katalog wird serverübergreifend (RS-7) |
| `crates/workspace/src/session_lifecycle.rs`, `workspace.rs` (`:1160`, `:1191`), `shell/src/bootstrap.rs` (`:1103`) | Doc-Kommentare zu `serverLifetime`; Quit-Bestätigung über `confirm_quit_with_active_sessions()` | Vereinfacht (RS-1) |
| `crates/settings-content/src/general.rs` | `ServerLifetime` (`TiedToApp`/`Detached`), Feld `server_lifetime` | Gelöscht (RS-1). Weitere Fundstellen (Code): `settings/src/{concrete,concrete_tests}.rs`, `settings-content/assets/settings/default.json`, `settings-content/src/workspace.rs` (`confirm_quit_with_active_sessions`, `:158`, `:222`), `settings-ui/src/{background_host,schema,pages}.rs`, `settings-ui/src/schema/{general_fields,workspace_fields}.rs`, `onboarding/src/steps/sessions.rs`, `ui-kit/src/{ui_kit,preview_tile}.rs` (`ServerLifetimeChoice`, `PreviewKind::ServerLifetime`), `workspace/src/{workspace,server_workspace,session_lifecycle}.rs`, `terminal-host/src/spawn.rs`, `terminal-host/tests/host.rs`, `shell/src/bootstrap.rs`. Docs: `docs/{settings,workspace-model,host-protocol}.md`, `docs/tasks/{native-verification,server-workspace-remaining}.md`, `docs/specs/universal-commands*.md`, ADR 0006/0007/0008 |
| `crates/control/src/lib.rs` (1367) | `ControlServerManager`, Protokoll 1 (JSON-Zeilen, 6 eingebaute Methoden plus `terminal.wait`, das die Shell registriert), Socket `<data_dir>/control/c-<pid>.sock` je App-Prozess, Setting `general.controlSocket` (Standard `off`) | Bleibt der App-Endpoint (Befehle). Wird nicht mehr für Session-Operationen genutzt |
| `crates/shell/src/{composition,bootstrap,control_loop}.rs` | Verdrahtung des Control-Servers; `ControlAction`; Schleife je Anfrage | `terminal.wait`-Pfad und Session-Befehle wandern in die Server-API (RS-4) |
| `crates/terminal/src/control_methods.rs` (171) | `terminal.wait` und Verwandtes auf App-Seite | Delegiert an den API-Client oder wird gelöscht (RS-4) |
| `crates/cli/src/lib.rs` (1946 Zeilen; Crate `labonair-cli` gesamt 2891) | Argumente, Ausgabe; Binary `labonair-cli`; findet App-Socket per `LABONAIR_SOCKET`/`--instance`/Probing; Bundle: `Contents/Resources/bin/labonair -> ../../MacOS/labonair-cli` | Wird das einzige Binary (`labonair`). Spricht den Server-Endpoint (RS-3/4) |
| `crates/scripting-ui/src/host_pump.rs` | Host-Bridge-Operationen `workspace.list`, `command.invoke`, `process.exec` | `workspace.list` und neue Operation `server.call` gehen an den API-Client (RS-4) |
| `crates/commands-core/src/invocation.rs` | `Actor::{User, Automation}`, `ResolvedTarget { space, tab, pane, hosts }` | Wiederverwenden; kein neuer Actor-Typ |
| `crates/persistence/src/lib.rs` | `SCHEMA_VERSION = 1`, Tabelle `hosts` inkl. `block_agent_access`; Fehler bei neuerem Schema | Migration auf Version 2 (RS-6) |
| `crates/hosts/src/lib.rs` (`Host`), `hosts-ui/src/hosts/*`, `hosts-host` (139 Zeilen) | Host-Modell, Formular, Verbindungsprüfung | Zwei neue Felder, Hosts-UI-Aktionen (RS-6, RS-8, RS-9) |
| `crates/ssh-transport` (rund 9000 Zeilen inkl. Tests) | russh-Client, Jump-Routen (`resolve_jump_chain`), `host_auth::resolve_host_auth`, In-Process-Test `forwards_e2e` | Wird für den Exec-Kanal zum Proxy wiederverwendet |
| `scripts/package-macos.sh` (Zeilen 54-55, 59-64, 75-77), `scripts/dev.sh`, `scripts/smoke-test.sh` | Baut `labonair`, `labonair-terminal-host` (Bin `labonair-host`), `labonair-cli` | Baut künftig `labonair` (GUI) und `labonair-cli` mit dem Daemon |
| `docs/adr/0020-release-distribution.md` | Release nur macOS Apple Silicon, minisign gegen `UPDATE_PUBLIC_KEY` | Linux-Server-Artefakte brauchen eine ADR-Änderung (RS-0) und Rückfrage (RS-8) |

**Befunde, die den Entwurf bestimmen.**
- Terminals, Spaces, Tabs, Panes und SSH liegen schon im Host (ADR 0006/0007). Origin ist deshalb "welcher Server hält den Space", kein neues Feld an Tab oder Pane.
- `WorkspaceMoveTab` ist eine einzelne SQLite-Transaktion innerhalb eines Servers (`server/workspace_move_tab.rs`). Ein Move über Server hinweg ist strukturell unmöglich.
- `shared_client` ist ein prozessweiter Singleton für genau ein Datenverzeichnis. Mehrere Server brauchen eine Registry.
- Der Control-Socket und `command.run` landen in der App-Registry (GPUI). CLI und Lua enden dort beide; sie funktionieren nicht ohne App und nicht gegen Remote-Server.
- `block_agent_access` steht in der App-Datenbank (`hosts`) und wird im App-Dispatcher geprüft. Der Server kennt diese Policy nicht.
- Die Versionsregel (`API_REVISION` gleich) und der Handshake (`Hello`/`HelloAck`, alle Felder optional) gelten unverändert für Remote.
- ADR 0020 liefert nur macOS-ARM64-Artefakte. Für Linux gibt es keinen Build im Release (Linux-CI ist informativ).

## Architektur

```text
App (GPUI)                                  Remote-Rechner
 ├─ ServerRegistry ── Endpoint::Local ──▶ Unix-Socket ──▶ labonair server (lokal)
 │        │
 │        └──────── Endpoint::Ssh(host) ─▶ SSH-Exec-Kanal ─▶ `labonair server proxy`
 │                                                         └▶ Unix-Socket ▶ labonair server (remote)
 ├─ App-Endpoint (Control-Socket, Befehle der App)
 CLI `labonair` ─ Server-API (lokal: Socket, `-S`: `ssh … labonair server proxy`)
 Luau (in der App) ─ API-Client (`server.call`) + `command.invoke`
```

**Module und Besitzer.**
- `labonair-terminal-host` bleibt Besitzer von Protokoll, Daemon, Client und Link. Neu in diesem Crate: `endpoint.rs` (Transport-Abstraktion), `api/` (Server-API: Registry, Deskriptoren, Methoden), `policy.rs` (Host-Policy). Der Crate bleibt GPUI-frei.
- `labonair-cli` (Binary `labonair`) besitzt Argument-Parsing, Ausgabe und die Unterbefehle `server run|status|ensure|proxy`. Es hängt jetzt von `labonair-terminal-host` ab (UI-frei, erlaubt nach ADR 0011 Punkt 13: "links no UI crate"; `scripts/crate-graph.toml` wird angepasst). Der Aufwand eines Extrakt-Crates für Wire-Typen entfällt, weil das Binary den Daemon ohnehin enthält.
- `labonair-terminal` besitzt `ServerRegistry` (neu; ersetzt `shared_client`) und `HostControl` je Server.
- `labonair-workspace` besitzt Katalog-Zusammenführung, Origin im Client-Zustand und den Space-Wechsel über Server hinweg.
- `labonair-hosts`/`labonair-hosts-ui` besitzen die zwei neuen Felder und die Aktionen "Install Server", "Update Server", "Connect".
- `labonair-shell` verdrahtet nur.

**Datenfluss.**
1. Verbindung: `Endpoint` liefert einen Byte-Strom (Unix-Socket oder SSH-Exec-Kanal von `labonair server proxy`). Darüber läuft unverändert das Host-Protokoll (Hello, Rpc, Workspace-Nachrichten, Daten-Frames).
2. Der Server kennt seine eigene Identität nicht. `ServerId` ist reine Client-Sicht: `local` oder die `HostId` des SSH-Hosts.
3. Der Space-Katalog je Server kommt per `WorkspaceSpacesChanged`; die App führt sie zu einer Liste mit `(ServerId, SpaceSummary)` zusammen.
4. Die App hält höchstens **eine** Space-Lease insgesamt (Regel dieser Spec, in ADR 0026 festgehalten; ADR 0007 Punkt 4 und 13 bleiben): die des angezeigten Spaces. Verbindungen zu anderen Servern liefern nur den Katalog. Ein Wechsel auf einen Space eines anderen Servers: zuerst `WorkspaceJoin` auf dem neuen Server, bei Erfolg `WorkspaceRelease` auf dem alten, danach Fensterzustand umhängen. Innerhalb eines Servers genügt `WorkspaceJoin` (verschiebt die Lease). Während des kurzen Übergangs hält die Verbindung zum alten Server die alte Lease weiter, damit ein fehlgeschlagener Join nichts verliert.
5. Server-API: Der Client sendet `Rpc { call: Api { method, params } }`; Antwort `RpcOk` mit JSON-Wert oder `RpcErr` mit `WireError { code, message }`. Ereignisse laufen über das vorhandene `SubscribeEvents`/`BusEvent`.

**Invarianten.**
- I1: Ein Space, ein Tab und eine Session gehören genau einem Server. Kein Code bildet Space-IDs verschiedener Server auf dieselbe lokale ID ab: der Schlüssel ist `(ServerId, SpaceId)`.
- I2: Der lokale Host hält keine Verbindung zu Remote-Servern und keine Remote-Credentials.
- I3: Secrets verlassen die App nur im Connect-Request einer SSH-Sitzung und liegen im Host nur im RAM (ADR 0006 Punkt 6). Sie gehen nie in die Server-API-Antworten, Logs oder Snapshots.
- I4: Policy `block_agent_access` wird vom Server für jede API-Methode durchgesetzt, die eine SSH-Sitzung erreicht; ist keine Policy bekannt, wird verweigert.
- I5: Presence eines lokalen Hosts entscheidet `flock` (ADR 0006 Punkt 22). Presence eines Remote-Servers entscheidet der Proxy-Befehl (Verhalten 4).

**Verworfene Varianten.**
- Lokaler Host als Cluster-Knoten, der Remote-Server verbindet: doppelter Hop, Credentials im lokalen Host, bei Hostausfall verlieren Remote-Ansichten die Verbindung.
- `direct-streamlocal@openssh.com`-Kanal direkt auf den Remote-Socket (erster Entwurf des Plans): hängt von `AllowStreamLocalForwarding` des sshd ab, kennt den Socket-Pfad nur nach vorherigem Exec und kann Start, Versionsprüfung und Verbindung nicht atomar erledigen. Der Exec-Proxy tut das und funktioniert gleich für die CLI mit dem System-`ssh`.
- Origin als Feld an jedem Tab und Pane: doppelte Wahrheit; der Server, der den Space hält, ist der Origin.
- TCP/Tailscale-Listener, eigene Auth: neue Angriffsfläche ohne Nutzen gegenüber SSH.
- N-1-Kompatibilität oder Aushandlung: widerspricht ADR 0006 Punkt 16 und dem Nutzerwunsch, die bestehenden Revisionen zu nutzen.
- Extrakt-Crate für Wire-Typen und Client (`labonair-host-api`): unnötig, solange das CLI-Binary den Daemon enthält.

## Sicherheitsregeln

1. **Vertrauensgrenze.** Remote ist der Socket des SSH-Benutzers (`0600`, Verzeichnis `0700`, Peer-uid-Prüfung des Daemons). `server proxy` verbindet nur mit dem Socket desselben Benutzers. Es gibt keinen TCP-Port und keine eigene Authentifizierung. Wer sich per SSH als der Benutzer anmelden kann, kann alles, was der Server kann (wie bei Rex). `docs/security.md` und ADR 0006 Punkt 5 beschreiben das.
2. **Host-Key.** Die SSH-Verbindung zum Remote nutzt die vorhandene Host-Key-Prüfung (`known_hosts`, Prompt-Broker). Eine Installation läuft nie auf einem Host, dessen Schlüssel nicht vertraut ist.
3. **Installation** lädt Artefakte nie vom Remote herunter und holt nichts aus dem Netz. Alle Binaries stammen aus dem Bundle der App, dessen Integrität die App-Signatur und das minisign-geprüfte Update (ADR 0020 Punkt 3) sichern. Nach dem Upload prüft der Remote den SHA-256 (`sha256sum`/`shasum`) gegen den erwarteten Wert, bevor es ausgeführt wird.
4. **Policy.** Siehe Verhalten 10. Die Menge der gesperrten Hosts liegt im Server (`host/policy.json`, Modus `0600`, atomar geschrieben). Unbekannt ⇒ SSH-Sitzungen verweigern (`denied`).
5. **Onward-SSH von einem Remote-Server.** Credentials für Hosts, zu denen der Remote-Server weiterverbindet, gehen aus der App an diesen Server (RAM). Beim ersten Mal je (Server, Ziel-Host) und App-Prozess (nicht persistiert) fragt die App über `confirm_dialog` (ADR 0016) mit dem Text aus Verhalten 14 nach. `auth_sock` wird für Remote-Endpoints nicht gesendet.
6. **Methodenkatalog.** Keine Methode nimmt Passwörter, Passphrasen oder Tokens an oder gibt sie zurück. Keine Methode liefert Zwischenablage-Inhalte oder Resume-Befehlszeilen (ADR 0011 Punkt 11 und Resume-Berichte aus ADR 0013 bleiben privat).
7. **Installationspfade.** Der Remote-Benutzer installiert nur in sein Datenverzeichnis. Kein `sudo`, kein Schreiben in Systemverzeichnisse, kein Ändern von Shell-Startdateien.
8. **Proxy-Eingaben** sind Bytes eines Protokolls mit Rahmenlimit (`MAX_FRAME_LEN` 32 MiB); der Proxy interpretiert nichts außer dem Verbindungsaufbau.

## Datenmodell

```rust
// crates/terminal-host/src/endpoint.rs (neu)
pub enum Endpoint {
    /// Unix socket of the host of one local data directory.
    Local { data_dir: PathBuf },
    /// `labonair server proxy` run over an SSH exec channel to `host`.
    Ssh { host: HostId },
}

// crates/terminal (neu)
pub struct ServerId(String);          // "local" or the HostId of the SSH host
pub struct ServerRegistry { /* ServerId -> (Endpoint, HostClient, Link) */ }

// crates/workspace (neu, Client-Sicht, nicht persistiert)
pub struct SpaceKey { pub server: ServerId, pub space: SpaceId }
```

**Wire-Änderungen** (Quellen: `crates/terminal-host/src/protocol.rs`, `protocol/ssh.rs`; jede ändert `API_REVISION`):

| Änderung | Bedeutung |
|---|---|
| `RpcCall::Api { method: String, params: serde_json::Value }` (`protocol/ssh.rs`) | Aufruf der Server-API. Antwort `RpcValue::Json(Value)` |
| `Message::WorkspaceRelease { req_id }` / Antwort `WorkspaceReleased { req_id }` | Verbindung gibt ihre Space-Lease ab, ohne die Verbindung zu schließen. Löscht nie einen Space (anders als `WorkspaceLeave`) |
| `RpcCall::SetHostPolicy { blocked_hosts: Vec<String> }` (Einträge `host:port`) | Die App sendet die Menge der Hosts mit `block_agent_access` nach jedem Connect und bei jeder Änderung. Der Server ersetzt den Beitrag dieser Verbindung, bildet die Vereinigung und schreibt `host/policy.json` |
| `Hello.tied_to_app` (`protocol.rs`), `ExitReason::AppClosed` (`server.rs`, `server/conn.rs`) entfallen | Host läuft immer detached |

**Persistiert (SQLite `hosts`, Schema 1 → 2).**

| Spalte | Typ | Standard | Bedeutung |
|---|---|---|---|
| `server_enabled` | `INTEGER NOT NULL` | `0` | Der Host wird zusätzlich als Labonair-Server benutzt |
| `server_auto_connect` | `INTEGER NOT NULL` | `0` | Die App verbindet beim Start im Hintergrund |

`labonair_hosts::Host` bekommt `server_enabled: bool` und `server_auto_connect: bool`. Der Installationszustand (Pfad, Build, Revision) ist Laufzeitwissen aus dem Handshake und wird nicht gespeichert.

**Server-Dateien (Remote und lokal, unter `<data_dir>/host/` bzw. `<data_dir>/bin/`).**

| Datei | Inhalt |
|---|---|
| `bin/labonair-<hash>` | Installierte Binary-Kopie (Hash wie `helper_hash`); `bin/labonair` ist ein Symlink darauf |
| `host/host.lock`, `host/host.sock`, `host/host.log`, `host/sessions.json`, `workspace.db` | Wie heute (ADR 0006/0007/0008) |
| `host/policy.json` | `{ "schema": 1, "blockedHosts": ["host:port", …] }`, `0600` |

Remote-Datenverzeichnis: fest `$HOME/.local/share/labonair`.

## Verhalten

**1. Server-Lebensdauer (RS-1).** Der Host läuft nach dem Start immer weiter, bis er per `Shutdown` beendet wird oder 60 s lang keine Sessions, Jobs und Clients hat (ADR 0006 Punkt 11). App beenden beendet nie Sessions. `Terminal: Quit and Stop All Sessions` bleibt. `workspace.confirmQuitWithActiveSessions` entfällt; die Rückfrage bei ungespeicherten Remote-Edits bleibt und fragt immer, ohne Einstellung (ADR 0008 Punkt 3, letzter Satz).

**2. Ein Binary (RS-2).** `labonair server run [--data-dir PATH]` startet den Daemon im Vordergrund (Ersatz für `labonair-host`). `labonair server status [--data-dir PATH] [--json]` verhält sich wie das bisherige `labonair-host status` und startet nie einen Host. `labonair server ensure [--data-dir PATH] --json` startet den Host bei Bedarf (detached, `setsid`) und gibt `{ "socket": …, "pid": …, "revision": …, "build": …, "started_at": … }` aus. `labonair server proxy [--data-dir PATH]` führt `ensure` aus und verbindet danach stdin/stdout byte-genau mit dem Socket. Exit 4 bei nicht erreichbarem Server (Exit-Codes: 0 ok, 1 Fehler, 2 Aufruf, 3 nicht gefunden, 4 Server nicht erreichbar, 130 abgebrochen). Das GUI-Binary bleibt ohne CLI-Unterbefehle (ADR 0011 Punkt 14). Der lokale Start durch die App benutzt dasselbe Binary (`labonair server run`) als Helper-Kopie mit Hash (`spawn.rs`).

**3. Server-API (RS-3, RS-4).** Der Server beantwortet `RpcCall::Api`. Methoden haben dotted Namen, ein JSON-Schema für Eingabe und Ausgabe (`additionalProperties: false`, Tippfehler sind Fehler `bad_args`) und ein `access: Read|Write`. Katalog Version 1:

| Methode | access | Parameter | Ergebnis |
|---|---|---|---|
| `api.list` | Read | – | Namen aller Methoden |
| `api.describe` | Read | `method` | Deskriptor mit Schemas |
| `server.version` | Read | – | `{ version, api_revision, pid, started_at, build }` |
| `events.subscribe` | Read | `names?`, `capacity?` | Bestätigung; Ereignisse folgen als `BusEvent` |
| `space.list` | Read | – | Spaces mit ID, Name, Revision, Zahl der Tabs |
| `tab.list` | Read | `space?` | Tabs mit ID, Titel, Pane-Baum (IDs) |
| `session.list` | Read | – | Sessions (ID, Tag, Status, Label, Größe, `host` bei SSH) |
| `session.send` | Write | `session`, `text` oder `keys` | `{ accepted: true }` |
| `session.capture` | Read | `session`, `lines?`, `trim?` | Text des Shadow-Emulators |
| `session.wait` | Read | `session`, `event` (`command_finished`\|`exited`), `timeout_ms?` | Ereignis oder `timeout` |
| `session.kill` | Write | `session`, `force?` | `{ ok: true }` |

IDs sind stabil und werden nie wiederverwendet: `space:<uuid>`, `tab:<uuid>`, `session:<u64>` (die Wire-`SessionId`), Panes als `tab:<uuid>#<n>` (`n` ist die gespeicherte Baum-ID). RS-3 gleicht das Format mit den vorhandenen öffentlichen Pane-IDs aus `docs/automation.md` ab, behält diese bei, wo sie existieren, und dokumentiert das Ergebnis (Annahme). Selektoren der CLI (`-s`, `-t`, `-p`) lösen in dieser Reihenfolge auf: volle ID, Label ohne Beachtung der Groß-/Kleinschreibung, Position, ID-Suffix ab 4 Zeichen. Mehrdeutig ⇒ Exit 3, nichts ändert sich. Methoden-Evolution ist additiv; ein Bruch erhöht `API_REVISION`.

`session.kill` auf eine Session mit laufendem Vordergrundjob ohne `force: true` ⇒ Fehler `confirmation_required` (wie ADR 0005).

**4. Verbindung zu einem Remote-Server (RS-5, RS-6).** Ablauf für `Endpoint::Ssh { host }`:
1. Verbindung zum SSH-Host aufbauen (vorhandene Jump-Route, Authentifizierung, Host-Key-Prüfung).
2. Exec-Kanal mit dem Befehl `sh -c '"$HOME/.local/share/labonair/bin/labonair" server proxy'` (das äußere `sh -c` macht die Syntax unabhängig von der Login-Shell des Remote-Benutzers, auch fish oder csh). Das Remote-Datenverzeichnis ist fest `$HOME/.local/share/labonair`. Existiert das Binary nicht: Exit-Status 127 ⇒ `Link::Failed("Server is not installed on <name>")` und die Aktion "Install Server" wird angeboten.
3. Über den Kanal läuft das Protokoll; `Hello`/`HelloAck` wie lokal. `Link::Connected` erst nach `Attached`/Handshake.
4. Presence: Ein Remote-Server ist da, wenn `server proxy` den Handshake besteht. Antwortet er nicht innerhalb derselben 2 s wie lokal (ADR 0006 Punkt 22) ⇒ `Link::Unresponsive`.
5. Abbruch der SSH-Verbindung ⇒ `Link::Reconnecting`-artiger Zustand über den vorhandenen Mechanismus (`HostedLink::SshLost`/`Reconnecting`); die Panes hängen sich nach dem Wiederaufbau selbst wieder an (ADR 0006 Punkt 13). Wiederaufbau: Backoff 1 s bis 30 s wie die Forwards (ADR 0009 Punkt 5). Der Strom zum Remote ist für `HostClient` ein gewöhnlicher blockierender `UnixStream`: die App legt ein `UnixStream::pair()` an, ein Tokio-Task pumpt zwischen dem Exec-Kanal und der einen Hälfte, `HostClient` liest und schreibt die andere. Der Vordergrund-Thread berührt nur diese Hälfte nie direkt (Verbindungsaufbau läuft im Hintergrund). Die Sessions auf dem Server laufen währenddessen weiter.
6. Versionen: Gleiche `API_REVISION` ⇒ kompatibel (auch bei anderem Build). Ungleich: `Incompatible` mit `SkewDirection`. `HostOlder` ⇒ Aktion "Update Server" (Verhalten 9). `AppOlder` ⇒ "This app is older than the Labonair server on <name>. Update Labonair." ohne weitere Aktion.

**5. Origin und Space-Katalog (RS-7).** Der Space-Picker (`spaces_ui.rs`) zeigt Spaces aller verbundenen Server, gruppiert: lokale zuerst, dann je Remote-Server nach Host-Name. Remote-Spaces tragen ein Badge mit dem Host-Namen:

```text
┌ Spaces ─────────────────────────────────────┐
│  Notes                                      │
│  Web app                                    │
│  Build box — api       [build-01]           │
│  Build box — logs      [build-01]           │
│  GPU node — training   [gpu-02]  (offline)  │
└─────────────────────────────────────────────┘
```

Das Badge steht auch im Titelleistenchip und im Tab-Kontextmenü "Move to Space…". Ein offline-Server zeigt seine zuletzt bekannten Spaces ausgegraut mit "(offline)" und ist nicht anwählbar; der Katalog wird beim Wiederverbinden erneuert. Verschwindet ein Space aus dem Katalog, entfernt die App ihn lokal und fügt ihn nie wieder hinzu (ADR 0007 Punkt 16).

**6. Tabs und Panes verschieben (RS-7).** "Move to Space…" und Drag-and-drop listen nur Spaces desselben Servers. Spaces anderer Server sind nicht auswählbar; die Tooltip-Begründung lautet "Different server". Panes desselben Servers lassen sich zwischen Tabs verschieben wie heute. `WorkspaceMoveTab` bleibt unverändert und serverintern.

**7. Space-Wechsel über Server (RS-7).** Wechsel von Space A (Server X) auf Space B (Server Y): die App sendet `WorkspaceJoin` an Y; erst bei Erfolg `WorkspaceRelease` an X. Das Fenster zeigt bis dahin den alten Space. Scheitert der Join, bleibt die Lease an X erhalten und es gibt eine Notification (`Could not open <Space> on <Server>: <Grund>`). Beim Start claimt die App wie heute den zuletzt benutzten freien **lokalen** Space; Server mit `server_auto_connect` verbinden danach im Hintergrund und erscheinen im Picker.

**8. Installation (RS-8).** Aktion "Install Labonair Server" im Hosts-Formular und in der Palette (`Hosts: Install Server…`, wirkt auf den gewählten Host):
1. SSH-Verbindung; Plattform per `uname -sm` ermitteln (`Linux x86_64|aarch64`, `Darwin arm64`). Unbekannt ⇒ Fehler `Unsupported platform: <Ausgabe>`.
2. Artefakt wählen: gleiches OS und gleiche Architektur wie die laufende App ⇒ das eigene Binary (`labonair-cli`); sonst die mitgelieferte Datei `Contents/Resources/servers/<target>/labonair` (`<target>` = `x86_64-unknown-linux-musl` oder `aarch64-unknown-linux-musl`). Die Dateien sind Teil des signierten Bundles, eine eigene Signaturprüfung entfällt. Dev-Builds ohne Bundle nutzen `LABONAIR_SERVER_BIN_<TARGET>` (z. B. `LABONAIR_SERVER_BIN_X86_64_UNKNOWN_LINUX_MUSL`). Fehlt die Datei für das Ziel, gilt: `No server build for <target> is available. This app can install servers on <eigenes Ziel> only.` und nichts wird hochgeladen.
3. Hochladen nach `<remote data>/bin/labonair-<hash>.partial` (SFTP/Exec), SHA-256 prüfen, `chmod 0755`, atomar umbenennen, Symlink `bin/labonair` setzen.
4. `labonair server ensure --json` aufrufen; Antwort prüfen (Revision gleich). Dann verbindet die App und setzt `server_enabled = 1`.
5. Fortschritt über Activity/Notifications (Registry), Fehler mit Schritt benannt: `Install failed at <step>: <Grund>`. Ein abgebrochener Upload hinterlässt höchstens `.partial`, die der nächste Versuch löscht.

Optionaler Dauerbetrieb: Ohne `systemd --user` und Linger endet der Server beim Logout nicht automatisch (er ist ein `setsid`-Prozess), überlebt aber keinen Neustart des Rechners. Der Server stellt dann seine Sessions aus `sessions.json` wieder her, wenn er neu startet (ADR 0008), d. h. beim nächsten Verbinden. Ein systemd-Unit wird in dieser Spec nicht installiert (siehe "Neue Ideen").

**9. Update (RS-8).** `HostOlder` ⇒ Banner und Aktion "Update Server". Ist der Server im Leerlauf, wird er ohne Rückfrage ersetzt. Hat er Sessions, fragt `confirm_dialog` ("N sessions will end unless session restore recreates them. Update server on <name>?", Standard "Cancel"). Reihenfolge: (1) neues Binary als `bin/labonair-<hash>` hochladen und prüfen, ohne den Symlink zu ändern; (2) `ShutdownIfIdle` senden. Wird es angenommen (der Server entscheidet atomar), Symlink umsetzen und `ensure`. Wird es abgelehnt (Server beschäftigt), fragt `confirm_dialog` und bei Bestätigung folgt `Shutdown`, Symlink, `ensure`. Es gibt keine Probe vor dem Upload, daher keine Race. Der Server überschreibt nie Daten neuerer Formate (ADR 0006 Punkt 20).

**10. Policy (RS-3).** Die App sendet `SetHostPolicy` mit den gesperrten Hosts als `host:port` (kleingeschrieben, aus `Host.host_address` und `Host.port`; die App-eigene `HostId` ist auf einem fremden Server bedeutungslos) nach jedem Connect und bei jeder Änderung von `block_agent_access`. Die wirksame Menge ist die Vereinigung der zuletzt gesendeten Mengen aller aktuell verbundenen Apps; `policy.json` enthält die letzte Vereinigung und gilt, solange keine App verbunden ist. Die Server-API verweigert (`denied`) jede Methode, die eine SSH-Sitzung eines gesperrten Hosts betrifft (`session.send`, `session.capture`, `session.wait`, `session.kill`), und liefert `session.list` ohne Inhalte dieser Sitzungen außer ID und Status. `events.subscribe` filtert Ereignisse gesperrter Hosts (liefert den Server-Pfad der Aufgabe UC-40; der App-Pfad bleibt UC-40). Fehlt `policy.json` und hat die App noch nie verbunden, gilt "alle SSH-Hosts gesperrt".

**11. CLI (RS-4).** Zieltabelle (`-S SERVER` wählt den Server: `local` (Standard), `ssh://[user@]host[:port]` oder ein `ssh`-Alias aus der `~/.ssh/config`):

| Befehl | Endpoint | Hinweis |
|---|---|---|
| `api list|describe|call` | Server (Standard), `--endpoint app` wählt den App-Control-Socket | Dort bleiben die sechs eingebauten Methoden (`api.list`, `api.describe`, `server.version`, `events.subscribe`, `command.list`, `command.run`); `terminal.wait` entfällt dort und wird durch `session.wait` ersetzt (ADR 0011 Punkt 1 wird in RS-0 angepasst) |
| `server version|status|ensure|proxy|run` | Server/lokal | Verhalten 2 |
| `ls` | Server | `space.list`, `tab.list`, `session.list` |
| `send`, `send-key`, `capture`, `wait`, `kill` | Server | `session.*` |
| `events`, `events --filter` | Server | `events.subscribe` |
| `do COMMAND`, `keymap`, `config reload`, `new-tab`, `split`, `focus`, `close`, `zoom`, `rename`, `run`, `resume …`, `skill …` | App | wie heute; mit `-S` auf einen Remote-Server ⇒ Fehler `needs_app` ("This command needs the app and works on the local server only") und Exit 1 |

Ohne laufende App funktionieren die Server-Befehle (`ls`, `send`, `capture`, `wait`, `kill`, `events`, `api`). Für `-S ssh://…` und gespeicherte Hosts startet die CLI das System-`ssh` mit `labonair server proxy`; sie nutzt die `~/.ssh/config` des Benutzers. Das gespeicherte Host-Verzeichnis der App liest die CLI nicht (Hosts-Datenbank und Policy sind App-Zustand); `-S` kennt keine in der App gespeicherten Hosts.

**12. Layout-Schreibzugriffe** laufen weiter über die App (Nicht-Ziel). Der Control-Socket und `general.controlSocket` (Standard `off`) bleiben unverändert und gelten nur noch für App-Befehle.

**13. Luau (RS-4).** `lab.invoke` bleibt (`dispatch` mit `Actor::Automation`). Neu: `lab.server.call(method, params, opts?)` mit `opts.server` (Standard `local`) über die Host-Bridge-Operation `server.call`, die den API-Client der App benutzt (`ServerRegistry`). `workspace.list` benutzt `space.list`/`tab.list`. Fehler kommen als `nil, err` zurück. Die Policy des Servers gilt für Skripte genauso. `lab.has("server.call")` meldet die Verfügbarkeit. Es gibt keine zweite Methodenliste in Lua.

**14. Texte.**
- Onward-SSH-Bestätigung: `Connect from <server> to <target>?` / `<server> will connect to <target> with the saved credentials. They are sent to <server> and kept in its memory only.` / Buttons `Connect`, `Cancel`.
- Nicht installiert: `Labonair Server is not installed on <name>.` mit Aktion `Install Server`.
- Veraltet: `The Labonair server on <name> is older than this app.` mit Aktion `Update Server`.
- Zu neu: `This app is older than the Labonair server on <name>. Update Labonair.`

**15. Servers-Seite (RS-9).** Settings › "Sessions & Host" wird "Servers". Eine Tabelle je Server (lokal zuerst): Name, Link-Zustand (`Link::describe`), Build, Revision, Zahl der Sessions, Aktionen `Restart`, `Stop`, `Update`, `Connect`/`Disconnect`, `Open Diagnostics`. Die Statusleiste zeigt den vorhandenen Host-Eintrag für den lokalen Server und, solange ein Remote-Server nicht `Connected` ist, einen weiteren Eintrag mit dem Zustand. Fehler laufen über die Notifications-Registry (ADR 0004).

## Einstellungen

| Ort | Schlüssel | Typ | Standard |
|---|---|---|---|
| `settings-content/src/general.rs` | `general.serverLifetime` | entfällt | – |
| `settings-content/src/workspace.rs` | `workspace.confirmQuitWithActiveSessions` | entfällt | – |
| `hosts` (Datenbank, nicht Settings) | `server_enabled`, `server_auto_connect` | bool | `false` |
| unverändert | `general.controlSocket`, `general.sessionRestore`, `terminal.detachedScrollbackLines` | | |

Persistierte Nutzer-Einstellungen mit den entfernten Schlüsseln werden beim Laden ignoriert und beim nächsten Schreiben nicht mehr ausgegeben (kein Fehler). Neue Einstellungen gibt es nicht (Settings halten nur Werte; Hosts gehören `labonair-hosts`).

## Einstiege

- Palette: `Hosts: Install Server…`, `Hosts: Update Server…`, `Hosts: Connect to Server…`, `Hosts: Disconnect Server…` (Owner `labonair-hosts-ui`) und `Server: Restart…`, `Server: Stop…` (Owner `labonair-terminal`), je mit Host-Argument, ohne Argument Picker; `Actor::Automation` ohne Argument ⇒ `bad_args`. Registrierung über die Command-Registry der Owner (ADR 0005).
- Hosts-Formular: Schalter "Use as Labonair server" (setzt `server_enabled`), "Connect automatically", Knöpfe `Install`, `Update`.
- Spaces-Picker und Titelleistenchip: Badge (Verhalten 5).
- Settings › Servers (Verhalten 15), Statusleiste.
- CLI (Verhalten 11), Luau `lab.server.call` (Verhalten 13).

Keine neuen Tastenkürzel. Keine neue permanente Shell-Chrome außer dem Badge im bestehenden Titelleistenchip und dem zweiten Statusleisten-Eintrag; beides beschreibt der ADR aus RS-0.

## Berechtigungen, Datenschutz, Leistung

- Der Server schreibt nur unter seinem Datenverzeichnis, Dateimodi `0600`/`0700`.
- Zahlen: Lokaler Pfad darf nicht messbar langsamer werden (Eingabe-zu-Bestätigung der Sequenzierten Eingabe lokal; Basismessung in RS-5 festhalten, danach höchstens +5 %). Remote kostet Eingabe eine Round-Trip-Zeit zusätzlich. Verbindung zu einem erreichbaren Server bis `Link::Connected` höchstens 1,5 s zusätzlich zum SSH-Handshake. Ein Server-API-Aufruf `session.list` bei 100 Sessions antwortet in unter 50 ms lokal.
- Jede Remote-Verbindung nutzt einen eigenen Writer-Task und eine begrenzte Ausgabe-Queue (ADR 0006 Punkt 3); ein langsamer Remote bremst weder lokalen Host noch andere Server.
- Der GPUI-Vordergrund-Thread blockiert nie: Verbindungsaufbau, Installation und API-Aufrufe laufen asynchron (das heutige synchrone `DaemonHost::connect` je Pane bleibt der bekannte Rest aus ADR 0006 und wird nicht verschlimmert).

## Randfälle (Verhalten festgelegt)

| Fall | Verhalten |
|---|---|
| Remote-Binary fehlt (`127`) | `Link::Failed("Server is not installed on <name>")`, Aktion `Install Server` |
| Plattform nicht unterstützt (`uname`) | `Unsupported platform: <Ausgabe>`, nichts wird hochgeladen |
| Disk voll / Upload bricht ab | Fehler mit Schritt, `.partial` bleibt höchstens einmal liegen und wird beim nächsten Versuch gelöscht |
| SHA-256 stimmt nicht | Datei löschen, `Install failed at verify`, nichts ausführen |
| Mitgeliefertes Artefakt fehlt im Bundle | `No server build for <target> is available…`, nichts wird hochgeladen |
| Remote-Revision gleich, Build anders | Kompatibel, keine Meldung (ADR 0006 Punkt 15) |
| Remote älter, mit Sessions | Banner und Rückfrage (Verhalten 9); ohne Bestätigung bleibt alles |
| App älter als Remote | Meldung "Update Labonair." ohne Aktionen auf den Server |
| SSH bricht während Eingabe ab | Eingabe wird wie heute per Sequenznummer nach dem Wiederverbinden in Reihenfolge nachgereicht (ADR 0006 Punkt 4); Pane zeigt `Reconnecting` |
| Wiederverbinden schlägt dauerhaft fehl | Pane zeigt `SshLost`/`HostStopped`; die Sessions auf dem Server laufen weiter (Wiederaufnahme nach manuellem `Connect`) |
| Server auf dem Remote wurde neu gestartet | Neue `(pid, started_at)` ⇒ Panes rebinden per Restore-Key (ADR 0008 Punkt 16) |
| Mehrere Fenster, mehrere Server | Jedes Fenster hat eigene Verbindungen und genau eine Lease über alle Server (Regel dieser Spec); mehrere Fenster dürfen denselben Space nach explizitem Join halten (ADR 0007 Punkt 4) |
| Space liegt auf Server, der offline ist | Ausgegraut, nicht anwählbar; nach Reconnect wieder frei |
| Aktuell angezeigter Remote-Space, Server geht offline | Panes zeigen den Link-Zustand; keine Space-Umschaltung automatisch |
| Remote-Space löschen | Wie ADR 0007 Punkt 10 (löscht für alle Teilnehmer dieses Servers), mit demselben `confirm_dialog` |
| `-S` unbekannt | Exit 3, `Unknown server: <Wert>` |
| CLI ohne laufenden lokalen Host | `labonair server ensure` startet ihn nur auf ausdrücklichen Befehl; Server-Befehle (`ls`, `capture`) geben Exit 4 mit `No server is running. Start one with 'labonair server ensure'` aus |
| Policy unbekannt | SSH-Sitzungen `denied` (Verhalten 10) |
| `SetHostPolicy` von zwei Apps | Letzter Aufruf gewinnt; jede App sendet beim Connect die vollständige Menge; Unterschiede zwischen Apps desselben Benutzers sind ausgeschlossen, weil die Hosts-Datenbank geteilt ist |
| Remote-Rechner ohne `sha256sum`/`shasum` | Fehler `Install failed at verify: no checksum tool` |
| Zielhost ohne Schreibrecht im Datenverzeichnis | `Install failed at upload: <Fehlermeldung>` |
| Lokaler Host wurde durch eine ältere App gestartet (auch nach dem Update auf diese Spec, weil die Revision steigt) | Wie heute (ADR 0006 Punkte 18/19): ein Leerlauf-Host wird ersetzt, ein beschäftigter bleibt bis zum Neustart mit dem bekannten Hinweis |
| Zwei Apps mit unterschiedlicher Policy auf einem Server | Vereinigung der Mengen der verbundenen Apps (Verhalten 10) |
| Installierter, nie verbundener Server | Er beendet sich nach 60 s ohne Sessions und Clients (ADR 0006 Punkt 11); die nächste Verbindung startet ihn über `server proxy` |
| Entfernte Schlüssel in Settings-Datei | Werden ignoriert (Einstellungen) |
| Server-Methode unbekannt (neuerer Client) | `method_not_found` mit Hinweis `The server is older than this client` |

## Integration in den Code (verbindlich)

Alle Pfade relativ zur Wurzel; "neu" = noch nicht vorhanden.

- **Endpoint (neu)** `crates/terminal-host/src/endpoint.rs`: `Endpoint`, `Endpoint::connect() -> std::io::Result<UnixStream>`; die vorhandene Client-Logik arbeitet mit blockierenden Sockets. Für `Ssh` liefert `connect` die eine Hälfte eines `UnixStream::pair()`, die andere Hälfte bedient ein Tokio-Task, der zwischen ihr und dem russh-Exec-Kanal kopiert. `HostClient::new` nimmt `Endpoint` statt `PathBuf` (Aufrufer: `workspace/src/server_workspace.rs`, `workspace/src/test_fixture.rs`, `workspace/src/workspace_tests.rs`, `terminal/tests/daemon_host.rs`, `terminal-host/tests/{process,host,link}.rs`, `terminal-host/tests/ssh/app_side.rs`, `spawn.rs`).
- **Server-API (neu)** `crates/terminal-host/src/api/{mod,catalog,methods,policy}.rs`, `RpcCall::Api` in `protocol/ssh.rs`, Handler in `server/conn.rs`. Deskriptor-Typen aus `labonair-commands-core` wiederverwenden (`CommandDescriptor`/`ArgSchema`), kein zweites Schema-Format. Neue Abhängigkeit von `labonair-terminal-host` auf `labonair-commands-core` nur, wenn `scripts/check-crate-deps.sh` sie erlaubt; sonst eigene kleine Deskriptoren im Crate (Entscheidung in RS-3 am Code, mit Begründung im Protokoll).
- **Policy (neu)** `crates/terminal-host/src/api/policy.rs`, Datei `host/policy.json`, `RpcCall::SetHostPolicy`; App-Seite: Sender in `crates/terminal/src/` (Aufruf nach `on_connect` über `HostClient::set_on_connect`).
- **Binary** `crates/cli/Cargo.toml`: Abhängigkeit `labonair-terminal-host`; `crates/cli/src/server_cmd.rs` (neu) für `server run|status|ensure|proxy`; `crates/terminal-host/Cargo.toml`: `[[bin]] labonair-host` entfällt; `crates/terminal-host/src/bin/labonair-host.rs` wird gelöscht. `scripts/package-macos.sh`, `scripts/dev.sh`, `scripts/smoke-test.sh`, `docs/release.md`, `docs/host-protocol.md` ("Developing the host") nachziehen. `HELPER_NAME` und `HELPER_ENV` in `spawn.rs`: Helper ist `labonair` mit Argumenten `server run`; Env `LABONAIR_HOST_BIN` bleibt der Override-Name.
- **ServerRegistry (neu)** `crates/terminal/src/server_registry.rs`: ersetzt `labonair_terminal_host::spawn::shared_client` (alle Aufrufer migrieren, danach löschen). `HostControl` wird je `ServerId` erreichbar.
- **Workspace** `crates/workspace/src/{server_workspace,spaces,spaces_state,spaces_ui,space_commands,space_transitions}.rs`: `SpaceKey`, serverübergreifender Katalog, Badge, Move-Einschränkung, Wechsel mit `WorkspaceRelease`. `HostClient::workspace_release` (neu) im Client und `Message::WorkspaceRelease` im Server (`server/conn.rs`).
- **Lifetime-Entfernung** an allen Fundstellen (Ist-Stand-Zeile "session_lifecycle"), plus Löschen von `ExitReason::AppClosed` (`server.rs`, `server/conn.rs`), `Hello.tied_to_app` (`protocol.rs`), der Abschnitte "Server lifetime and status" in `docs/host-protocol.md` und der UI in `settings-ui/src/background_host.rs`.
- **Persistenz** `crates/persistence/src/lib.rs`: `SCHEMA_VERSION = 2`, `ALTER TABLE hosts ADD COLUMN server_enabled …`, `server_auto_connect …`, eingefrorener Fixture-Test der Version 1 (ADR 0014). `crates/hosts/src/lib.rs` (`Host`), `hosts-ui/src/hosts/{host_form,persistence,commands}.rs`.
- **Install-Logik (neu)** `crates/hosts-host` oder ein neues Crate `labonair-server-install` (Entscheidung in RS-8 mit `scripts/crate-graph.toml`): UI-frei, nutzt `ssh-transport` (Exec, SFTP); kein GPUI.
- **Transport über russh**: `crates/ssh-transport` bekommt `open_exec_stream(host_route, command) -> impl AsyncRead + AsyncWrite`, getestet gegen den In-Process-Server.
- **Scripting** `crates/scripting/src/host_calls.rs` (neue Operation `server.call`), `crates/scripting-ui/src/host_pump.rs` (Weiterleitung an `ServerRegistry`), `docs/scripting.md` (`lab.server.call`, `lab.has`).
- **Docs/ADRs (RS-0):** Neu `docs/adr/0026-servers-and-origin.md` (Endpoint, Origin, Registry, Installation, Vertrauensgrenze, Lifetime) und `docs/adr/0027-server-api.md` (Methodenkatalog, Endpoints, CLI-Aufteilung, Policy). Änderungen: ADR 0006 (Punkt 1 Lifetime-Satz, Punkt 5 Trust Boundary, `tied_to_app`), 0007 (Punkte 5 und 6), 0008 (Punkt 3), 0011 (CLI-Aufteilung, Binary-Namen), 0012 (Host-Bridge `server.call`). ADR 0020 (Punkt 1) in RS-8. `docs/{host-protocol,automation,scripting,security,modules,settings,architecture,release}.md`, `docs/lint-rules.md`, `docs/README.md` nachziehen.
- **Build-Ziele Linux** (RS-8): `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` für das CLI-Binary `labonair-cli` (`--no-default-features` ist nicht nötig, solange es kein GPUI linkt). Das Compile-Ziel wird in RS-8 zuerst lokal mit `cargo check --target …` geprüft; `release.yml` ist nicht Teil der Pakete ohne Rückfrage.
- **Texte und Sprache:** UI-Texte Englisch, wie bestehende Oberflächen.

## Algorithmen im Detail

**Ziel-Auflösung der CLI (`-S`).** (1) `local` oder fehlend ⇒ `Endpoint::Local` mit dem Standard-Datenverzeichnis (`LABONAIR_DATA_DIR` falls gesetzt). (2) Beginnt der Wert mit `ssh://` ⇒ `ssh [-p PORT] [USER@]HOST -- <remote labonair> server proxy`. (3) Sonst als `ssh`-Alias behandeln. Remote-Befehl wie in Verhalten 4 (`sh -c '…'`). `ssh` wird mit `-o BatchMode=yes -o ClearAllForwardings=yes` und ohne Terminal (`-T`) gestartet.

**`server proxy`.** (1) `ensure` auf `--data-dir`. (2) Socket öffnen. (3) Zwei Kopierrichtungen mit Puffer 64 KiB, bis eine Seite schließt. (4) Beim Ende schließt der Proxy den anderen Strom; der Server beendet sich dadurch nicht.

**Remote-Datenverzeichnis.** Fest `$HOME/.local/share/labonair`; die App löst `$HOME` per Exec (`sh -c 'printf %s "$HOME"'`) auf und merkt den Wert je Verbindung, nicht persistiert.

**Policy-Prüfung.** Für `session.*` mit ID `S`: Ist `S` eine SSH-Sitzung mit `HostId H` und `H ∈ blocked_hosts` oder ist keine Policy bekannt ⇒ `denied`. PTY-Sitzungen ohne `HostId` sind nicht betroffen.

**Space-Wechsel über Server.** `join(new)` → bei Erfolg `release(old)` und Fensterzustand umhängen; sonst bleibt `old` unverändert. Verliert die Verbindung zu `old` während des Wechsels die Lease (Server weg), `claim` des zuletzt benutzten freien lokalen Spaces (ADR 0007 Punkt 13).

**Binary-Hash.** `helper_hash` bleibt FNV-1a des laufenden Binary (ADR 0006 Punkt 14); die Datei `bin/labonair-<hash>` trägt denselben 16-stelligen Hex-Wert.

## Prüfstellen

Vorhandene zuerst, so weit außen und so wenige wie möglich.

| Stelle | Prüft | Muster |
|---|---|---|
| `crates/terminal-host/tests/process.rs` | Host-Prozess starten, verbinden, Revision, Neustart/Restore | vorhanden; um `Api`-Aufrufe und `WorkspaceRelease` erweitern |
| `crates/terminal/tests/daemon_host.rs` | App-seitige Panes gegen einen echten Host | vorhanden; Endpoint-Migration |
| `crates/terminal-host/src/protocol/tests.rs` | Wire-Kompatibilität, unbekannte Nachrichten | vorhanden |
| `crates/ssh-transport` `forwards_e2e` (In-Process-russh) | SSH-Exec-Stream, Ausfall und Wiederaufbau | als Muster für `open_exec_stream` und den Proxy-Test |
| `crates/workspace/src/test_fixture.rs`, `workspace_tests/` | Space-Katalog, Lease, Moves mit Host-Fixtures | vorhanden; zwei Hosts im Fixture für Origin und Move |
| `crates/persistence` Fixture-Tests (ADR 0014) | Migration 1 → 2 | neu: eingefrorene Datenbank Version 1 |
| `scripts/lint-repo.py` R24 | Revision-Lock | vorhanden |
| `scripts/smoke-test.sh` | Start der App/Binaries | um `labonair server status` erweitern |
| neue Lint-Regel | In `crates/` kein `shared_client`, `serverLifetime`, `tied_to_app` mehr | `scripts/lint-repo.py`, in `docs/lint-rules.md` eintragen |

Neue Tests tragen die in "Fertig, wenn" genannten Namen; jedes Szenario ist ein eigener Test. Zeilen aus `cargo test -p <crate> -- --list` kommen ins Protokoll.

## Arbeitspakete

Reihenfolge = Abhängigkeit. Je Paket eine Session. Commit-Nachricht `remote-servers: <ID> <Titel>`.

- [ ] **RS-0 ADRs und Docs.** `docs/adr/0026-servers-and-origin.md`, `0027-server-api.md` schreiben; ADR 0006/0007/0008/0011 (Punkt 1: sechs eingebaute Methoden, Binary-Namen)/0012 und die genannten Docs ändern; ADR 0020 Punkt 1 wird in RS-8 mit dem Bundle-Build angepasst. Task `server-workspace-remaining` lesen und Offenes 1 beachten. Erfüllt: Entscheidungen 1 bis 9. **Fertig, wenn** `python3 scripts/lint-repo.py` grün ist, jedes in den ADRs genannte Crate, Symbol und jede Konstante per `grep` belegt ist (Liste im Protokoll), ADR 0026 und 0027 je höchstens 60 Zeilen haben und kein `Superseded`/`Update` vorkommt.
- [ ] **RS-1 Lifetime entfernen.** `ServerLifetime`, `general.serverLifetime`, `workspace.confirmQuitWithActiveSessions`, `Hello.tied_to_app`, `ExitReason::AppClosed`, zugehörige UI (Settings-Seite, Onboarding-Schritt `onboarding/src/steps/sessions.rs`, ui-kit-Vorschau `ServerLifetimeChoice`) und alle in der Ist-Stand-Zeile genannten Fundstellen in Code und Docs löschen; `API_REVISION` erhöhen, `api-revision.lock` aktualisieren; neue Lint-Regel in `scripts/lint-repo.py` (Eintrag in `docs/lint-rules.md`), die diese Namen in `crates/`, `docs/` und `scripts/` verbietet (Ausnahmen, ausdrücklich in der Regel gelistet: die Fixture `legacy_server_lifetime_key_is_ignored`, `docs/specs/remote-servers.md`). Alte Schlüssel in Nutzer-Settings werden beim Laden ignoriert. Erfüllt: Verhalten 1, Einstellungen. **Fertig, wenn** `cargo test -p labonair-settings`, `-p labonair-terminal-host`, `-p labonair-workspace`, `-p labonair-onboarding` grün sind; die Tests `legacy_server_lifetime_key_is_ignored` (Settings-Datei mit `general.serverLifetime` und `workspace.confirmQuitWithActiveSessions` lädt ohne Fehler und schreibt beide nicht zurück) und `host_survives_last_client_disconnect` (Host-Prozess bleibt nach dem Trennen des letzten Clients erreichbar) bestehen; `python3 scripts/lint-repo.py` grün (die neue Regel schlägt an, wenn man einen verbotenen Namen testweise einfügt, was der Agent einmal zeigt); `scripts/check.sh` grün; Handschritt (in `native-verification.md`): App beenden, neu starten, Terminal-Sitzung läuft weiter.
- [ ] **RS-2 Ein Binary.** `labonair server run|status|ensure|proxy` im CLI-Crate (`crates/cli/src/server_cmd.rs`); `[[bin]] labonair-host` und `bin/labonair-host.rs` löschen; `spawn.rs` (Helper ist `labonair-cli` mit `server run`), `scripts/{package-macos,dev,smoke-test}.sh`, `docs/{release,host-protocol}.md` migrieren; Bundle-Link `Contents/Resources/bin/labonair` zeigt weiter auf `MacOS/labonair-cli`; Lint-Regel erweitern um `labonair-host` (Ausnahme: Spec). Erfüllt: Verhalten 2. **Fertig, wenn** `cargo build -p labonair-cli` ein Binary erzeugt; `target/debug/labonair-cli server ensure --data-dir "$(mktemp -d)" --json` JSON mit `socket`, `pid`, `revision` ausgibt und `server status` danach mit `running` antwortet; der Rust-Test `server_proxy_bridges_hello` in `crates/cli/tests/` den Proxy als Kindprozess startet, mit den Frame-Encodern des Crates `labonair-terminal-host` einen `Hello` schreibt und einen `HelloAck` mit gleicher Revision liest; `scripts/smoke-test.sh` grün; `scripts/check-crate-deps.sh` grün (`labonair-cli` darf `labonair-terminal-host` abhängen, `crate-graph.toml` ist angepasst, ADR 0011 Punkt 13 gilt weiter: kein UI-Crate); `python3 scripts/lint-repo.py` grün.
- [ ] **RS-3 Server-API.** `RpcCall::Api`, Registry, Deskriptoren, Katalog v1 (Verhalten 3), Selektor-Auflösung, Policy (`SetHostPolicy`, `policy.json`, Verhalten 10), `events.subscribe`-Filterung nach Policy (der Server-Pfad der Aufgabe UC-40; der App-Pfad bleibt UC-40), Revision erhöhen. CLI `api list|describe|call` und `server version` gegen den lokalen Server (mit dem vorhandenen `HostClient`). Erfüllt: Verhalten 3, 10, Sicherheitsregeln 1, 4, 6, 8. **Fertig, wenn** diese Tests in `crates/terminal-host` grün sind: `api_list_returns_catalog`, `api_describe_has_schemas`, `api_rejects_unknown_fields`, `api_unknown_method_hints_older_server`, `session_capture_returns_shadow_screen`, `session_send_reaches_pty`, `session_wait_command_finished`, `session_kill_requires_force_with_foreground_job`, `selector_resolution_order` (ID, Label, Position, Suffix ab 4 Zeichen, mehrdeutig ⇒ Fehler), `policy_unknown_denies_ssh_sessions`, `policy_blocked_host_denied`, `policy_union_of_connected_apps`, `policy_persists_across_restart`, `session_list_redacts_blocked_ssh_sessions`, `events_subscribe_filters_blocked_hosts`, `catalog_schemas_have_no_secret_fields` (kein Feldname `password`, `passphrase`, `token`, `secret`), `host_dir_and_socket_modes_are_private` (`0700`/`0600`), `oversize_frame_is_rejected`; `labonair-cli api list --json` listet die elf Methoden; `api describe session.capture --json` enthält Eingabe- und Ausgabeschema; Revision erhöht und R24 grün.
- [ ] **RS-4 CLI und Lua auf die API.** CLI-Befehle laut Tabelle Verhalten 11 migrieren (`ls`, `send`, `send-key`, `capture`, `wait`, `kill`, `events`; weiterhin lokal mit dem vorhandenen `HostClient`/`shared_client`); App-Befehle `pane::Capture`, `terminal::Send*` für `Actor::Automation` und `terminal.wait` delegieren an den API-Client oder werden gelöscht, wenn nur der CLI-Pfad sie nutzte; `lab.server.call` und `workspace.list` auf den Client umstellen (nur `local`). Alte Pfade im selben Paket löschen, ADR 0011 Punkt 1 (sechs eingebaute Methoden) im Code nachziehen. Erfüllt: Verhalten 11, 12, 13. **Fertig, wenn** der Test `cli_server_commands_work_without_app` (`ls`, `capture`, `send`, `wait` gegen einen Test-Host ohne App-Prozess) und `cli_without_server_exits_4` (Meldung `No server is running. Start one with 'labonair server ensure'`) grün sind; `labonair-cli do pane::List` läuft weiter über den App-Socket (bestehender CLI-Test); ein Luau-Test in `crates/scripting-ui` ruft `lab.server.call("session.list", {})` und erhält die Liste; `lab.has("server.call")` meldet `true`; `rg -n "terminal\.wait" crates` zeigt nur `session.wait`-Bezüge; die Command-Tests der betroffenen Owner bleiben unverändert grün.
- [ ] **RS-5 Endpoint und ServerRegistry (nur lokal).** `Endpoint::Local`, `ServerId`, `ServerRegistry`, `shared_client` löschen, alle Aufrufer (App, CLI, Lua-Bridge, Tests) migrieren; `HostClient::new` nimmt `Endpoint`; Benchmark-Test `input_ack_latency_baseline` in `crates/terminal-host/tests/` (1000 sequenzierte Eingaben gegen einen lokalen Host, gibt Median und p95 aus, prüft nichts) und Messung vor und nach dem Umbau. Erfüllt: Architektur, Leistung. **Fertig, wenn** `python3 scripts/lint-repo.py` (Regel erweitert um `shared_client`) grün ist, alle bestehenden Tests in `terminal`, `terminal-host`, `workspace`, `cli` grün sind, `cargo test -p labonair-terminal-host input_ack_latency_baseline -- --nocapture` vor und nach dem Umbau im Protokoll steht (Median danach höchstens +5 %), `scripts/check.sh` grün ist.
- [ ] **RS-6 Remote-Transport, Hosts-Modell, CLI `-S`.** `ssh-transport::open_exec_stream`, `UnixStream::pair`-Brücke, `Endpoint::Ssh`, Link-Zustände remote, Migration `hosts` Schema 2 mit Fixture, `Host`-Felder, Hosts-Formular-Schalter, Palette `Hosts: Connect to Server…`/`Disconnect Server…` (Owner `labonair-hosts-ui`, über die Command-Registry), Onward-SSH-Bestätigung und kein `auth_sock` für Remote, CLI `-S` (System-`ssh`). Erfüllt: Verhalten 4, 14 (Texte "nicht installiert", "veraltet", "zu neu"), Sicherheitsregeln 1, 2, 5. **Fertig, wenn** diese Tests grün sind: `remote_server_over_ssh_exec_roundtrip` (In-Process-SSH-Server startet `server proxy`, Client erreicht `Link::Connected`), `remote_session_survives_connection_drop` (Verbindung trennen, neu verbinden, gleiche Session, Ausgabe nahtlos), `remote_input_replayed_in_order_after_reconnect`, `remote_server_restart_rebinds_panes`, `remote_reconnect_failure_keeps_sessions_alive`, `remote_missing_binary_reports_not_installed` (Exit 127), `remote_revision_skew_reports_direction`, `onward_ssh_confirms_once_per_server_and_target`, `remote_connect_sends_no_auth_sock`, `hosts_migration_v1_fixture` (eingefrorene Datenbank liest sich, neue Felder `false`), `cli_unknown_server_exits_3`, `cli_remote_app_command_needs_app` (`needs_app`, Exit 1), `cli_ssh_proxy_roundtrip` (ein Fake-`ssh` im Test-`PATH` startet den Proxy lokal); `scripts/check.sh` grün; Handschritt (`native-verification.md`): gespeicherter Host mit laufendem Server verbindet, Terminal öffnen, WLAN trennen und wieder verbinden, Programm läuft weiter.
- [ ] **RS-7 Origin, Katalog, Moves, Auto-Connect.** `WorkspaceRelease`, `SpaceKey`, zusammengeführter Katalog, Badge (`labonair_ui_kit::Badge`, Re-Export von `gpui_component::badge::Badge`) im Picker, Titelleistenchip und Kontextmenü, Move-Einschränkung mit Tooltip "Different server", Space-Wechsel, Offline-Darstellung, Start-Regel, `server_auto_connect`. Erfüllt: Verhalten 5, 6, 7, Randfälle Katalog. **Fertig, wenn** Tests `catalog_merges_two_servers`, `space_ids_from_two_servers_do_not_collide`, `move_tab_destinations_exclude_other_servers`, `move_destination_disabled_reason_is_different_server`, `switch_space_across_servers_joins_before_release`, `failed_join_keeps_old_lease`, `offline_server_spaces_are_disabled`, `displayed_space_stays_when_server_goes_offline`, `delete_remote_space_confirms`, `workspace_release_never_deletes_space`, `auto_connect_servers_connect_after_start` grün sind; `scripts/check.sh` grün; Handschritt (`native-verification.md`): zwei Server, Badge sichtbar, Cross-Server-Move nicht auswählbar, Drag-and-drop über Server hinweg abgewiesen.
- [ ] **RS-8 Installation und Update.** Linux-Zielbuilds prüfen (`cargo check --target x86_64-unknown-linux-musl -p labonair-cli` und `aarch64-…`, danach `cargo build` für das erste Ziel und ein Lauf von `server ensure` in einem Linux-Container, falls vorhanden; Ergebnis im Protokoll, bei Scheitern anhalten und fragen), Plattform-Erkennung, Artefaktwahl (eigenes Binary, mitgeliefertes Linux-Binary, `LABONAIR_SERVER_BIN_*`), Upload mit SHA-256-Prüfung, Install- und Update-Flow, Banner, `confirm_dialog`, Palette `Hosts: Install Server…`/`Update Server…`. Entscheidung Crate-Ort (`labonair-hosts-host` oder neues `labonair-server-install`) mit Begründung im Protokoll; Bundle-Build: `scripts/package-macos.sh` baut die beiden Linux-musl-Binaries (Cross-Toolchain, z. B. `cargo zigbuild`, im Protokoll begründen; die Wahl der Toolchain und eine Messung der Bundle-Größe vor und nach dem Hinzufügen stehen im Protokoll) und legt sie unter `Contents/Resources/servers/<target>/labonair` ab; `release.yml` und ADR 0020 (Punkt 1 um die mitgelieferten Server-Binaries ergänzen) werden dafür angepasst; Versionen, Tags, Signing: **anhalten und fragen**. Erfüllt: Verhalten 8, 9, 14, Randfälle Installation. **Fertig, wenn** Tests `install_uploads_and_verifies_checksum`, `install_rejects_bad_checksum`, `install_unknown_platform`, `install_missing_artifact_for_target`, `install_without_checksum_tool_fails`, `install_unwritable_dir_fails`, `install_removes_stale_partial_file`, `update_idle_server_replaced_without_prompt`, `update_busy_server_asks_first` (In-Process-SSH-Server mit Fake-Remote-Dateisystem im Tempverzeichnis) grün sind; `scripts/check.sh` grün; Handschritt: Install und Update auf einem echten Test-Host durch den Nutzer (nicht durch den Agent verifizierbar; `native-verification.md`).
- [ ] **RS-9 Servers-Seite, Statusleiste, Palette.** Settings-Seite "Servers", Statusleisten-Eintrag, Notifications, Palette `Server: Restart…`/`Stop…` (Owner `labonair-terminal`, `HostControl` je `ServerId`, Registrierung in der Command-Registry). Erfüllt: Verhalten 15, Einstiege. **Fertig, wenn** Tests `link_describe_covers_all_states`, `server_commands_need_host_argument_for_automation`, `status_item_shows_unconnected_remote_servers` (Statusleisten-Eintrag nur bei Remote ungleich `Connected`) und `servers_page_lists_local_first` grün sind; `python3 scripts/lint-repo.py` grün; `scripts/check.sh` grün; Handschritt in `native-verification.md`: Seite zeigt Name, Zustand, Build, Revision, Sessions und je Zustand die richtigen Aktionen.
- [ ] **RS-10 Abschluss.** Doppelten Code und tote Pfade suchen (ungenutzte Funktionen laut `cargo clippy`, `rg` auf die in der Lint-Regel geführten Altnamen), Docs und `docs/lint-rules.md` abgleichen, Task `server-workspace-remaining` und diese Spec aktualisieren (Fakten in ADRs und Docs übernehmen, Spec danach löschen, wenn `erfüllt`). **Fertig, wenn** `scripts/check.sh` grün ist, die Lint-Regel für Altnamen ohne Ausnahme außer den im Paket RS-1 genannten grün ist, und ein frischer Agent die Spec gegen den Code mit PASS prüft.

## Abdeckung

| Auftrag, Verhalten, Randfall | Pakete |
|---|---|
| Entscheidung 1, 2 (Server als SSH-Erweiterung, derselbe Daemon) | RS-0, RS-6, RS-8 |
| Entscheidung 3 (Origin, Badge, Move-Regel) | RS-7 |
| Entscheidung 4 (direkt, kein Cluster) | RS-5, RS-6 |
| Entscheidung 5 (was auf dem Server läuft) | RS-6 (Terminals, SSH, SFTP, Transfers, Forwards), Folge-Spec (Dateien, Editor, Git) |
| Entscheidung 6 (Lifetime) | RS-1 |
| Entscheidung 7 (Versionen) | RS-6, RS-8 |
| Entscheidung 8 (eine API) | RS-3, RS-4 |
| Entscheidung 9 (ein Binary) | RS-2 |
| Entscheidung 10 (Server-Binaries im Bundle) | RS-8 |
| Verhalten 1 | RS-1 |
| Verhalten 2 | RS-2 |
| Verhalten 3, 10 | RS-3 |
| Verhalten 4 | RS-6 (lokal: RS-5) |
| Verhalten 5, 6, 7 | RS-7 |
| Verhalten 8, 9 | RS-8 |
| Verhalten 11, 12, 13 | RS-4 |
| Verhalten 14 | RS-6, RS-8 |
| Verhalten 15 | RS-9 |
| `server_auto_connect` | RS-7 |
| Sicherheitsregel 5 (Onward-SSH, `auth_sock`) | RS-6 |
| Sicherheitsregeln 1 (Transport), 2 | RS-6 |
| Sicherheitsregeln 3, 7 | RS-8 |
| Sicherheitsregeln 1 (Modi, Peer-uid), 4, 6, 8 | RS-3 |
| Einstellungen | RS-1, RS-6 |
| Einstiege | RS-6, RS-9 |
| Leistung (+5 % lokal) | RS-5; 1,5 s Verbindung und 50 ms `session.list` sind Messwerte im Protokoll von RS-6 und RS-3, kein Test-Assert |
| Randfälle Installation | RS-8 |
| Randfälle Verbindung, Skew | RS-6 |
| Randfälle Katalog, Space-Wechsel, Remote-Space löschen | RS-7 |
| Randfälle Wiederverbinden, Server-Neustart, Eingabe nachreichen | RS-6 |
| Upgrade eines alten lokalen Hosts, nie verbundener Server | RS-1 (Revision), bestehende Skew-Tests |
| Randfälle CLI (`-S`, Exit-Codes, `needs_app`) | RS-4, RS-6 |
| Randfälle Policy, `method_not_found` | RS-3 |
| Docs und ADRs | RS-0, RS-10 |

## Feature-Parität (bei Umbauten)

Der Review prüft jede Zeile.

| Was sich nicht ändern darf | Prüfung |
|---|---|
| Lokale Terminals, SSH-Tabs, SFTP und Transfers verhalten sich wie vorher | Bestehende Tests in `terminal`, `terminal-host`, `workspace`, `sftp*`, `transfers*` bleiben grün |
| Space-Lease, Katalog-Push, Löschen, Reihenfolge (ADR 0007) für den lokalen Server | `workspace_tests`-Fälle unverändert grün |
| Session-Restore nach Host-Neustart (ADR 0008) | Test in `terminal-host/tests/process.rs` |
| Panes hängen sich nach Link-Verlust selbst wieder an (ADR 0006 Punkt 13) | `terminal/tests/daemon_host.rs` |
| Skew-Meldungen und Ersetzungsregel (ADR 0006 Punkte 15 bis 19) | bestehende Skew-Tests (`skew.rs`) |
| `labonair do …`, `keymap`, `config reload`, `new-tab`, `split` laufen weiter über den App-Socket | CLI-Tests in `crates/cli` |
| `block_agent_access` verweigert auch den App-Pfad (Automation, Lua) | bestehende Dispatcher-Tests (`universal-commands`) |
| Resume-Berichte bleiben privat (ADR 0013) | bestehende Tests |
| Daten bleiben lesbar (Hosts, Settings, Workspace-DB), Migration mit Fixture | RS-6 |
| `Terminal: Quit and Stop All Sessions` stoppt den lokalen Host | `native-verification.md`-Eintrag und Host-Test |
| Eingabe-Latenz lokal (+5 % Grenze) | Basismessung RS-5 |

## Ausführung

- Stand steht in Häkchen, Protokoll und `git log`, so ist ein Lauf wiederaufnehmbar.
- Je Paket: umsetzen, "Fertig, wenn" ausführen, Checks grün, Häkchen, Protokollzeile, Commit `remote-servers: <ID> <Titel>`. Kein Push.
- Lücke: konservativste Variante bauen, "Annahme: …" protokollieren.
- Anhalten bei Datenverlust-, Sicherheits- oder Berechtigungsfragen, bei Unumkehrbarem oder nach außen Gerichtetem (Release, Packaging, Push) und wenn die Spec dem Code oder einem ADR grundlegend widerspricht.
- Am Ende prüft ein frischer Agent gegen die Spec (PASS/FAIL). Nach zwei FAIL in Folge anhalten.
- Letzte Zeile: `SPEC-DONE remote-servers` oder `SPEC-BLOCKED <Grund>`.

## Offenes (Annahmen zur Freigabe)

Diese Punkte sind nicht vom Nutzer entschieden und gelten als Annahme, bis er sie bestätigt.

1. **`server-workspace-remaining`** (direkte Mutationen, `plan_changes`) bleibt ein eigener Task. Annahme: RS-7 baut darauf auf, führt aber keine neuen direkten Mutationen ein. Wunsch des Nutzers offen: vor RS-7 abschließen?
2. **Transport:** SSH-Exec-Kanal mit `labonair server proxy` statt `direct-streamlocal` (Abweichung vom Planungsgespräch; Begründung unter "Verworfene Varianten").
3. **Binary:** Cargo-Name bleibt `labonair-cli`; auf Remotes heißt die Datei `labonair`. Das Binary linkt den ganzen Daemon (größer als heute).
4. **Linux-Artefakte (entschieden):** Die App liefert statische musl-Binaries für Linux x86-64 und ARM64 im Bundle mit (Entscheidung 10). Offen bleibt nur die technische Machbarkeit des Cross-Builds auf dem macOS-Runner und die Bundle-Größe; beides prüft RS-8 zuerst und fragt bei Scheitern.
5. **Linux-Ziel `*-linux-musl`** ist angenommen; PTY, `setsid` und `flock` auf musl sind ungeprüft (RS-8 prüft zuerst den Build).
6. **ADR-Nummern** 0026 und 0027 (höchste vorhandene ist 0025, geprüft).
7. **Policy:** Schlüssel `host:port`, wirksam ist die Vereinigung der verbundenen Apps; ohne bekannte Policy sind SSH-Sitzungen gesperrt. Ein CLI-Aufruf gegen einen Server, mit dem noch nie eine App verbunden war, kann SSH-Sitzungen deshalb nicht steuern.
8. **Layout-Schreibzugriffe** (`new-tab`, `split`, …) bleiben in der App. Ein Remote-Server ohne App-Verbindung hat per CLI keine Tab-Erzeugung.
9. **Leerlauf-Regel (60 s)** gilt auch für Remote-Server: ein installierter, nie verbundener Server beendet sich selbst und startet beim nächsten Verbinden.
10. **Eingabe-Latenz remote** ist eine Round-Trip-Zeit mehr; es gibt keine lokale Vorschau.
11. **Eine Lease über alle Server** pro Fenster ist neue Regel dieser Spec (kein Teil von ADR 0007) und kommt in ADR 0026.
12. **ID-Format** der API (`space:<uuid>`, `tab:<uuid>`, `session:<u64>`, `tab:<uuid>#<n>`) wird in RS-3 gegen vorhandene öffentliche IDs abgeglichen.
13. **Messwerte** (1,5 s, 50 ms) sind Richtwerte, keine Test-Asserts.

## Neue Ideen (später)

- **Folge-Spec `remote-workspace-tools`:** Server-Methoden `fs.*` (lesen, schreiben, auflisten, beobachten, suchen) und `git.*`; Explorer, Editor-Dateizugriff und Git-Panels in Remote-Spaces laufen darüber (ADR 0018 gilt dort sinngemäß: Pfade bleiben unter dem gewählten Root). Mindestanforderungen: Pfadbegrenzung auf dem Server, Größen- und Zeitlimits je Aufruf, Ereignisse statt Polling, der SFTP-Manager eines Remote-Spaces listet das lokale Dateisystem des Servers.
- Layout-Schreibzugriffe in der Server-API (`tab.new`, `pane.split`, `pane.close`, …) mit einer Lease-losen Intent-Variante und optimistischer Revisionsprüfung.
- `labonair do script.lua` (Skriptläufer im CLI-Prozess nach Rex-Vorbild mit `rex.exec`-Pendant).
- `systemd --user`-Unit und Linger-Hilfe als Installationsoption.
- Listener über Tailscale/TCP mit eigener Authentifizierung.
- `-S` mit in der App gespeicherten Hosts (die CLI liest die Hosts-Datenbank).
- Shared- oder Login-Server für mehrere Benutzer.
- Windows-Server.

## Protokoll

| Datum | Paket | Entscheidung oder Annahme | Grund | Beleg | Ergebnis |
|---|---|---|---|---|---|

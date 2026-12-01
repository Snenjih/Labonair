# Audit-Spec 2026-12-01 — Bugs, Architektur, Docs, Duplikate, Commands, UX, Config

Stand: `main` @ `b5762b86`. Erstellt durch statisches Lesen des Codes und der Docs. **Nichts wurde gebaut, getestet oder gestartet; kein visueller Check.**

## Wie man dieses Dokument liest

- **Verifiziert** = Code an den genannten Stellen gelesen, Ablauf nachvollzogen. **Plausibel** = Code spricht dafür, Laufzeitverhalten nicht geprüft; vor dem Fix reproduzieren.
- Schweregrad: **S1** Datenverlust/Fehlfunktion im Normalbetrieb · **S2** falsches Verhalten in realistischen Randfällen · **S3** Qualität/Wartbarkeit/Docs.
- Zeilennummern gelten für den genannten Commit und können driften; Symbolnamen sind stabil.
- Dies ist eine Problemliste, kein Umsetzungsplan. Jede Änderung, die Architektur, Persistenz- oder Protokollformate oder einen öffentlichen Vertrag berührt, braucht vorher einen ADR (CLAUDE.md, "ADRs (mandatory)").

## Entscheidungen des Projektinhabers (2026-12-01, verbindlich)

| Thema | Entscheidung |
|---|---|
| R-01 Tab schließen (Detached) | Session wird **beendet**, wenn kein anderer View/Space sie referenziert (Bestätigung bei laufendem Vordergrundjob). Beendete Sessions werden automatisch acknowledged. Quit/Crash detacht weiterhin nur. Verbleibende Orphans werden nicht still geöffnet, sondern angeboten. |
| P-01 Datenverzeichnis | Einheitlich `Labonair` (groß) = `labonair_filesystem::paths::data_dir()`. Alle `dirs::data_dir()/labonair`-Stellen migrieren, einmalige idempotente Migration (Linux/case-sensitive). |
| R-04 `sessionRestore` | Default wird `true`. Explizit gesetztes `false` bleibt unberührt. Docs anpassen. |
| P-07 Updater | Endpoint korrekt, kein Release vorhanden → nicht ändern. |

## Abdeckung

Schwerpunkt wie gewünscht: Detached Host (`terminal-host`, `terminal`, `terminal-core`), Session-/Space-Persistenz (`workspace`, `workspace-storage`), Palette/Commands, Config-/Pfadauflösung, Docs/ADRs.

**Nur oberflächlich oder gar nicht geprüft:** `editor`/`editor-ui` (15k Zeilen in `editor.rs`), SFTP-/Transfer-Logik, `panel-scm`/`git-transport`, `ai`, `theme`/`ui-kit`, `ssh-transport` (nur Host-Key-Pfad), Notifications-Inhalte. Das Fehlen von Funden dort ist **kein** Beleg für Fehlerfreiheit. Visuelle UX/Layout-Aussagen stammen ausschließlich aus Code und Docs.

---

## 1. Bugs und Edge Cases

### B-01 — Jeder Host-Fehler markiert ein Terminal als beendet (S1, Verifiziert)

**Orte:** `crates/terminal/src/daemon_host.rs:389` (`Sink::error`), `crates/terminal/src/daemon_ssh.rs:243`, Auslöser `crates/terminal/src/daemon_host.rs:259` (`resizer`), `crates/terminal-host/src/server.rs:718` (`Session::resize`), `crates/terminal-host/src/client.rs` (`dispatch`, `Message::Error` mit `session`), `crates/terminal-core/src/session.rs:746` (`mark_disconnected`).

**Problem:** `SessionSink::error` wird für *jede* sessionbezogene `Message::Error` aufgerufen und behandelt sie als "der Daemon kennt die Session nicht mehr": `exited = true` und `mark_disconnected()` (sendet `TerminalEvent::Exit`, die Registry setzt `SessionStatus::Exited(0)`). Der Resizer sendet aber bei jedem Layout-Resize ungefiltert `client.resize`. Der Host lehnt Resize von Views ohne Resize-Lease ab (`"this view does not hold terminal resize control"`).

**Ablauf:** Zweite App-Instanz hängt an eine bereits gehostete Session (ADR 0010, kein Controller) und der Pane wird skaliert → Host sendet Error → Pane zeigt "Shell beendet". Gleiche Wirkung bei `InputRejected` (Sequenzlücke), "input queue is full", "client is not attached", "session is still running".

**Betrifft:** Multi-Client-Terminals, Shared Spaces, SSH-gehostete Panes (`daemon_ssh.rs` hat dieselbe Logik und zusätzlich kein `attachment_state`, siehe B-12).

**Richtung:** Fehler typisieren (z. B. `Gone` vs. `Rejected{reason}`) und nur `Gone` als Tod behandeln; Resizer nur senden, wenn `controls_resize` gilt (sonst lokal skalieren); `Rejected` als Notification statt Status-Änderung.

### B-02 — Resize-Control-Übergabe wendet die Größe des neuen Controllers nicht an (S2, Verifiziert)

**Orte:** `server.rs` `Session::detach` (Controller-Wechsel per `clients.keys().min()`), `Session::request_resize_control`, `daemon_host.rs` `Sink::attachment_state`.

**Problem:** Verlässt der Controller die Session oder fordert ein anderer View die Lease, ändert sich nur `resize_controller`. Weder der Host noch der Client schickt danach die Größe des neuen Controllers. Das PTY behält die Größe des alten Views. Der Nachfolger bei Abgang ist außerdem beliebig (kleinste UUID), nicht z. B. der zuletzt fokussierte View.

**Richtung:** Bei Lease-Wechsel Größe des neuen Controllers anwenden (Client sendet beim Erhalt von `controls_resize=true` sein aktuelles `dims`, oder Host speichert Dims pro Attachment). Nachfolger deterministisch nach Fokus-/Attach-Reihenfolge.

### B-03 — Fenster-Close: Lease-Release und letzter Sync laufen als abgekoppelter Task (S1, Plausibel)

**Orte:** `crates/shell/src/bootstrap.rs` (`on_window_should_close` → `workspace.release_shared_lease`), `crates/workspace/src/shared_workspace.rs:626` (`release_shared_lease`: `background_executor().spawn(..).detach()`).

**Problem:** Der Handler gibt direkt `true` zurück, ohne auf `synchronize` + `storage.release` zu warten. Wird der Prozess vorher beendet, bleibt der Lease bis zum Ablauf (`LEASE_TTL` = 15 s) bestehen, und die letzten Layout-Änderungen sind u. U. nicht committet.

**Folge:** Schneller Neustart (< 15 s): alle Spaces gelten als belegt → `claim_startup` legt einen **neuen leeren Space** an; der Nutzer sieht seinen Zustand nicht (er steckt im alten, noch geleasten Space). `docs/performance.md:72` behauptet das Gegenteil ("explicit quit path stays synchronous so final state is not lost").

**Richtung:** Release/Final-Sync auf dem Quit-Pfad bounded-blocking (z. B. ≤ 500 ms, Timeout loggen) oder Quit erst nach Abschluss freigeben. Alternativ: Startup darf einen Lease derselben Maschine/PID-Instanz-ID sofort übernehmen, wenn der besitzende Prozess nachweislich tot ist.

### B-04 — "Close Space" löscht keinen geteilten Space; Space taucht wieder auf (S1, Plausibel)

**Orte:** `crates/workspace/src/workspace.rs:1966` (`close_space`), `crates/workspace/src/spaces.rs:346` (`Spaces::close`) und `:183` (`hydrate_shared`), `:288` (`shared_catalog_changed`), `crates/workspace-storage/src/lib.rs` (keine `delete_space`-API).

**Problem:**
1. `Spaces::close` entfernt nur den lokalen Eintrag. Der Store kennt keine Löschoperation. `shared_catalog_changed` vergleicht `self.spaces.len() != summaries.len()` und meldet bei jedem 200-ms-Poll "geändert"; `upsert_shared_summary` fügt den Space wieder ein.
2. `hydrate_shared` vergibt lokale `SpaceId`s **positional** (`DEFAULT_SPACE_ID + index`). `DEFAULT_SPACE_ID` (= 1) heißt damit nicht mehr "permanenter Default", sondern "erster Katalogeintrag". Dieser Eintrag ist nicht schließbar, und `close_space` des aktiven Spaces schaltet auf ihn um, obwohl er u. U. nicht `loaded` ist.
3. `close_space` schließt alle Tabs ohne Dirty-Bestätigung (Kommentar nennt das Absicht) → ungespeicherte Editor-Tabs gehen verloren. Hosted Terminals werden nur detached (siehe R-01).
4. Der Lease des geschlossenen aktiven Spaces wird nicht freigegeben.

**Richtung:** ADR für Space-Lebenszyklus (Löschen, leere Spaces aufräumen, Lease-Wechsel beim Schließen). Lokale IDs von Katalogposition entkoppeln (`shared_id` als Schlüssel; siehe A-04).

### B-05 — `list_sessions`-Timeout verschiebt die FIFO-Zuordnung der Antworten (S2, Verifiziert)

**Ort:** `crates/terminal-host/src/client.rs:479` (`list_sessions`: `lists.push_back(tx)`), Antwort in `dispatch` (`Message::Sessions` → `lists.pop_front()`).

**Problem:** Bei Timeout wird der Waiter nicht entfernt (anders als bei `create_session`). Kommt nie eine Antwort, ist ab dann jede Antwort um einen Platz versetzt: der nächste Aufrufer wartet, die Antwort geht an den toten Vorgänger, bis `connection_lost` `lists` leert.

**Richtung:** Request-IDs auch für `ListSessions` (additiv im Protokoll) oder Waiter bei Timeout per Handle entfernen.

### B-06 — Resync wird bei dauerhaft aktiver Queue ausgehungert (S2, Plausibel)

**Ort:** `server.rs:373` (`Outbox::take`): Resyncs werden nur ausgeliefert, wenn `frames` leer ist.

**Problem:** Hat ein langsamer Client Output einer Session verworfen und läuft gleichzeitig eine andere Session mit Dauerausgabe (`yes`, Build-Log), ist die Queue nie leer. Die verworfene Session bleibt inkonsistent (Lücke im Bildschirm), bis die andere Ausgabe stoppt.

**Richtung:** Resync nach N Frames/Zeit erzwingen oder pro Session priorisieren.

### B-07 — Scrollback-Einstellung wirkt nicht zur Laufzeit; "erster/letzter Hello gewinnt" (S2, Verifiziert)

**Orte:** `crates/terminal-host/src/spawn.rs:176` (`shared_client` baut `Hello` nur einmal), `server.rs:1298` (`Conn::hello` überschreibt globales `scrollback_lines`), `crates/terminal/src/daemon_host.rs` (`CreateOptions` ohne `scrollback`).

**Problem:** `detachedScrollbackLines` wird nur beim ersten `Hello` des Prozesses übertragen. Spätere Änderungen in den Settings erreichen den Daemon nie. Mit mehreren Instanzen überschreibt jeder `Hello` den daemonweiten Default; es gibt keine Obergrenze (`(lines).max(1)`).

**Richtung:** Wert pro Session in `CreateOptions.scrollback` senden; globalen Hello-Default entfernen oder klammern.

### B-08 — `SSH_AUTH_SOCK` im Daemon wird veraltet (S2, Verifiziert)

**Orte:** `crates/ssh-transport/src/client.rs:1809-1821` (liest Prozess-Env), `crates/terminal-host/src/spawn.rs` (Daemon erbt Env beim Start), ADR 0009 Impl-Notes ("The daemon uses the `SSH_AUTH_SOCK` it inherited when it was spawned").

**Problem:** Der Daemon lebt, solange Sessions existieren (potenziell Tage). Nach Re-Login/Agent-Neustart zeigt `SSH_AUTH_SOCK` auf einen toten Socket. Neue gehostete SSH-Verbindungen schlagen bei Agent-Auth fehl, bis der Daemon neu startet. Widerspricht ADR 0009 Entscheidung 10 (siehe D-03). Betrifft Linux stärker als macOS (launchd-stabiler Socket).

**Richtung:** `SshConnectParams` um `auth_sock` erweitern (additiv) und im Transport pro Verbindung verwenden.

### B-09 — Gleichzeitiger Helper-Install mehrerer App-Versionen (S3, Verifiziert)

**Ort:** `spawn.rs:77-95` (`install_helper` löscht alle anderen `labonair-host*`-Dateien).

**Problem:** Zwei Instanzen unterschiedlicher Version (Update läuft, alte Instanz offen) löschen gegenseitig ihre Binaries zwischen Install und `spawn` → `ENOENT`-Fehlstart.

### B-10 — `host.log` wächst unbegrenzt (S3, Verifiziert)

**Ort:** `crates/terminal-host/src/bin/labonair-host.rs` (Append ohne Rotation). Daemon läuft potenziell lange.

### B-11 — Unbekannter Exit-Code wird als 0 gemeldet (S3, Verifiziert)

**Orte:** `server.rs` `session_task` (wartet max. 1 s auf `try_exit_code`, sonst `None`), `daemon_host.rs` `Sink::exited` (`exit_code.unwrap_or(0)`). Ein Prozess, dessen Status nicht rechtzeitig lesbar war, erscheint als erfolgreich beendet.

### B-12 — SSH-gehostete Panes ohne Multi-View-Status (S3, Verifiziert)

**Ort:** `crates/terminal/src/daemon_ssh.rs` `Sink` implementiert `attachment_state` nicht → kein "Shared by N views"-Banner und kein "Take resize control" für SSH, obwohl der Host dieselbe Maschinerie nutzt.

### B-13 — `input_sequences` wird nie bereinigt (S3, Verifiziert)

**Ort:** `server.rs:463`, `:815`. Pro je erzeugter Attachment-ID ein Eintrag über die Lebenszeit der Session. Klein, aber unbegrenzt.

### B-14 — Hosted Sessions mit Pane-Tag `None` kollidieren über Daemon-Lebenszeiten (S3, Plausibel)

**Orte:** `server.rs` `persist_key_for(id)` (aus Session-ID, die pro Daemon-Lebenszeit bei 1 beginnt), `daemon_host.rs:240` (`persist_key: self.pane_tag.clone()`).

**Problem:** Ohne Pane-Tag überschreibt eine neue Session `id=1` das persistierte Scrollback der alten. Außerdem ignoriert `scrollback::save` ungültige Keys (nicht 36 Zeichen Hex) **still** (`scrollback.rs` `save_in`: `Err(_) => return Ok(())`).

### B-15 — Startup-Fallback weicht vom Default ab (S3, Verifiziert)

**Orte:** `shared_workspace.rs` (`apply_shared_bootstrap`, `notify_shared_startup_error`: `.unwrap_or(true)` → Terminal-Tab) vs. `crates/settings-content/src/general.rs:68` (`default_startup_tab: Empty`) und `docs/workspace-model.md` ("the shell never creates a fallback terminal"). Bei fehlenden Settings öffnet sich ein Terminal, obwohl der Default "leer" ist.

### B-16 — `workspace.db` scheitert bei bereits vorhandenem, zu offenem Verzeichnis (S2, Verifiziert)

**Ort:** `crates/workspace-storage/src/lib.rs:261-280` (`open`): Existiert `<data_dir>/workspace/` bereits mit `mode & 0o077 != 0`, wird `StoreError::Invalid` zurückgegeben. Ergebnis: "Shared Workspace unavailable", `shared_ready=false`, keine Session-Persistenz (`maybe_save_session`, `cleanup_scrollback` prüfen `shared_ready`). Nur ein Fehlertoast; kein Reparaturpfad (Rechte korrigieren statt abbrechen, wie `ensure_private_dir` im Host es tut).

### B-17 — Lease nach Ablauf wird stillschweigend wieder beigetreten (S2, Plausibel)

**Ort:** `shared_workspace.rs:898` (`synchronize`: bei `LeaseLost` sofort `join_space`). Nach Systemschlaf > 15 s kann eine andere Instanz den Space bereits beansprucht haben; die erste tritt ohne Rückfrage bei. ADR 0010 sagt, Beitritt zu einem belegten Space sei **explizit**.

### B-18 — Fehlerschleifen ohne Backoff im Sync (S3, Verifiziert)

**Ort:** `shared_workspace.rs` `start_shared_sync`: der Arm `Err(error) => tracing::warn!` läuft alle 200 ms (z. B. `SpaceNotFound`, dauerhaftes `LeaseLost`) → Log-Flut, kein Recovery.

### B-19 — Weitere kleine Funde

- `restart()` in `shell/src/background_host_service.rs`: `running(lines)?` schlägt fehl, wenn kein Host läuft → "Restart" startet dann keinen frischen Host, sondern liefert einen Fehler (anders als der Palette-Befehl).
- `mcp-server/src/server.rs:630`: Bearer-Vergleich nicht zeitkonstant; kein Origin-/Host-Header-Check (DNS-Rebinding, durch Token gemildert — rmcp-Defaults prüfen); `server_shutdown.lock().unwrap()` paniert bei Poison.
- `panel-explorer/src/panel_explorer.rs:126`: hartkodiertes `hsla(0,0,0.18,0.94)` (Drag-Ghost) statt Palette-Token.
- Linux-Default-Keymap hat kein `terminal::PasteText`-Binding (macOS: `ctrl-cmd-v`).
- `terminal/src/registry.rs`: ca. 32 `lock().unwrap()` (Poison-Panic auf dem UI-Thread), während `terminal-host` ein poison-toleranten `lock()`-Helper nutzt.

---

## 2. Session-Management, Recovery und Host (Verhalten/Lifecycle)

### R-01 — Tab schließen im Detached-Modus lässt die Shell weiterleben, und Start öffnet alles wieder (S1, Verifiziert)

**Orte:** `workspace.rs:5424` (`retire_pane` → `registry.close`), `crates/terminal/src/registry.rs:494` (`close` → `close_view` → `Control::detach`), `host_sessions.rs:131` (`recoverable_sessions`), `:147` (`open_background_sessions`), `host_restore.rs` (`orphans` filtert nur `!attached` und nicht-adoptiert, **nicht** `exited`), `server.rs` (`idle_loop`: Daemon lebt, solange Sessions existieren; Exited bleibt bis `Ack` oder 24 h).

**Problem:** Im Modus `detached` beendet das Schließen eines Terminal-Tabs die Shell nicht. Die Session wird nur detached, bleibt im Daemon und hält ihn am Leben. Beim nächsten Start öffnet `open_background_sessions` **ohne Rückfrage jede nicht gehaltene Session als neuen Tab** — auch bereits beendete (`exited`), weil `Control::detach` sie nicht acknowledged (`kill` tut das, `detach` nicht). Der Nutzer sieht geschlossene Tabs wiederkehren; ein `exit` im Terminal führt zu einem 24-h-Zombie.

**Widerspruch:** ADR 0009 Entscheidung 8 und Impl-Notes ("offered once at startup ('N background sessions found')") beschreiben eine Auswahl/Benachrichtigung, nicht stilles Wiederöffnen.

**Richtung (Produktentscheidung nötig):** (a) Schließen eines Tabs beendet die Session, wenn kein anderer View/Space sie referiert (Referenzzählung existiert im Workspace-Store), mit Bestätigung bei laufendem Vordergrundjob; (b) Orphans nur anbieten (Notification mit Aktion), `exited`-Sessions auto-acknowledgen; (c) Terminals-Seite zeigt Zustand "verwaist".

### R-02 — Blockierende Daemon-I/O auf dem UI-Thread (S1, Verifiziert)

**Orte:** `host_sessions.rs:20` (`running_host` → `DaemonHost::connect` → `shared_client` → `reconnect`, bis 5 s Hello-Timeout), `:131/:147` (Startup: `list_sessions`, bis 5 s `REQUEST_TIMEOUT`), `open_background_terminal`, `kill_background_terminal`, `quit_and_stop_all_sessions` (`DaemonHost::shutdown` pollt bis 2 s mit `thread::sleep`), `crates/workspace/src/session_io.rs:376` (`restore_hosted_pane` ruft **pro Pane** `list_sessions`, also N Roundtrips), `spawn.rs:176` (`shared_client` hält den globalen `SHARED`-Mutex über `ensure_daemon` (bis 4 s) und `reconnect`).

**Problem:** Ein hängender Daemon friert die UI beim Start/Restore für Sekunden bis Dutzende Sekunden ein. Widerspricht CLAUDE.md ("Never block the GPUI foreground thread"), `docs/architecture.md` §8 und der ADR-0009-Aussage, ein hängender Daemon blockiere die UI nie.

**Richtung:** Einmalige asynchrone Session-Liste beim Start (`list_sessions_cached`), `restore_hosted_pane` bekommt die Liste übergeben; Quit-Pfad mit hartem Timeout; `shared_client` darf den Mutex nicht über I/O halten.

### R-03 — Verwaiste/irrelevante Zustände ohne UI (S2, Verifiziert)

- SFTP-only-Verbindungen nach Crash bleiben im Daemon ohne UI (ADR 0009 "Known limits") und halten ihn am Leben.
- Exited-Sessions werden nur über Kill/Ack entfernt; die Terminals-Seite zeigt sie, es gibt aber keinen "Alle beendeten entfernen".
- Es gibt keinen Weg, die `host.log` oder den Daemon-Zustand (PID, Version, Uptime, Protokoll) in der UI zu sehen. Settings zeigt nur Status + Sessions.

### R-04 — `sessionRestore` ist per Default aus (S2, Produktentscheidung)

**Orte:** `settings-content/src/general.rs:69`, `assets/settings/default.json:18`. Mit dem Default `false` verwirft der Store **beim letzten Schließen den gesamten geteilten Workspace** (`purge_workspace_state`). Das ist nirgends als Default dokumentiert; ADR 0010 beschreibt Spaces/Shared-Workspace als Kernfeature. Detached-Sessions kommen dann nur über die Orphan-Logik zurück (ohne Layout, Splits, Reihenfolge). Außerdem wird `sessionRestore` einmal beim Start gelesen (`workspace.rs:1075`, `shared_restore_enabled`); Umschalten wirkt erst beim nächsten Start.

### R-05 — Persistenz ist über sieben Speicher verteilt (S3, Verifiziert)

`session.json` (Legacy, nur Import), `workspace/workspace.db`, `workspace/active-tab` (eigene Datei im Daten-Dir), `~/.config/labonair/workspace-layout.json`, `scrollback/*.ansi.gz`, `window.json`, `recent_projects.json`. Unterschiedliche Verzeichnisse (siehe P-01), unterschiedliche Schreibstrategien (atomar vs. nicht, siehe C-04), keine gemeinsame Recovery-Story ("was passiert bei kaputter Datei X"). `active-tab` ist laut Code "per window", liegt aber in einer einzigen Datei pro Daten-Dir → zwei Fenster überschreiben sich (`write_active_tab` ohne Instanz-ID).

### R-06 — Settings "Restart host" vs. ADR 0010 #12 (S2, Verifiziert)

ADR 0010 #12: "Never terminate or replace an incompatible host that reports active sessions or jobs." Die Settings-UI bietet für inkompatible Hosts "Restart host (N sessions end)" (ADR 0009 Impl-Notes) und ruft `shutdown()` unabhängig von Sessions anderer Instanzen. Es gibt keine Warnung, dass andere App-Fenster betroffen sind.

---

## 3. Architektur-Widersprüche und Strukturprobleme

### P-01 — Zwei Datenverzeichnisse (S1 auf Linux/case-sensitivem APFS, Verifiziert)

| Aufrufer | Pfad |
|---|---|
| `crates/app/src/main.rs:34` → `AppComposition::new(&data_dir)` (Datenbank, Credentials, Persistence) | `dirs::data_dir()/labonair` |
| `crates/workspace/src/session.rs:545`, `recent_projects.rs:79`, `crates/shell/src/window_state.rs:22` | `dirs::data_dir()/labonair` |
| `labonair_filesystem::paths::data_dir()` (Daemon, `workspace.db`, Scrollback, Secrets, Onboarding) | `dirs::data_local_dir()/Labonair` |

Auf macOS (Standard-APFS case-insensitiv) ist das dasselbe Verzeichnis. Auf Linux (`labonair` ≠ `Labonair`) oder case-sensitiven Volumes entstehen zwei Verzeichnisse: Hosts-/Credentials-Datenbank in dem einen, Daemon/Workspace/Scrollback/Secrets im anderen. Zusätzlich dupliziert `config_dir` an drei Stellen (`filesystem/src/paths.rs:19`, `settings/src/store.rs:1040`, `keymap/src/file.rs:658`) mit `expect`-Panics.

**Richtung:** Ein einziger Pfad-Provider (`labonair-filesystem::paths`) wird injiziert; `AppComposition::new` bekommt `paths::data_dir()`; Casing vereinheitlichen und migrieren. ADR nötig (Persistenzort).

### P-02 — `Workspace` ist ein God-Object (S3, Verifiziert)

`crates/workspace/src/workspace.rs` hat 8428 Zeilen, `struct Workspace` 282 Zeilen Felder. Session-Themen verteilen sich auf `host_sessions.rs`, `host_restore.rs`, `session.rs`, `session_v3.rs`, `session_io.rs`, `shared_workspace.rs`, `shared_session.rs`, `spaces.rs`, `spaces_ui.rs`. Das erschwert Fixes wie B-03/B-04/R-01, weil Lifecycle-Regeln (Tab schließen, Space schließen, Quit, Restore) in verschiedenen Dateien liegen. Eine "Session-Lifecycle"-Fassade mit einer Entscheidungstabelle (siehe V-01) würde die Regeln an einem Ort bündeln.

### P-03 — Foundation-Crate kennt Owner-Commands (S3, Verifiziert)

`crates/command-palette-core/src/command_id.rs` enthält 237 `CommandId`-Konstanten für Editor, Git, Diff, Image-Viewer, Terminal usw. ADR 0018 und CLAUDE.md verlangen, dass der Owner seine IDs definiert und die Built-in-Konstante entfällt; nur 1 ID ist owner-definiert (`CLEAR_HISTORY_COMMAND_ID`). Die Migration ist praktisch nicht gestartet, obwohl der ADR "Accepted" ist. Details zu Namensstilen in K-01.

### P-04 — Daemon-Zugriff ist auf drei Crates verteilt (S3, Verifiziert)

`workspace::host_sessions` (`running_host`, `restart_daemon_host`, `list_background_sessions`), `shell::background_host_service` (`running`, `restart`, `stop_all`), `session_io` (eigener `DaemonHost::connect`), `terminal::DaemonHost`. Zwei fast identische Restart-Schleifen mit verschiedener Semantik (eine speichert vor dem Stop das Scrollback, die andere nicht). Ein schmaler Owner-Vertrag im `terminal`-Crate ("HostControl": list, kill, stop_all, restart, status; alles async) würde Workspace und Shell entkoppeln.

### P-05 — `daemon_host.rs` ↔ `daemon_ssh.rs` (S3, Verifiziert)

`Sink`/`Control` sind nahezu identisch (`diff` zeigt nur fehlende Zustände im SSH-Pfad: `attachment_state`, `attach_dims`, `exited`). Beide haben denselben Fehler B-01. Gemeinsame generische Implementierung mit Strategie für "wie wird erzeugt/gekillt".

### P-06 — Lokale `SpaceId`s sind positional statt stabil (S2, Verifiziert)

Siehe B-04 Punkt 2. ADR 0010 verlangt stabile UUIDs für geteilte Referenzen; lokale numerische IDs werden aber als Schlüssel (`editor_diagnostics`, `Tab.space_id`) genutzt und bei Hydrate neu vergeben.

### P-07 — Updater-Endpoint (GESCHLOSSEN, kein Fehler)

Entscheidung des Projektinhabers: `github.com/Snenjih/Labonair` ist das richtige Repo; es existiert nur noch kein Release (Entwicklungsphase). Kein Fix nötig. Optional: Update-Check ohne Release (404) als "keine Updates verfügbar" behandeln statt als Fehler anzeigen — nur prüfen, ob das bereits so ist.

---

## 4. Docs-Fehler und Widersprüche

| ID | Ort | Problem |
|---|---|---|
| D-01 | `crates/terminal/src/daemon_host.rs:12-14` (Modul-Doku) | "the registry's `close` kills the session" — veraltet; seit ADR 0010 detached `close`, `kill` ist explizit. |
| D-02 | ADR 0009 Entscheidung 8, Impl-Notes "Restore" | "offered once at startup ('N background sessions found')" ↔ Code öffnet alles ohne Prompt (R-01). |
| D-03 | ADR 0009 Entscheidung 10 | "environment ... passed per spawn request and never inherited from the daemon" ↔ Impl-Notes ("uses the `SSH_AUTH_SOCK` it inherited"), `spawn.rs` ("app's normal environment"), Entscheidung 10 "stdio to a log" ↔ Notes `/dev/null` + Daemon-eigene Logdatei. |
| D-04 | ADR 0010 Status, `docs/README.md` ADR-Index | "implementation in progress" ↔ Code und `modules.md` beschreiben es als umgesetzt; Text nennt "protocol v2", Code ist `PROTO_VERSION = 3` (`CLIENT_MIN_COMPAT = 2`, `MIN_COMPAT = 1`). Keine Doku erklärt die v3-Abgrenzung außer ADR 0016. |
| D-05 | `docs/gotchas.md:45` | `labonair-interaction-contracts` existiert nicht mehr (archiviert: Crate gelöscht); "edge is registered in the crate graph" ist falsch. |
| D-06 | `docs/testing.md:100` | `crates/command-palette/src/palette.rs` existiert nicht (jetzt `command_palette.rs`/`view.rs`). |
| D-07 | `docs/performance.md:72` | "explicit quit path stays synchronous" ↔ B-03. |
| D-08 | `docs/architecture.md` §8 | "no startup or render path does blocking ... process, or database work" ↔ R-02 (Socket-I/O beim Start) und `Workspace::new`-Pfad. |
| D-09 | `docs/security.md:63` | "private per-user data directory (0700)" gilt nur für `host/` und `workspace/`; `scrollback/` (Klartext-Terminalverlauf) und `keys/` werden mit Default-Rechten angelegt (siehe S-01). |
| D-10 | `docs/settings.md:29` | `labonair-settings-writer` ist ein Thread-Name (`settings/src/store.rs:116`), kein Crate; irreführend neben Crate-Namen. |
| D-11 | `docs/workspace-model.md`, ADR 0010 | `sessionRestore`-Default (`false`) und seine Folge (Purge beim letzten Schließen) nirgends genannt (R-04). |
| D-12 | CLAUDE.md | "~65 crates" ↔ 67 Verzeichnisse unter `crates/`. |
| D-13 | ADR 0010 #12 vs. 0009 Notes | Siehe R-06. |
| D-14 | ADR 0009 Entscheidung 6/Notes | Protokollbeschreibung nennt keine v2/v3-Frames (`SequencedInput`, `AttachmentState`, Forwards-RPCs); eine zusammenhängende Protokoll-Referenz fehlt. |

---

## 5. Code-Duplikate und Abstraktionskandidaten

| ID | Duplikat | Orte | Vorschlag |
|---|---|---|---|
| C-01 | poison-toleranter `lock()`-Helper ×7 | `terminal-host/{server,client}.rs`, `proxy/{mod,router,hosted}.rs`, `terminal/{daemon_host,daemon_ssh}.rs` | Ein `labonair-errors`/`filesystem`-nahes `lock()`-Modul oder `parking_lot`. Registry (`unwrap`) angleichen. |
| C-02 | `fnv1a` ×2 | `spawn.rs:71`, `server.rs:105` | Eine Funktion. |
| C-03 | `now_millis`/`now_ms`/`now_secs`/`unix_now` ×≥8 | `credentials`, `hosts/store`, `snippets/store`, `panel-snippets`, `transfers-ssh`, `workspace/bell`, `ai/sessions`, `command-palette/learning`, `updater`, `workspace/views/sftp` | Gemeinsame Zeit-Utility. |
| C-04 | "temp + rename"-Atomic-Write in ≥ 20 Dateien, daneben nicht-atomare `fs::write` | siehe `rg "fs::rename"`; nicht atomar: `command-palette/recent.rs:40`, `onboarding/progress.rs:41`, `workspace/shared_workspace.rs:39` (`active-tab`) | `labonair-filesystem::atomic_write(path, bytes, mode)` mit optionalem Modus (0600/0700). |
| C-05 | Daemon-Restart-Schleife ×2, `running_host`/`running` ×3 | `workspace/host_sessions.rs:36`, `shell/background_host_service.rs:105` | P-04. |
| C-06 | `Sink`/`Control` ×2 | `daemon_host.rs`, `daemon_ssh.rs` | P-05. |
| C-07 | Pfadauflösung (`data_dir`, `config_dir`) ×≥ 6 | P-01 | Ein Provider. |
| C-08 | Zwei Persistenzpfade für Palette-Zustand | `command-palette/recent.rs` (JSON, nicht atomar) und `persistence.rs` (versioniert, atomar); `persistence.rs` ruft `recent::save_names` | Zusammenführen, Zustand ins Daten-Dir statt `~/.config` (Config ≠ State; ebenso `workspace-layout.json`, `command-palette-*.json`). |
| C-09 | Statusmeldungen "Terminal is gone"/"No background sessions"/"Could not open background session" als Inline-`Notification::…`-Konstruktion | `host_sessions.rs` | Typisierte Notification-Helfer des Terminal-Owners. |
| C-10 | `unwrap`-Dichte in Nicht-Test-Code: `workspace` 41, `terminal` 38 (davon 32 `lock().unwrap()`), `mcp-server` 8, `snippets-ssh` 8 | — | Verstößt gegen CLAUDE.md "No unwrap() for predictable runtime errors" nur bei Lock-Poison; über C-01 erledigt. |

---

## 6. Performance und Zukunftssicherheit

- **F-01 Sync-Polling (S2):** `start_shared_sync` läuft alle 200 ms, erfasst auf dem UI-Thread **alle Tabs** (`capture_shared_sync_packet` → `snapshot_tab`) und liest im Hintergrund pro Poll `load_space` (vollständige Tab-Payloads) plus `list_spaces` und `changes_since`. ADR 0010 meint "off-thread revision poller". Vorschlag: zuerst nur `SELECT revision` (+ Katalog-Hash) abfragen; Capture nur bei lokalem Dirty-Flag; Ziel-Latenz 250 ms bleibt. Mehrere Fenster multiplizieren die Last.
- **F-02 `synchronous=FULL` + WAL (S3):** Jeder Commit fsynct. Für die seltenen Schreibvorgänge okay; mit F-01 sicherstellen, dass reine Lese-Polls keine Write-Transaktionen (`TransactionBehavior::Immediate`) öffnen (`renew` alle 5 s schreibt immer).
- **F-03 Outbox-Grenze (S3):** `Outbox::take` setzt `output_bytes = 0` beim Drain; in-flight Daten pro Client sind damit bis ≈ 2× `queue_limit` (4 MB) plus Frame-Header. Dokumentation spricht von "1-4 MB".
- **F-04 Daemon-Runtime `current_thread` (S3):** `labonair-host` nutzt eine Single-Thread-Runtime; SSH-Handshakes, Transfers und `retire`-`spawn_blocking` teilen sie. Bei vielen gleichzeitigen SSH-Sessions ist das ein Engpass; Messung fehlt (`docs/performance.md` hat keine Host-Baseline).
- **F-05 Beim Beenden `retire` mit Blocking-Schlaf (S3):** Pro Session bis 2 s Wartezeit in `spawn_blocking`; Ob der `Runtime`-Drop in `main` auf diese Blocking-Tasks wartet, ist nicht geprüft (Plausibel); bei vielen Sessions kann `kill_all` das Daemon-Ende verzögern. Parallelisieren.
- **F-06 `client.list_sessions_cached`** existiert, wird aber in Restore/Recovery-Pfaden nicht genutzt (R-02).
- **F-07 Protokoll-Evolution:** `ListSessions` ohne Request-ID, `Message::Error` ohne Typ (B-01, B-05). Vor dem nächsten Protokoll-Bump zusammen beheben, damit `PROTO_VERSION` nicht mehrfach steigt.
- **F-08 Mehr-Plattform:** `labonair-host` ist `cfg(unix)`; die `dirs`-Pfadunterschiede (P-01) und `SSH_AUTH_SOCK` (B-08) sind die ersten Linux-Stolpersteine.

---

## 7. Command Palette und Kontextaktionen

### K-01 — Inkonsistente Command-ID- und Titelkonventionen (S3, Verifiziert)

- 78 von 237 IDs verwenden `editor.kebab-case` (z. B. `editor.add-cursor`), die übrigen `namespace::PascalCase`. `CommandId::new` fordert `namespace::Action`.
- Fremde/veraltete Namespaces: `zed::OpenKeymap` (Konstante `OpenKeymapJson`), `connections::OpenHosts` (Hosts ist seit ADR 0007 eine Settings-Seite), `settings::OpenShortcuts` (Legacy-Alias), `image_viewer::*` (ADR 0015: Preview ist im Editor aufgegangen), `diff::CopySelection`.
- Konstanten-Präfix ≠ ID-Namespace: `DiffGoToHunk = "editor::GoToHunk"`, `DiffToggleStaged = "git::ToggleStaged"`, `DiffToggleSplit = "editor::ToggleSplitDiff"`, `EditorToggleSearchSelection = "search::ToggleSelection"`.
- `sidebar::Toggle` heißt im Palette "Toggle File Explorer"; die Kategorien mischen `Layout`, `Tab Actions`, `Workspace`, `View`, `Application`, `Source Control` + Titelpräfix `Git:`/`Diff:` (Kategorie und Präfix doppeln sich), "Debug:" liegt in "Application".
- Keymap-Kompatibilität verlangt Aliasliste (`LEGACY_ALIASES`); Migration der IDs ist also nur mit Keymap-Migration möglich (Removal-Bedingung der Aliase im ADR benennen).

### K-02 — Fehlende Commands (S2, Verifiziert: keine Treffer in Providern)

Spaces und Sessions haben keine Palette-Einträge; erreichbar nur über Popover/Settings.

| Vorschlag | Zweck |
|---|---|
| `Space: New…`, `Space: Switch…` (Submenu), `Space: Join…`, `Space: Rename`, `Space: Close/Delete`, `Space: Move Tab to Space…` | ADR 0010 hat Spaces als Kernfeature; Join ist laut Doku "der explizite Weg" nur im Picker. |
| `Terminal: Detach` / `Terminal: Kill Session` (aktuelles Terminal) | Heute gibt es nur "Close", dessen Semantik im Detached-Modus nicht erkennbar ist (R-01). |
| `Terminal: Take Resize Control` | Aktion existiert nur als Banner-Button (`views/terminal.rs`). |
| `Terminal: Reconnect to Host` / `Terminal: Show Host Status` / `Terminal: Open Host Log` | Reattach nur über Banner; Diagnose fehlt (R-03). |
| `Terminal: Remove Exited Background Sessions` | R-03. |
| `Session: Save Now`, `Session: Clear Saved Session` | Persistenzzustand sichtbar/steuerbar machen (R-04/R-05). |
| `Workspace: Toggle Session Restore` (Settings-Toggle-Muster existiert für viele andere Settings) | Konsistenz mit `Toggle*`-Commands. |

### K-03 — Zusammenlegen/Entfernen (S3)

- `terminal::Manage` ("See / Manage Terminals"), `terminal::RecoverBackgroundSessions`, `terminal::RestartBackgroundHost`, `terminal::QuitAndStopAllSessions`: Titel und Verhalten sollten Beziehung zeigen (alle unter "Background Host"-Gruppe), `Recover` kann in `Manage` (mit "Open all") aufgehen, sobald R-01 gelöst ist.
- `tab::Select1..9`, `pane::Resize*`/`Move*`/`Focus*`: je 4–9 Einzel-Commands; parametrisierte Commands (`tab::Select` + Arg) würden die Palette entrümpeln und Keymap-Argumente nutzen (`[action, arg]` existiert bereits seit der SendText-Arbeit).
- Debug-Commands (`debug::*`) sollten nur in Debug-Builds registriert werden (Gallery ist bereits `cfg`-gated; die Dock-Debug-Befehle in `workspace/command_provider.rs:1061-1069` nicht prüfen → verifizieren).

### K-04 — Kontextaktionen (S3, Verifiziert/Vorschlag)

- (Plausibel, Menüs nicht im Detail gelesen) Terminal- und Tab-Kontextmenü scheinen bei gehosteten Sessions keine Einträge zu haben für "Detach", "Kill Session", "Show in Terminals", "Copy Session Info" (Hosts-/Tabs-Menüs kennen den Hosted-Zustand nicht; `is_hosted()` wird nur in Session-IO und Terminal-View genutzt).
- Space-Menü: "Close Space" ist die einzige destruktive Aktion ohne Bestätigung (B-04); Vorschläge: "Move all tabs to…", "Duplicate Space", "Leave Space" (Lease freigeben ohne Löschen).
- Host-Key-Prompt zeigt nur den MD5-Fingerprint (`ssh-transport/src/client.rs:109`, bewusst "exact string users see today"). Zusätzlich SHA-256 (OpenSSH-Standard) anzeigen.

---

## 8. UX/UI, Layout und Aufbau

Nur aus Code/Docs abgeleitet, **nicht visuell geprüft**:

- **U-01** Der "Shared by N views"-Banner (`views/terminal.rs:381`) liegt `absolute` über der ersten Terminalzeile und fängt Mausklicks ab; verdeckt Inhalt (z. B. Prompt). Besser in die Pane-Leiste/Statusleiste verlagern oder platzsparend einklappen.
- **U-02** Quit-Bestätigung per Benachrichtigung ("Quit again within 3 seconds", `bootstrap.rs`) statt Dialog; schwer entdeckbar, zeitbasiert, und die Entscheidung "Sessions beenden/behalten" fehlt im Detached-Modus ganz (Quit detacht still). Ein Dialog mit "Quit (keep sessions)" / "Quit and stop all" / "Cancel" ist konsistent zu ADR 0009 Entscheidung 9.
- **U-03** Tab-Schließen hat im Detached-Modus keinen sichtbaren Unterschied zu App-Modus (R-01). Mindestens Tooltip/Notification "Session läuft im Hintergrund weiter" beim ersten Mal.
- **U-04** `Close Space` ohne Bestätigung und ohne Dirty-Check (B-04).
- **U-05** Spaces-Popover und Space-Menü sind die einzige Navigation für Join; Participants-Anzeige (`participants`) und "Occupied"-Zustand sollten in Palette und Tab-Strip sichtbar sein (K-02).
- **U-06** Fehlerzustände des Shared Workspace ("Shared Workspace unavailable") enden in reinem Toast; kein Retry/"Reparieren"-Button (B-16).
- **U-07** `docs/design-system.md`/CLAUDE.md verlangen UI-Kit-Komponenten, aber `panel-scm` hat 73 und `project_diff`/`sftp` 34/19 literale `px(..)`-Werte, `panel_explorer.rs:126` eine Rohfarbe. Prüfen, ob sie Layout-Konstanten oder Token-Umgehungen sind (nicht einzeln bewertet).
- **U-08** `TODO.md`/`status_bar.rs:107` nennen offene A11y-Lücke (keine Rollen/Accessible Names); Settings-Doku räumt ein, dass GPUI 0.2.2 keine nativen A11y-Rollen hat.

---

## 9. Konfiguration

- **Z-01** `general.sessionRestore = false` (R-04) und `defaultStartupTab = Empty` (B-15) prägen den Erststart; beides nicht in Onboarding/Docs erklärt (Onboarding hat laut ADR 0009 einen Schritt `onboarding.sessions` nur für Host-Modus).
- **Z-02** `terminal.detachedScrollbackLines` wirkt nicht live (B-07); `terminal.sessionHost` gilt nur für neue Sessions (korrekt laut ADR, aber in der UI nicht kenntlich gemacht).
- **Z-03** Zustandsdateien liegen im Config-Verzeichnis (`workspace-layout.json`, `command-palette-recent.json`, `updater-last-check`) neben der benutzerbearbeitbaren `config.json`/`keymap.json` (`~/.config/labonair`). Config sollte nur Nutzereingaben enthalten.
- **Z-04** Es gibt keine Einstellung für Lease-TTL/Sync-Intervall/Orphan-Verhalten (R-01) — sinnvoll als Konstante, aber Orphan-Verhalten (`ask | open | ignore`) wäre eine nutzerrelevante Wahl analog zu `resumeOnRestore`.
- **Z-05** `terminal.resumeCommands` Default `claude → claude --continue` (ADR 0009) vs. Test-Fixture `claude -c` in `settings-content/src/terminal.rs:254`; Default im Code prüfen, damit Docs und Default übereinstimmen.

---

## 10. Sicherheit (Auszug)

- **S-01 Scrollback unverschlüsselt und mit Default-Rechten (S2, Verifiziert):** `terminal-core/src/scrollback.rs` `save_in` legt `<data_dir>/scrollback/` per `create_dir_all` (Default 0755) an, Dateien `0644`. Klartext-Terminalverlauf kann Geheimnisse enthalten (docs/security.md räumt das ein, behauptet aber ein privates 0700-Verzeichnis). Auf Linux-Systemen mit lesbarem `$HOME` für andere Nutzer lesbar. Fix: `0700`/`0600`, gemeinsamer Atomic-Write (C-04).
- **S-02 MCP-Bearer (S3):** nicht zeitkonstanter Vergleich, Origin-/Host-Prüfung unklar, `docs/security.md` nennt fehlende Auth-Integrationstests als offene Lücke.
- **S-03 Host-Key-Anzeige nur MD5 (S3):** siehe K-04.
- **S-04 `keys/`-Verzeichnis (S3):** Schlüsseldateien `0600` (gut), das Verzeichnis `keys/` mit Default-Rechten (`credentials/src/lib.rs` `create_dir_all`).
- **S-05 Daemon-Frame-Limit (S3):** `MAX_FRAME_LEN = 32 MiB` pro Frame, nur Same-UID-Peers; akzeptabel, aber ohne globale Speichergrenze pro Verbindung.

---

## 11. Vorschlag zur Reihenfolge (nur Empfehlung)

1. **Schnelle, risikoarme Fixes ohne ADR:** B-01 (Sink-Fehlerklassen + Resizer-Gate), B-05, B-09/B-10, B-18, D-01/D-05/D-06/D-07/D-10/D-12, S-01, C-01..C-03.
2. **Mit Entscheidung/ADR:** R-01 (Tab-Close/Orphans), P-01 (Datenverzeichnis, inkl. Migration), B-03/B-04 (Space-Lebenszyklus, Quit-Pfad), R-04 (Default `sessionRestore`), P-07 (Updater-Endpoint), K-01/P-03 (Command-ID-Migration mit Keymap-Migrator).
3. **Strukturell:** R-02 + P-04 (asynchroner Host-Control-Vertrag), P-05, F-01, F-07 (ein Protokoll-Bump für B-01/B-05).
4. **Vor Umsetzung reproduzieren (Plausibel):** B-03, B-04, B-06, B-14, B-17, F-01-Messung, K-03 (Debug-Commands).

Nach jeder Änderung die Gates aus CLAUDE.md laufen lassen (`scripts/check.sh`) und UI-nahe Änderungen visuell im laufenden Fenster prüfen; der Detached-Host wurde laut Projekt-Memory noch nie im echten App-Lauf verifiziert (Performance ungemessen).

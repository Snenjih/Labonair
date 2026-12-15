# Spec: Universal command execution (Vertrag und Kern)

Teil 1 von 3. Dieser Teil ist der Vertrag für alle drei Specs und enthält die Pakete UC-0 bis UC-5. Teil 2: [universal-commands-surfaces.md](universal-commands-surfaces.md), Teil 3: [universal-commands-owners.md](universal-commands-owners.md). Sprache der Spec: Deutsch. Code, Kommentare, Commits, ADRs und `docs/` werden auf Englisch geschrieben (CLAUDE.md).

## Steckbrief

| | |
|---|---|
| Status | freigegeben |
| Herkunft | Planungsgespräch 2026-12-10/11, ADR 0005/0011/0012/0016 |
| Abhängigkeiten | Keine externe. Teil 2 und 3 bauen auf UC-0 bis UC-5 auf |
| Berechtigungen | Commits auf dem vorhandenen Branch `r16-session-host-rework`. Kein Push, kein PR, keine Release- oder Packaging-Dateien, kein `open -a Labonair` |
| Standardzustand | Verhalten für Nutzer unverändert. Neu ist nur, was in "Feature-Parität" als Änderung steht |

## Entscheidungen des Nutzers (verbindlich)

1. **Ziel.** Alle Aktionen werden einheitlich an einer Stelle verwaltet. CLI, Lua, Tastatur, Palette, Menü, UI-Klicks und spätere Systeme (MCP) nutzen dieselben Commands und bauen nichts nach. Beides zählt: Automation vollständig und sicher steuerbar, und die UI-Klicks vereinheitlicht.
2. **Was ein Command ist.** Alles, was auch außerhalb der View sinnvoll ist: stabile, serialisierbare Parameter, aufrufbar per Taste oder Skript. View-lokaler Zustand (Auswahl, Aufklappen, Hover, Dialog-Interna), Tippen, PTY-Bytes und Scrollen sind keine Commands.
3. **Entwurf B.** Ein eigener Command-Kern mit typisiertem Scope. Der Dispatcher löst das Ziel auf, prüft die Policy und ruft den Handler asynchron auf. Dieser Entwurf ersetzt die Idee "Handler bekommen `&mut App` und lösen alles selbst".
4. **Neutraler Kern.** Der Kern verwaltet Commands und kennt weder MCP noch andere Verbraucher. Jeder Verbraucher entscheidet selbst, welche Commands er anbietet und wie er sie freigibt. MCP wird später gebaut und nutzt dann diesen Kern. Aus der Idee entfallen: "MCP sieht nur Commands, deren Descriptor sie freigibt" und "`confirm` für CLI/Lua, Bestätigung über Notifications für MCP".
5. **Zwei Aufrufer-Arten.** Der Kern kennt nur `Actor::User` (Klick, Taste, Palette, Menü) und `Actor::Automation` (alles andere). Die SSH-Sperre `block_agent_access` prüft der Kern selbst für jede `Automation`, anhand des aufgelösten Ziels. Freigaben wie die MCP-Tab-Grants bleiben beim Verbraucher.
6. **Rückfragen.** Der Command regelt sie selbst. `User` sieht den Dialog (ADR 0016). `Automation` bekommt `confirmation_required` und kann mit `force: true` wiederholen. Ein pauschales `--confirm` gibt es nicht.
7. **Fehlende Argumente.** Es bleibt ein Command. Mit Argument wird direkt ausgeführt. Ohne Argument bekommt `User` den Picker und `Automation` `bad_args`.
8. **Asynchron.** `dispatch` liefert immer einen Task. Er endet, wenn die Aktion erledigt oder gescheitert ist, nicht erst beim Ende eines gestarteten Programms (dafür gibt es Events und `terminal.wait`). Den Timeout setzt der Aufrufer. Ein Timeout bricht die gestartete Aktion nicht ab.
9. **Abfragen sind Commands** mit `access: Read` und Ergebnis-Schema. Die benannten Control-Methoden, die nur eine Aktion oder Abfrage abbilden, werden gelöscht. Bleiben: `api.list`, `api.describe`, `server.version`, `events.subscribe`, `command.list`, `command.run`, `terminal.wait`.
10. **Guard.** Ändernde Methoden eines Owners sind außerhalb seines Crates nicht aufrufbar (`pub(crate)`), andere Crates müssen über Commands gehen. Innerhalb eines Crates bleibt es eine Review-Regel (offen benannt, kein Test).
11. **Reihenfolge.** ADRs zuerst, dann Kern, dann Pane/Tab/Space, dann Terminal und Editor, dann übrige Owner, dann UI-Klicks und Shell-Adapter. Jede Stufe löscht ihren alten Weg direkt.
12. **Sicherheitsschalter und Secrets.** Commands nehmen nie Passwörter, Passphrasen oder Tokens an oder geben sie zurück. Für Sicherheitsschalter (`block_agent_access`, `general.controlSocket`, MCP-Einstellungen und -Freigaben) gibt es keine Commands. Die Registry kennt kein `user_only`-Flag.
13. **Crates.** `labonair-commands-core` (Typen ohne UI) und `labonair-commands` (Registry und Dispatch) ersetzen `command-palette-core` und `command-palette-runtime`. Die 154 zentralen `CommandId`-Konstanten wandern zu ihren Ownern.
14. **Palette-Zeilen.** Eine Untermenü-Zeile ist "Command-ID plus Argumente und optionales Ziel". `PaletteAction` und `PaletteActionHandlerRegistry` entfallen. Nur die Live-Vorschau bleibt ein kleiner eigener Callback. Zielgebundene Zeilen (zum Beispiel `editor::GoToLine`) tragen das öffentliche Ziel explizit bis zum Dispatcher.

## Regeln für den ausführenden Agent

- Lies zuerst `CLAUDE.md`, `.cstack/project.md`, ADR 0005, 0011, 0012, 0016 und diese Spec. Fakten über den Code stehen unter "Ist-Stand"; prüfe jede, auf die du dich verlässt, am Code nach.
- Ein Paket pro Agent, in Reihenfolge. Fertig ist ein Paket erst, wenn seine "Fertig, wenn"-Zeilen ausgeführt wurden und ihre Ausgabe das Erwartete zeigt. "Kompiliert" beweist kein Verhalten.
- Der alte Weg wird im selben Paket gelöscht, in dem der letzte Aufrufer migriert wird. Ausnahme ist nur der benannte Übergangszustand (Abschnitt "Übergang").
- Keine Rückwärtskompatibilität, keine Migrationen, keine Altnamen-Aliase (ADR 0014, `CLAUDE.md`). Keine Kommentare, die Code oder Historie erzählen. Keine Task-IDs im Code (`UC-12` o. ä. gehört nur in Commit-Nachrichten).
- Kein `unwrap()` für vorhersehbare Fehler, nie den GPUI-Vordergrund-Thread blockieren (I/O über `cx.background_executor()`, Tokio oder `spawn_blocking`).
- Checks nie abschwächen: keine Tests löschen oder überspringen, keine Lint-Regel abschalten, kein `#[allow]` ohne `reason = "..."`. Ein Test, der durch die Migration ungültig wird, wird auf das neue Verhalten portiert, nicht gelöscht. Seine Szenarien bleiben erhalten.
- Tests: Jedes in "Fertig, wenn" genannte Szenario ist ein eigener Test mit dem genannten Namen (kein Szenario in einer Schleife). Der Agent trägt die Zeilen aus `cargo test -p <crate> -- --list` für diese Tests ins Protokoll. Neue Tests nutzen `labonair_commands::test_support` (UC-3b).
- Paketkennungen ohne Buchstaben in "Ist-Stand"-Tabellen, Abdeckung und Protokoll (z. B. UC-12) bezeichnen die ganze Gruppe (UC-12a bis UC-12d).
- ADR vor Code: Wer Architektur, Crate-Grenzen, Protokoll oder einen öffentlichen Vertrag ändert, aktualisiert zuerst den ADR (nur was heute gilt, keine `Superseded`-Notizen, alle `ADR NNNN`-Zitate im selben Zug korrigieren).
- Fix → Guard: Jede neu entdeckte Fehlerklasse bekommt einen Test oder eine `scripts/lint-repo.py`-Regel, eingetragen in `docs/lint-rules.md`.
- Es laufen keine zwei Cargo-Builds gleichzeitig im Repo (geteilter `target`-Ordner). Parallele Agents sind nur für lesende Arbeit erlaubt.
- Das Working Tree gehört auch dem Nutzer. Vor dem ersten Edit `git status` notieren. Commits enthalten nur die eigenen Dateien (`git add <Pfade>`, nie `-A`). Kein Push, kein Branch-Wechsel, keine Worktrees.
- Nach jedem Paket: `cargo fmt --check`, `cargo check --workspace --all-targets`, `cargo clippy -p <geänderte Crates> --all-targets -- -D warnings`, die gezielten Tests des Pakets, bei Abhängigkeitsänderungen `scripts/check-crate-deps.sh`, immer `python3 scripts/lint-repo.py`. Die volle Suite `scripts/check.sh` startet nur der Orchestrator.
- UI-Änderungen: es gibt keine automatische UI-Verifikation. Der Agent trägt, was nur ein Mensch prüfen kann, in `docs/tasks/native-verification.md` ein und behauptet keine visuelle Prüfung.

## Ziel

**Problem.** Heute gibt es mehrere Wege, dieselbe Aktion auszulösen: Der Shell-Adapter (`CommandDispatcher.commands`), Owner-Handler, `run_control_action`/`control_request` für sieben abgefangene Namen (fünf ohne Descriptor), `notification::Push` im Shell-Code, `PaletteAction` mit eigener Registry, 23 benannte Control-Methoden mit eigenen Parsern, rund 600 UI-Klick-Stellen, die Owner-Methoden direkt aufrufen, und ein zweiter Toggle-Mechanismus für Einstellungen. Handler sind synchron, brauchen ein `Window`, lösen ihr Ziel selbst auf (89 von etwa 130 nutzen `&mut Window`, meist nur für `window.focus`) und laufen innerhalb eines `AppShell`-Updates, was Workarounds gegen "already being updated" nötig macht (`is_shell_routed`, doppeltes `cx.defer`, `KeystrokeInFlight`). Die SSH-Sperre hängt an einer Namensliste (`automation_access.rs`, Übergangslösung nach dem Fix vom 2026-12-10) statt am Ziel. Abfragen wie `tab.list` umgehen sie.

**Ergebnis.** Eine Registry, die Descriptor und Handler zusammen hält. Ein Dispatcher mit fester Pipeline (validieren → Ziel auflösen → Sperre prüfen → Handler). Alle Front Ends rufen ihn. Die genannten Zweitwege sind gelöscht.

**Grundsätze** (gelten überall):
- Jeder Zustand hat einen Besitzer, jede Aufgabe einen Weg. Ein Aufrufer weiß nur Command-ID, Argumente und Ziel.
- Ungültige Zustände nicht darstellbar machen. Validieren an der Systemgrenze (Dispatcher), innen den Typen trauen.
- Ein Handler löst nie "den Fokus" selbst auf. Der Dispatcher liefert ein aufgelöstes Ziel.
- Ein Handler läuft nie innerhalb eines anderen Updates (Invariante I1).
- Der Kern enthält keine Policy für einzelne Verbraucher (Invariante I2).

**Nicht-Ziele.**
- MCP an Commands anbinden. Eigenes Vorhaben beim MCP-Ausbau; die sechs MCP-Tools und die Tab-Grants bleiben unverändert.
- Ein generisches `settings::Set {key, value}`. Es würde Sicherheitsschalter erreichen (Entscheidung 12). Es bleibt bei expliziten Einstellungs-Commands.
- Das Ergebnis von `user::`-Lua-Aktionen abwarten. Sie bleiben "queued" (siehe Randfälle).
- Filtern von `events.subscribe` für gesperrte Hosts und `lab.exec`. Eigene Aufgabe, wird in `docs/tasks/` eingetragen (UC-39).
- Neue Oberflächen, neue Shell-Chrome, neue Einstellungen.
- Die festen Tastenkürzel außerhalb von `keymap.json` (`cmd-s`, `cmd-,`, `cmd-q`, …, `menu.rs:292`). Sie bleiben.

## Ist-Stand (nichts doppelt bauen)

Pfade relativ zum Repo-Wurzelverzeichnis. Stand 2026-12-11, Branch `r16-session-host-rework`, Working Tree sauber.

| Pfad | Was dort liegt | Was damit geschieht |
|---|---|---|
| `crates/command-palette-core/src/` (1836 Zeilen) | `CommandId` (154 Built-in-Konstanten, Ratchet-Grenze 156, `command_id.rs:120-281`), `CommandDescriptor` (`lib.rs:98`), `ArgSchema`/`ArgSpec` (`args.rs`), `CommandRegistry`, `CommandProvider`, `CommandInvocation/Origin/Target/Error/Result` (`invocation.rs`), Submenu-Typen und `PaletteAction` (`submenu.rs`), `keystroke_tokens` | Aufgeteilt (UC-1): Identität, Args, Descriptor, Fehler → `labonair-commands-core`. Submenu und Palette-Typen bleiben als schlankes `labonair-command-palette-core` |
| command-palette-runtime (crates/command-palette-runtime/src, entfernt) (551 Zeilen) | `CommandHandlerRegistry` (sync, `Rc`), `PreparedCall`, `PaletteActionHandlerRegistry`, `RuntimeCommands`, `KeybindDisplay`, `PaletteWorkspace` | Wird `labonair-commands` (UC-1/UC-3). `PaletteActionHandlerRegistry` entfällt (UC-31) |
| `crates/shell/src/commands.rs` (728) | `CommandDispatcher` (Metadaten + Owner-Handler + Shell-`CommandFn`-Liste), `invoke_command`, `dispatch_command(_with)`, `run_control_command`, `is_shell_routed`, `attach_action_handlers` (`on!`-Liste, ~45 Einträge) | Wird dünn (UC-4, UC-32, UC-33) |
| `crates/shell/src/bootstrap.rs` (1586) | Control-Schleife `bootstrap.rs:861-1090` (ein sequenzieller Task, `ControlAction::{Run,RunLua,List,ConfigCheck,ReloadConfig}`), `ScriptCommandClient`, `ShellDispatch`, Palette-Handler-Registrierung `:1171-1203` | Pro Anfrage ein Task mit Timeout (UC-4). `List/ConfigCheck/ReloadConfig` entfallen (UC-16/17) |
| `crates/workspace/src/command_provider.rs` (1692), `command_args.rs` (602), `command_exec.rs` (896), `command_ids.rs` | Descriptoren, 43 Plain-Handler (`register!`), 15 Typed-Handler, `WorkspaceRequest`, `run_request`, `resolve_pane`, `target_pane`, `run_control_action`, `control_request`, `control_list`, `interactive()` | Siehe Teil 2 |
| Workspace host-reach table | Reach-Tabellen (PANE, ACTIVE_TAB, HOST_ARGUMENT, REFUSED, NOTHING) | Bleibt für nicht migrierte Commands. Gelöscht in UC-33 |
| `crates/terminal/src/command_provider.rs` | 17 Plain-Handler über `TerminalCommandTarget` (20-Methoden-Adapter in Workspace) | Teil 2 (UC-14) |
| `crates/editor/src/command_provider.rs`, `command_ids.rs` (80 Ids) | Descriptoren; Handler in `workspace::register_editor_handlers`, verwirft `EditorCommandDispatchResult` | Teil 2 (UC-15) |
| `crates/control/src/lib.rs` (1062), `crates/*/src/control_methods.rs` (workspace, terminal, settings, keymap, notifications, command-palette) | Protokoll plus 23 benannte Methoden | Teil 2 (UC-16/17) |
| `crates/cli/src/lib.rs` (1733) | Subcommand → Methode; ruft die nicht existierende Methode `wait` (Fehler, `lib.rs:250,359,469`) | Teil 2 (UC-16) |
| `crates/scripting` (`lib.rs` 2506, `host_calls.rs`) und `crates/app/src/main.rs:361-448,577-700` | `lab.invoke` → `command.invoke` → `ControlAction::RunLua`; Pump awaitet inline | Teil 2 (UC-18) |
| `crates/mcp-server`, `crates/mcp-core` | Sechs Tools, Grants, eigene SSH-Prüfung; kein Bezug zur Command-Registry, `CommandOrigin::Mcp` wird nirgends gebaut | Unverändert |
| `crates/keymap/src/{adapter,runtime,file}.rs`, `crates/shell/src/{menu,keymap_loader}.rs` | Bindungen, `command_for_action`, `command_among`, `action_for` (50-Arm-Match), `RunRegisteredCommand`, `action_origin` | Teil 3 (UC-32) |
| `crates/command-palette/src/` | Palette-UI, `PaletteEvent::{Run,Action}`, `sync_preview`/`end_preview` (`view.rs:398-428`), Settings-Toggle-Lesen (`settings_read.rs`) | Teil 3 (UC-31) |
| `crates/settings/src/command_provider.rs` | `BOOL_TOGGLES` (echte Commands) und `toggle_setting_bool` (zweiter Mechanismus), `set-choice` als `PaletteAction` | Teil 3 (UC-20) |

**Befunde (Reihenfolge nach Wirkung).**
1. SSH-Sperre: Der Fix vom 2026-12-10 schließt die Lücke per Namensliste. Die Liste bleibt eine Fehlerquelle, bis das Ziel die Reichweite bestimmt (UC-3, UC-10).
2. `tab.list` liefert `cwd` und `processTitle` für SSH-Tabs gesperrter Hosts (`command_exec.rs:~396-410`), `terminal.wait` prüft die Sperre nicht (`terminal/src/control_methods.rs`).
3. `command.list` und `keymap.list` sind nach dem ersten Einschalten veraltet: `ControlServerManager::set_enabled` kehrt bei gleichem Zustand früh zurück (`control/src/lib.rs:494-496`) und verwirft den neuen Snapshot. `user::`-Commands erscheinen nie.
4. Die CLI ruft `wait` statt `terminal.wait` (`cli/src/lib.rs:250,359,469`); `labonair wait` und `run --wait` scheitern mit `method_not_found`.
5. Der Lua-Pump (`app/src/main.rs:577-700`) awaitet `command.invoke` inline. Ein langsamer Command blockiert alle anderen Lua-Host-Anfragen. Die Control-Schleife ist sequenziell und hat keinen Timeout.
6. `AskAboutSelection` (`workspace.rs:125`) ist deklariert, hat aber keinen Listener.
7. Die Einstellungen kennen zwei Toggle-Wege (`BOOL_TOGGLES` und `toggle_setting_bool`).
8. Editor-Handler verwerfen das Ergebnis (`NoActiveEditor` wird `Ok`).
9. `panel-scm` bestätigt Verwerfen/Force-Push mit `PendingConfirm` im Panel statt mit `confirm_dialog` (ADR 0016); `panel-snippets` löscht ohne Bestätigung.

## Architektur

### Crates

```
labonair-commands-core   (neu, aus command-palette-core)   serde_json; kein gpui
  CommandId, Access, Scope, HostReach, Actor, CommandTarget, ResolvedTarget, HostAccess,
  ArgSchema/ArgSpec/ArgSemantics, ResultSchema, CommandDescriptor, CommandError(+Code),
  CommandRegistryError, CommandContext, CommandIcon, DefaultBinding, keystroke_tokens
labonair-commands        (neu, aus command-palette-runtime) gpui, commands-core, tracing
  Commands (GPUI-Global: Registry mit Descriptor+Handler), Call, Handler,
  dispatch / dispatch_user, TargetResolver, HostAccessSource, CommandServices,
  Runtime-Commands (user::, ext_<id>::), PreviewHandlerRegistry
labonair-command-palette-core (bleibt, schlank)            commands-core
  SubmenuDescriptor/Item/Action/Snapshot/Provider/Registry, PaletteWorkspace,
  PaletteTabRow, KeybindDisplay
```

Abhängigkeitsrichtung: `commands-core` ← `commands` ← Owner-Crates (`workspace`, `terminal`, `editor`, `hosts-ui`, …) ← `shell`. `keymap`, `control`, `cli`, `scripting` hängen nur von `commands-core` ab. Die Policy-Quelle (`HostAccessSource`) und die Zielauflösung (`TargetResolver`) sind Traits in `commands`; Implementierungen kommen von `workspace` (Resolver) und `shell` (Host-Store), kein Owner-Crate hängt von `shell` ab. `commands` hängt weder von `notifications` noch von `workspace` ab: Fehlerberichte laufen über einen vom Shell installierten Sink.

### Datenfluss

```
 Klick / Taste / Palette / Menü ──► dispatch_user(id,args,target)  ─┐ Actor::User
 CLI / Socket / Lua            ──► dispatch(id,args,Automation,t)   ─┤ Actor::Automation
                                                                     ▼
   1 Lookup + Argumente validieren (ArgSchema, Ziel-Regeln des Scopes)       [synchron, ohne Entity-Zugriff]
   2 cx.spawn: ab hier läuft nichts innerhalb eines fremden Updates          (I1)
   3 Automation: HostAccess-Snapshot laden (Hintergrund-Thread, fail-closed)
   4 TargetResolver.resolve(scope, target, host_reach) → ResolvedTarget{hosts}
   5 Automation: jedes Host in resolved.hosts und jedes HostId-Argument erlaubt? sonst denied
   6 erneut auflösen, Hosts ⊆ geprüfte Hosts, sonst unavailable (Ziel hat gewechselt)
   7 cx.update(|cx| handler(call, cx)) → Task<CommandResult> abwarten   (Owner-Arbeit läuft losgelöst)
   8 Ergebnis; dispatch_user meldet Fehler an den Sink (Cancelled bleibt still)
```

### Ausführungsvertrag des Handlers

Der Dispatcher-Task ruft den Handler über `cx.update(|cx| handler(call, cx))` (`AsyncApp`) und wartet auf den zurückgegebenen Task. Der Handler darf nur Arbeit starten (`cx.spawn`, `oneshot`, Entity-Updates) und gibt einen Task zurück, der auf das Ergebnis wartet; er hält keine Entity-Leihe über ein `await`. In einem `AsyncApp`-Task liefert `entity.update(cx, ..)` ein `Result`; ein verworfenes Entity wird `unavailable` ``"<owner> is gone"``. Muster für einen Handler, der ein Fenster braucht (z. B. Fokus): `cx.update_window(handle, |_, window, cx| ..)` mit `call.window`. `HostAccessSource::snapshot` läuft auf dem Hintergrund-Executor und fasst keine `&App`-Referenz. Tests nutzen `cx.run_until_parked()`.

### Besitz

- `Commands` (eine Registry) besitzt Descriptor und Handler gemeinsam. Ein Descriptor ohne Handler ist nicht darstellbar: `register(descriptor, handler)` ist der einzige Weg. Descriptor-Definitionen dürfen in UI-freien Owner-Crates liegen (z. B. `labonair-hosts`), registriert werden sie von dem Crate, das den Handler besitzt (`hosts-ui`). Das Composition Root ruft pro Owner `register(&mut Commands, deps)`.
- Der Workspace besitzt die Zielauflösung (öffentliche Ids, Labels, Positionen, Id-Suffixe) und die Hosts hinter einem Ziel.
- Der Shell besitzt die Policy-Quelle (Host-Store), das Hauptfenster-Handle und den Fehler-Sink.
- Jeder Owner besitzt seine Commands, Argumentformen, Ergebnisformen und Bestätigungen. Benannte Ausnahme: Die Editor-Handler registriert `labonair-workspace` (es besitzt die Auflösung des Editors); die Descriptoren bleiben im Editor-Crate. `labonair-hosts` liefert nur Zeichenketten (`AgentAccessRows`), das Shell baut daraus `HostAccess`; `hosts` hängt nicht von `commands-core` ab.

### Invarianten

- **I1.** Ein Handler startet nie innerhalb eines Entity-Updates des Aufrufers. Der Dispatcher führt Schritte 2 bis 7 in einem eigenen GPUI-Task aus. Damit entfallen `is_shell_routed`, der `menu::CommandPalette`-Sonderweg und die Defer-Workarounds in den Handlern.
- **I2.** `labonair-commands(-core)` kennt keinen Verbraucher. Es gibt weder `Origin::Mcp` noch `user_only`, `exposed` oder `mcp`-Felder.
- **I3.** Handler haben keinen `&mut Window`-Parameter. Wer ein Fenster braucht, nimmt `call.window` (aus dem Hauptfenster-Global) und ruft `cx.update_window`. Commands mit `Scope::Window` bekommen `unavailable`, wenn kein Fenster existiert.
- **I4.** Gestartete Owner-Arbeit hängt nicht am zurückgegebenen Task. Der Task wartet nur auf das Ergebnis (typisch ein `oneshot`). Ein verworfener Task (Timeout, Lua-Budget) bricht nichts ab.
- **I5.** Das Primärziel kommt aus `call.target`, nie aus "aktiv". Commands, die Geschwister betreffen, deklarieren ihre Host-Reichweite mit `HostReach`; der Dispatcher autorisiert jeden betroffenen Host. Fokus verschiebt sich nur, wenn ein Argument es verlangt.
- **I6.** Die SSH-Sperre wird für `Automation` immer geprüft und fail-closed: Fehler beim Lesen, fehlende Host-Zeile oder gesperrter Host ergeben `denied`.

### Verworfene Varianten

- **A, Handler lösen alles selbst (Idee wie geschrieben).** Behält Zielauflösung und SSH-Prüfung in jedem Handler, 130 Wiederholungen der Fokus-Logik und die Re-Entrancy-Fallen.
- **Metadaten und Handler getrennt halten** (heutiger Zustand, `CommandProvider` + `CommandHandlerRegistry`). Erzeugt Handler-lose Descriptoren (Navigator) und die Shell-Adapter-Tabelle mit `assert_eq!` zwischen Provider und Adapter.
- **Generisches `settings::Set`.** Siehe Nicht-Ziele.
- **`Origin` mit sechs Werten beibehalten.** Der Kern braucht nur den Unterschied Mensch/Automation. Key-vs-Menü-Erkennung (`KeystrokeInFlight`) entfällt.
- **Policy-Flags im Descriptor (`exposed`, `user_only`).** Verbraucher-Wissen im Kern (I2).

## Sicherheitsregeln

1. Automation erreicht einen Host nur, wenn er in `HostAccess` bekannt und nicht gesperrt ist. Ziel-Hosts (`resolved.hosts`) und Argumente mit `ArgSemantics::HostId/HostIds` werden vor dem Handler geprüft.
2. Der Snapshot wird pro `Automation`-Aufruf frisch gelesen (nicht gecacht). Lesefehler, Join-Fehler und fehlende Zeile ergeben `denied`.
3. Listen-Commands (`space::List`, `tab::List`, `pane::List`) geben für gesperrte oder unbekannte Hosts keine `cwd`, `processTitle` oder Host-Ids heraus (Handler filtert mit `call.hosts.allows(..)`). Zeilen und Ids bleiben sichtbar.
4. Kein Command akzeptiert oder liefert Passwort, Passphrase, Token, Secret oder Zugangsdaten. Ein Test über die Registry weist Argument- und Ergebnis-Schema-Namen mit diesen Wörtern ab.
5. Für `block_agent_access`, `general.controlSocket` und MCP-Einstellungen/-Freigaben existiert kein Command. Ein Test hält eine ausdrückliche Namensliste dieser Schalter gegen alle Ids und Argumentnamen.
6. `confirmation_required` ist kein Sicherheitsmechanismus gegen Skripte (`force: true` genügt), sondern Schutz vor Versehen. Die Vertrauensgrenze bleibt wie in ADR 0011/0012: Prozesse desselben OS-Users. Der ADR sagt das ausdrücklich.
7. Fehlermeldungen und Logs enthalten keine Argumentwerte von Commands mit `ArgSemantics::Input` (getippter Text) oder Programm-Argv.

## Datenmodell

Gekürzt, Herkunft: bestehende Typen in `command-palette-core`; **neu** ist markiert.

```rust
// labonair-commands-core

pub enum Access { Read, Change, Destructive, Execute, Unclassified /* Übergang */ }   // neu
pub enum Scope  { App, Window, Space, Tab, Pane, Terminal, Editor, Unclassified }      // neu
pub enum HostReach { Target, PaneSiblings, TabSiblings, SpaceContents }                                // neu
pub enum Actor  { User, Automation }                                                   // neu, ersetzt CommandOrigin

pub struct CommandTarget { pub space: Option<String>, pub tab: Option<String>, pub pane: Option<String> } // unverändert
pub struct ResolvedTarget {                                                            // neu
    pub space: Option<String>, pub tab: Option<String>, pub pane: Option<String>,   // öffentliche Ids
    pub hosts: Vec<String>,                                                           // SSH-Hosts hinter dem Ziel
}
pub struct HostAccess { /* known, blocked */ }                                         // neu
impl HostAccess { pub fn unrestricted() -> Self; pub fn allows(&self, host: &str) -> bool /* bekannt && !gesperrt */ }

pub struct ResultSchema(serde_json::Value);                                            // neu, JSON Schema
pub struct PreviewRequest { pub owner: &'static str, pub kind: &'static str, pub args: Vec<String> } // neu
pub enum Decision { Confirmed, Cancelled }                                             // neu
pub enum ArgSemantics { Plain, Argv, Input, HostId, HostIds }                          // HostId(s) neu
pub struct ArgSpec {
    pub name: String, pub kind: ArgKind, pub optional: bool, pub description: String,
    pub semantics: ArgSemantics, pub enum_values: Option<Vec<String>>,
    pub enum_error_prefix: Option<String>,
} // optional string enum is exported and checked by ArgSchema

pub struct CommandDescriptor {
    pub id: CommandId, pub title: String, pub section: String,
    pub aliases: Vec<String>, pub search_terms: Vec<String>, pub icon: CommandIcon,
    pub contexts: Vec<CommandContext>, pub default_bindings: Vec<DefaultBinding>,
    pub palette_hidden: bool,
    pub args: ArgSchema,
    pub result: ResultSchema,        // neu
    pub access: Access,              // neu
    pub scope: Scope,                // neu
    pub host_reach: HostReach,       // neu: zusaetzlich betroffene Ziele fuer die SSH-Sperre
    pub target_required: bool,       // neu: Ziel muss ausdrücklich angegeben werden
    pub confirms: bool,              // neu: kann nachfragen; fügt das Argument `force` hinzu
    // entfällt: submenu
}

pub enum CommandErrorCode {
    BadArgs, NoTarget, AmbiguousTarget, Unavailable, Denied, Failed,
    ConfirmationRequired, Cancelled,                                                   // neu
}
```

```rust
// labonair-commands

pub struct Call {
    pub args: Value,                 // validiert, immer ein Objekt, `force` entfernt
    pub actor: Actor,
    pub target: ResolvedTarget,
    pub window: Option<AnyWindowHandle>,
    pub force: bool,
    pub hosts: HostAccess,           // unrestricted() für User
}
pub type Handler = Rc<dyn Fn(Call, &mut App) -> Task<CommandResult>>;

pub struct Commands { /* Registry; GPUI Global; Revision-Zähler */ }
impl Commands {
    pub fn register(&mut self, d: CommandDescriptor, h: Handler) -> Result<(), CommandRegistryError>;
    pub fn register_runtime(&mut self, source: &str, d: CommandDescriptor, h: Handler) -> Result<(), CommandRegistryError>;
    pub fn replace_runtime(&mut self, source: &str, items: Vec<(CommandDescriptor, Handler)>) -> Result<(), CommandRegistryError>; // atomar
    pub fn remove_source(&mut self, source: &str);
    pub fn descriptor(&self, id: CommandId) -> Option<&CommandDescriptor>;
    pub fn descriptor_by_name(&self, name: &str) -> Option<&CommandDescriptor>;
    pub fn descriptors(&self) -> &[CommandDescriptor];
    pub fn revision(&self) -> u64;
}
pub fn dispatch(cx: &mut App, id: CommandId, args: Value, actor: Actor, target: CommandTarget) -> Task<CommandResult>;
pub fn dispatch_user(cx: &mut App, id: CommandId, args: Value);   // Task losgelöst, Fehler → Sink, Cancelled still

pub trait TargetResolver { fn resolve(&self, scope: Scope, target: &CommandTarget, required: bool, host_reach: HostReach, cx: &App) -> Result<ResolvedTarget, CommandError>; }
pub trait HostAccessSource { fn snapshot(&self, cx: &App) -> Task<Result<HostAccess, String>>; }
pub struct CommandServices { pub resolver: Option<Rc<dyn TargetResolver>>, pub host_access: Option<Rc<dyn HostAccessSource>>,
                             pub error_sink: Option<Rc<dyn Fn(&CommandDescriptor, &CommandError, &mut App)>>,
                             pub main_window: Option<AnyWindowHandle> }   // Global; fehlende Teile ergeben `unavailable`
pub fn decision_channel() -> (DecisionSender, DecisionReceiver);       // verworfener Sender = Decision::Cancelled
pub struct PreviewHandlerRegistry { /* (owner, kind) -> Fn(&PreviewRequest, &mut App) */ }
```

`CommandId` bleibt `Copy` über `&'static str` (ADR 0005 Punkt 1/15). Id-Form `^[a-z_]+::[A-Z][A-Za-z0-9]*$` bleibt. `Unclassified` existiert nur im Übergang (Abschnitt "Übergang").

### Einstufung (Access und Scope)

| Access | Regel | Beispiele |
|---|---|---|
| `Read` | Liefert Daten, ändert nichts (auch keine UI) | `pane::List`, `pane::Capture`, `keymap::List`, `config::Check` |
| `Change` | Ändert App-, UI-, Datei- oder Einstellungszustand wiederherstellbar | `view::ToggleZenMode`, `tab::Rename`, `settings::OpenUserJson`, Splits, Fokus |
| `Destructive` | Kann ungespeicherte oder nicht wiederherstellbare Daten oder Sitzungen vernichten | `tab::Close`, `pane::Close`, `space::Close`, `terminal::KillSession`, Verwerfen, Force-Push, Löschen |
| `Execute` | Startet ein Programm, sendet Eingabe an einen Prozess oder verbindet zu einem Host | `pane::SendText`, `pane::SendKey`, `tab::NewTerminal` mit argv/input, `tab::NewSsh`, `snippets::Run` |

| Scope | Regel |
|---|---|
| `App` | Kein Ziel. Ein explizites Ziel ergibt `unavailable` |
| `Window` | Braucht das Hauptfenster; kein Ziel |
| `Space` / `Tab` / `Pane` | Ziel aus `target`, sonst aktiv/fokussiert; Layout- und Navigationscommands |
| `Terminal` | Wie `Pane`, das Ziel muss ein Terminal-Pane sein, sonst `unavailable` |
| `Editor` | Wie `Pane`, das Ziel muss ein Editor sein; ohne Ziel der fokussierte Editor, sonst ein Editor des aktiven Tabs (heutige `ActiveTab`-Reichweite) |

Bei Zweifel gilt die höhere Stufe (Destructive vor Change, Execute vor Change) und der engere Scope.

## Verhalten

**V1 Pipeline.** Reihenfolge wie im Datenfluss. Jeder Schritt, der scheitert, beendet den Task mit dem Fehler; spätere Schritte laufen nicht.
1. Unbekannte Id → `unavailable` ``"unknown command `<id>`"``.
2. `args` muss ein Objekt oder `null` sein; unbekannte Namen → `bad_args`; `null` heißt "fehlt" für optionale (heutige `ArgSchema::validate`-Regeln, `args.rs:183`). `force` ist nur bei `confirms` erlaubt (Boolean) und wird aus `call.args` entfernt.
3. Scope `App`/`Window` mit explizitem Ziel → `unavailable` ``"`<id>` does not accept an explicit target"``. `target_required` ohne Ziel → `no_target`.
4. Kein Handler (nur Runtime-Commands nach `remove_source`) → `unavailable` ``"`<id>` cannot be run here"``.
5. Passt ein validiertes Argument nicht in die Argumentstruktur des Handlers → `bad_args`.

**V2 Actor.** Klick, Taste, Palette, Menü → `User`. Control-Socket, CLI, Lua (`lab.invoke`, Handle-Methoden) → `Automation`. Das Settings-Fenster ruft als `User`. Es gibt kein `Origin`.

**V3 Sperre (Automation).** Snapshot laden. Ist es nicht ladbar → `denied` ``"could not verify SSH host access policy: <Fehler>"``. Danach Schritte 4 bis 6. Ein gesperrter oder unbekannter Host → `denied` ``"automation access is blocked for this SSH host"``. Wechselt das Ziel zwischen Schritt 4 und 6 auf einen ungeprüften Host → `unavailable` ``"the command target changed while access was checked"``.

**V4 Bestätigung.** Commands mit `confirms` fragen nach, wenn der Zustand es verlangt (laufender Prozess, ungespeicherter Buffer, Sitzungen, Einstellung `confirm_close_terminal_tab`). `User`: der Owner hält den Pending-Zustand und zeigt `confirm_dialog` (ADR 0016); der Task wartet auf die Entscheidung. Bestätigt → Handler führt aus. Abgebrochen → Fehler `cancelled` (Front Ends zeigen nichts). `Automation` ohne `force` → `confirmation_required` ``"<Grund>; pass force: true to proceed"``. `Automation` mit `force: true` führt ohne Rückfrage aus. Ohne Rückfragegrund ignorieren alle Actors `force`.

**V5 Fehlende Argumente.** Der Owner entscheidet im Handler: `User` ohne `path`/`host`/… bekommt den Picker (Task wartet auf das Ergebnis oder ist beendet, wenn der Picker offen ist: festgelegt pro Command in Teil 2/3), `Automation` bekommt `bad_args` ``"`<name>` is required"``.

**V6 Fehlerbericht.** `dispatch_user` ruft bei Fehler den Sink mit Titel des Commands und Fehler (Notifications-Eintrag wie heute `dispatch_command_with`). `cancelled` wird ignoriert. `dispatch` gibt den Fehler dem Aufrufer.

**V7 Timeout und Abbruch.** Der Dispatcher hat keinen eigenen Timeout. Aufrufer verwerfen den Task: das Control-Protokoll nach `timeoutMs` (Standard 30 000, Bereich 1 bis 600 000, Antwort `timeout`), Lua nach dem Callback-Budget (ADR 0012). Nach Verwerfen laufen Owner-Aktionen weiter (I4).

**V8 Runtime-Commands.** `user::Name` und `ext_<id>::Name` wie ADR 0005 Punkt 15/16. `replace_runtime(source, …)` ist atomar. Der Revision-Zähler steigt bei jeder Änderung; Palette, Keymap, Keymap-Editor und `command.list` lesen live (`cx.observe_global::<Commands>`).

**V9 `command.list`.** Liefert zur Anrufzeit alle Descriptoren: `{command, title, section, contexts, args (JSON Schema), result (JSON Schema), access, scope, targetRequired, confirms, palette}`.

**V10 Ids.** Owner definieren ihre Ids in einer `command_ids`-Datei (`CommandId::new("ns::Action")`). `CommandId::from_action_name` entfällt in UC-33; die Auflösung eines Namens läuft über `Commands::descriptor_by_name` (Shell) bzw. über die Descriptor-Liste (Keymap). Die Ratchet `builtin_constant_count_only_decreases` sinkt mit jeder Migration und fällt in UC-33 zusammen mit der Tabelle weg.

**V11 UI-Abläufe.** Öffnet ein Command einen Picker, eine Palette-Seite oder eine Benachrichtigung statt eine Aktion auszuführen, endet der Task, sobald die Oberfläche angezeigt ist; das Ergebnis ist `null`.

**V12 Fehlercodes.** Eine benannte Entität, die es nicht gibt (Theme, Host, Snippet, Transfer, Forward, Tab, Pane, Space, Sitzung): `no_target`. Ein ungültiger Wert (Enum, Bereich, Format, Sprache, Einstellungsname, leere Pfadliste): `bad_args`. Ein Command, das hier nicht laufen kann (kein Repository, falscher Pane-Typ, getrennte Sitzung, kein Fenster): `unavailable`. Ein Argument, das die Validierung besteht, aber nicht in die Argumentstruktur des Handlers passt: `bad_args`.

**V13 Ergebnisformen.** Commands ohne Nutzdaten liefern `null`. Erzeugende Commands liefern ein Objekt mit den Ids. Die Formen stehen in Teil 2 (Datenmodell) und Teil 3 (P10).

## Einstellungen

Keine neuen Einstellungen. Bestehende bleiben (`general.controlSocket`, `confirm_close_terminal_tab`, `confirm_quit_with_active_sessions`, `commandPalettePersonalizeSearch`, Keymap).

## Einstiege

Unverändert für Nutzer: Palette (`cmd-p`), Tastatur (`keymap.json`, Argumente als `["ns::Action", {…}]`), Menü, UI-Klicks, `labonair do`, `labonair api call command.run`, Lua `lab.invoke`/`lab.action`. Der Kern ist nur über `labonair_commands::{dispatch, dispatch_user}` erreichbar.

## Berechtigungen, Datenschutz, Leistung

- Berechtigung: wie Sicherheitsregeln. Kein neuer Netzwerkzugriff, keine neue Datei.
- Leistung: Pipeline-Overhead ohne Handler unter 1 ms (Lookup O(1), kein Klonen der Registry pro Aufruf). Der Host-Snapshot (eine Abfrage der `hosts`-Tabelle) läuft im Hintergrund und braucht unter 10 ms p95. Der Vordergrund-Thread führt keine I/O aus. `Commands::descriptors()` liefert eine Referenz, kein Klon.

## Randfälle (Verhalten festgelegt)

| Fall | Verhalten |
|---|---|
| Aufruf aus einem laufenden `AppShell`-/`Workspace`-Update | Handler läuft danach (I1). Test: dispatch aus `Entity::update`, Handler aktualisiert dieselbe Entity, keine Panik |
| `Scope::Window` ohne Hauptfenster | `unavailable` ``"no window available"`` |
| Explizites Ziel auf `App`-Command | `unavailable` |
| Ziel mit mehreren Treffern | `ambiguous_target` (Resolver) |
| Ziel existiert nicht | `no_target` |
| Ziel ist falsche Art (Editor für `Terminal`) | `unavailable` ``"`<id>` needs a terminal pane"`` |
| Automation, Host-Tabelle nicht lesbar | `denied` (fail-closed) |
| Automation, Host gelöscht während des Aufrufs | `denied` (nicht mehr bekannt) |
| Doppelte Registrierung derselben Id | `CommandRegistryError::DuplicateId`; im Composition Root Panik beim Start, in Runtime-Registrierung Fehler und erste gewinnt (`LogDuplicate`-Verhalten bleibt) |
| Runtime-Name außerhalb `user::`/`ext_<id>::` | `ReservedNamespace` wie heute |
| Aufruf eines Runtime-Commands nach `remove_source` | `unavailable` |
| `force: true` bei Command ohne `confirms` | `bad_args` (unbekanntes Argument) |
| Handler paniert | Fehler im Task wird zu `failed` ``"command handler failed"``; der Dispatcher fängt keine Panik ab (GPUI), also Panik = Absturz wie heute. Kein `catch_unwind` |
| `user::`-Aktion | Ergebnis `{"queued": true}` sofort; Lua-Rückgabe wird verworfen (unverändert) |
| Mehrere gleichzeitige Automation-Aufrufe | Laufen nebeneinander; Reihenfolge über Verbindungen hinweg ist nicht garantiert, innerhalb einer Verbindung bleibt sie (Protokoll) |
| Ergebnis größer als 1 MiB (Control-Frame) | `failed` ``"result exceeds the frame limit"`` (Control-Crate, wie Frame-Limit) |

## Integration in den Code (verbindlich)

**Neue Crates.** crates/commands-core (`labonair-commands-core`), crates/commands (`labonair-commands`). Einträge in `scripts/crate-graph.toml` (Rolle: `-core` contract/foundation, `commands` service/foundation, beide Owner `commands`; Abhängigkeitstabelle `:532-605` anpassen), `docs/modules.md` (Eigentümer-Matrix), `docs/registries.md` (Command-Abschnitte), `docs/architecture.md` falls erwähnt. `labonair-command-palette-core` behält den Namen und die Palette-Presentation-Typen (UC-1).

**Umbenennen/Verschieben (UC-1, mechanisch).**

| Von | Nach |
|---|---|
| `command-palette-core::{CommandId, CommandNameError, is_runtime_action_name, known_action_names}` | `commands-core` |
| `…::{CommandDescriptor, DefaultBinding, CommandContext, CommandIcon, CommandRegistry, CommandRegistryError, ArgKind, ArgSemantics, ArgSpec, ArgSchema}` | `commands-core` |
| `…::{CommandInvocation, CommandTarget, CommandOrigin, CommandError, CommandErrorCode, CommandResult}` | `commands-core` (`CommandInvocation`/`CommandOrigin` entfallen in UC-33) |
| `…::keystroke_tokens` | `commands-core` |
| `…::{CommandSubmenu, SubmenuDescriptor, SubmenuItem, SubmenuAction, SubmenuSecondary, SubmenuSnapshot, SubmenuProvider, SubmenuRegistry, PaletteAction}` | bleibt in `command-palette-core` |
| `command-palette-runtime::{CommandHandlerRegistry, PreparedCall, RuntimeCommands, register_*_runtime*, LogDuplicate}` | `commands` (umgebaut in UC-3a bis UC-3c) |
| `…::{PaletteActionHandlerRegistry}` | `commands` bis UC-31a, dann gelöscht |
| `…::{PaletteWorkspace, PaletteTabRow, KeybindDisplay}` | `command-palette-core` |

Betroffene Crates (aus Cargo.toml und `use`): `command-palette`, `shell`, `app`, `workspace`, `terminal`, `editor`, `editor-ui`, `hosts`, `hosts-ui`, `settings`, `settings-ui`, `onboarding`, `updater-ui`, `theme`, `theme-ui`, `panel-scm`, `panel-snippets`, `git`, `forwards`, `snippets`, `keymap`, `keymap-ui`, `cli`, `control`, `scripting`. Das Verschieben ändert in UC-1 nur Importpfade und Crate-Namen, keine Logik.

**Bestehende Tests als Muster.** `command-palette-core`: `registry_rejects_duplicate_ids`, `builtin_names_are_unique_and_round_trip`, `every_builtin_id_is_namespace_pascal_case`, `owner_defined_ids_need_no_core_change`, `validation_accepts_matching_arguments_and_drops_optional_nulls`, `validation_rejects_bad_arguments`, `json_schema_export_lists_types_and_required_arguments`, `runtime_names_intern_once_and_sources_are_removable`; `-runtime`: `duplicate_handlers_are_rejected`; Shell: `every_registered_command_declares_its_ssh_host_reach` (`commands.rs:~655`), Workspace: `automation_gate_covers_every_way_into_a_blocked_host` (`workspace_tests.rs:~968`). Alle werden portiert, nicht gelöscht.

**Docs.** ADR 0005 (komplett neu auf den heutigen Stand), ADR 0011 Punkt 1/7, `docs/automation.md` (Methodenliste), `docs/registries.md`, `docs/lint-rules.md`, `docs/modules.md`, `docs/security.md` (Sperre am Dispatcher).

## Prüfstellen

- Kern-Verhalten (Pipeline, Policy, Scope, Runtime-Commands, Re-Entrancy): Tests in crates/commands mit `gpui::TestAppContext` (Feature `test-support`) und einem Fake-Resolver und Fake-HostAccess. Das ist die äußerste Schnittstelle des Kerns.
- Owner-Commands: Tests am Owner mit dem echten Workspace (Muster `workspace_tests.rs`, `command_args.rs`-Tests ab `:451`), aufgerufen über `labonair_commands::dispatch`.
- Control/CLI: bestehende CLI-Tests (`dispatch_preserves_gui_start_and_routes_cli`, `terminal_creation_cli_maps_arguments_to_registered_commands`, …) und `cli_dispatch.rs`; Control-Server-Tests (`in_process_server_round_trips_requests_and_method_descriptions`).
- Vollständigkeit: ein Shell-Test baut die echte Registry (`register_builtin_commands()`-Muster) und prüft Klassifizierung, Id-Regeln, Secret-Namen, Sicherheitsschalter.
- Nicht automatisch prüfbar: sichtbares Verhalten von Dialogen, Menüs, Palette. Eintrag in `docs/tasks/native-verification.md` (Rezept: `docs/testing.md`, isolierter App-Start über `scripts/dev.sh`).

## Übergang (benannte Ausnahme)

Während der Stufen 2 bis 5 existieren zwei Pfade nebeneinander: die neue `Commands`-Registry und der alte Weg im Shell (alte Metadaten-`CommandRegistry`, `CommandHandlerRegistry`, `automation_access.rs`).

- **Aufrufreihenfolge.** `AppShell::dispatch_command_with` (Shim) und die Control-Schleife fragen zuerst `Commands`, dann den alten Weg. `dispatch_user` und `dispatch` selbst fallen nie auf den alten Weg zurück. Views in UC-20 bis UC-30 rufen `dispatch_user` nur für Ids, die dasselbe Paket in `Commands` registriert. Palette, Menü, Keymap und das Settings-Fenster nutzen bis UC-32 den Shim.
- **Lesesicht.** Palette, Keymap-Adapter, `command.list` und Keymap-Editor lesen `merged_descriptors(cx)` (Shell): alte Descriptoren plus `Commands::descriptors()`, bei gleicher Id gewinnt die neue. Dieselbe Id in beiden Registries ist ein Fehler; der Test `no_command_in_both_registries` prüft das ab UC-4b.
- **Id-Konstanten.** Wandert ein Command nach `Commands`, wird seine Konstante aus `commands-core` in das `command_ids`-Modul des Owners verschoben und die Core-Konstante im selben Paket gelöscht. Alle Aufrufer (Keymap, Menü, Shell, Tests) werden im selben Paket angepasst. `MAX_BUILTIN_CONSTANTS` sinkt auf die neue Zahl.
- **`Unclassified`.** `Access::Unclassified` und `Scope::Unclassified` sind der Builder-Default und kennzeichnen Descriptoren im alten Weg. `Commands::register` lehnt jeden Descriptor mit `Unclassified` ab (`CommandRegistryError::Unclassified`), also kann `Commands` nie einen enthalten. Der Ratchet `no_unclassified_descriptors` zählt die Descriptoren der alten Registry und sinkt mit jedem Paket.
- **Entfernungsbedingung.** UC-33 löscht den alten Pfad, `automation_access.rs`, beide `Unclassified`-Varianten, `CommandRegistryError::Unclassified` und die Core-Id-Tabelle samt Ratchets. Der alte Sperr-Test `automation_gate_covers_every_way_into_a_blocked_host` bleibt bis dahin und iteriert über die noch vorhandenen Namen der Tabellen. Migrierte Namen werden aus den Tabellen entfernt (Tabelle A in Teil 2 ordnet jeden Namen einem Paket zu), der Test schrumpft mit.

## Arbeitspakete (Teil 1)

Reihenfolge = Abhängigkeit. Jedes Paket endet mit grünen Gates (siehe "Regeln") und einem Commit `universal-commands: <ID> <Titel>`. Pakete mit Buchstaben (`3a`, `3b`) sind getrennte Agent-Aufträge in dieser Reihenfolge.

- [x] **UC-0 ADRs und Docs vorziehen.** Schreibe ADR 0005 neu auf den Stand dieser Spec (Entscheidungen 3 bis 14, Invarianten I1 bis I6, Pipeline V1 bis V8, Actor, Scope/Access, Bestätigung `force`/`confirmation_required`/`cancelled`, Id-Regeln, Runtime-Commands, keymap.json-Form, Ziele, Review-Regel "innerhalb eines Crates"). Passe ADR 0011 Punkt 1, 7, 13 und 18 an (nur Protokoll-Methoden plus `command.run`; Sperre am Dispatcher; `terminal.wait`), ADR 0012 Punkt 9 (`lab.invoke` = `dispatch` mit `Actor::Automation`), ADR 0016 (Bestätigung gehört dem Command; `cancelled`). Aktualisiere `docs/registries.md` (Command-Abschnitte; `PaletteAction` → Id plus Argumente), `docs/modules.md` (Eigentümer von `commands-core`, `commands`), `docs/security.md`. `docs/automation.md` bleibt in UC-0 unverändert (es beschreibt den Ist-Stand bis UC-16). Die Einträge in `scripts/crate-graph.toml` folgen erst in UC-1, wenn die Crates existieren (`scripts/check_crate_deps.py:84-92` lehnt Kanten zu nicht vorhandenen Crates ab). Dateien: `docs/adr/0005-commands.md`, `0011`, `0012`, `0016`, `docs/registries.md`, `docs/modules.md`, `docs/security.md`. Erfüllt: Entscheidungen 3 bis 14. **Fertig, wenn** `for w in Actor Scope Access HostAccess force confirmation_required cancelled dispatch I1 I6; do echo "$w $(grep -c "$w" docs/adr/0005-commands.md)"; done` für jedes Wort mindestens 1 zeigt; `grep -nE "Superseded|Amended|^Update" docs/adr/0005-commands.md docs/adr/0011-automation-control.md docs/adr/0012-luau-scripting.md docs/adr/0016-confirmation-dialog.md` keine Treffer liefert; der Agent listet im Protokoll jeden geprüften `ADR NNNN`-Verweis (Datei:Zeile) mit Ergebnis "existiert/korrigiert"; `python3 scripts/lint-repo.py` grün.

- [x] **UC-1 Crate-Split ohne Verhaltensänderung (ein atomarer Commit).** `git mv`/Umbenennen: Die Typen aus der Tabelle "Umbenennen/Verschieben" wandern in das neue crates/commands-core (`labonair-commands-core`); Submenu-Typen (außer `CommandSubmenu`), `PaletteAction`, `PaletteWorkspace`, `PaletteTabRow`, `KeybindDisplay` bleiben bzw. wandern in `crates/command-palette-core`. command-palette-runtime wird crates/commands (`labonair-commands`). `CommandDescriptor.submenu: Option<CommandSubmenu>` bleibt, `CommandSubmenu` (reiner String-Newtype) liegt bis UC-31 in `commands-core`. Importe, `Cargo.toml`s und Dokumentation anpassen; Einträge für `labonair-commands-core` und `labonair-commands` in `scripts/crate-graph.toml` (Rolle und Abhängigkeitstabelle `:532-605`) anlegen und die Einträge der gelöschten Crates entfernen. Keine Logikänderung, keine Symbol-Umbenennung außer Crate- und Modulpfaden. Erfüllt: Entscheidung 13. **Fertig, wenn** `cargo check --workspace --all-targets` grün; `cargo test --workspace` meldet dieselbe Gesamtzahl bestandener Tests wie vor dem Paket (Agent nennt beide Zahlen); `cargo test -p labonair-commands-core -p labonair-commands -p labonair-command-palette-core` besteht und zeigt die in "Bestehende Tests als Muster" genannten Tests der beiden Quell-Crates namentlich; `ls crates | grep -c command-palette-runtime` zeigt 0; `scripts/check-crate-deps.sh` und `python3 scripts/lint-repo.py` grün.

- [x] **UC-2 Neue Kerntypen.** In `commands-core`: `Access`, `Scope`, `Actor`, `ResolvedTarget`, `HostAccess`, `PreviewRequest` (`{owner, kind, args: Vec<String>}`), `Decision` (`Confirmed`/`Cancelled`), `ResultSchema` (Builder `none()`, `object(props)`, `array(item)`, `any()`), `ArgSemantics::{HostId, HostIds}`, Fehlercodes `ConfirmationRequired`/`Cancelled`, `CommandRegistryError::Unclassified`, neue Felder auf `CommandDescriptor` mit Buildern `.with_access`, `.with_scope`, `.with_result`, `.target_required()`, `.confirms()`. `.confirms()` fügt `force` (Boolean, optional) in `args` ein; `ArgSchema::validate` akzeptiert `force` nur dann. `command_rows(&[CommandDescriptor]) -> Value` liefert die Zeilen aus V9. Defaults sind `Unclassified`. `CommandOrigin` und `CommandInvocation` bleiben bis UC-3b. Im Shell entsteht der Test `no_unclassified_descriptors` mit `const MAX_UNCLASSIFIED` (Startwert = gemessene Zahl der alten Registry, im Protokoll). Erfüllt: Datenmodell, V9-Felder. **Fertig, wenn** `cargo test -p labonair-commands-core` die folgenden Tests namentlich zeigt und besteht: `confirms_adds_force_argument_to_schema_and_validation`, `force_is_rejected_without_confirms`, `host_access_allows_only_known_and_unblocked_hosts`, `unrestricted_host_access_allows_everything`, `error_codes_have_stable_wire_names`, `result_schema_builders_emit_json_schema`, `command_rows_contain_access_scope_and_result`, `host_id_semantics_are_exported_in_the_schema`; `cargo test -p labonair-shell --lib no_unclassified_descriptors` besteht; `cargo check --workspace --all-targets` grün.

- [x] **UC-3a Registry und Runtime-Commands.** In `labonair-commands`: `Commands` (GPUI-Global; Descriptor und Handler gemeinsam; Revision; `register`, `register_runtime`, `replace_runtime` atomar, `remove_source`, `descriptor`, `descriptor_by_name(&str)`, `descriptors`, `revision`), `Handler`-Typ, `LogDuplicate`. Der alte `CommandHandlerRegistry`/`RuntimeCommands` bleibt (Übergang). Erfüllt: V8, Übergang (`Unclassified`-Ablehnung). **Fertig, wenn** `cargo test -p labonair-commands` die folgenden Tests namentlich zeigt und besteht: `register_rejects_duplicate_ids`, `register_rejects_unclassified_descriptors`, `runtime_commands_must_use_reserved_namespaces`, `replace_runtime_keeps_the_old_set_when_an_item_is_invalid`, `revision_increases_on_every_change`, `remove_source_drops_its_commands`, `descriptor_by_name_resolves_registered_and_runtime_commands`; `cargo clippy -p labonair-commands --all-targets -- -D warnings` grün.

- [x] **UC-3b Dispatcher, Services, Entscheidungs-Helfer.** `Call`, `dispatch`, `dispatch_user`, `TargetResolver`, `HostAccessSource`, `CommandServices` (Global, alle Felder `Option`: ohne Resolver oder Fenster `unavailable` ``"no window available"``), `decision_channel() -> (DecisionSender, DecisionReceiver)` (ein verworfener Sender löst als `Decision::Cancelled` auf), `PreviewHandlerRegistry` (Schlüssel `(owner, kind)`, Handler `Fn(&PreviewRequest, &mut App)`), und das Feature `test-support` mit `test_support::{FakeResolver, FakeHostAccess, RecordingSink, record_calls}` für alle späteren Pakete. Pipeline Schritte 1 bis 8 aus dem Datenfluss und V1, V4 bis V7, V11, V12 (ohne die Sperre, die kommt in UC-3c). Ausführung: der Dispatcher-Task ruft `cx.update(|cx| handler(call, cx))` (AsyncApp) und wartet dann auf den zurückgegebenen Task. Ein Handler startet nur Arbeit (`cx.spawn`, `oneshot`) und hält keine Entity-Leihe über ein `await`. Ein nach Validierung nicht deserialisierbares Argument ist `bad_args`. Tests laufen mit `TestAppContext` und `cx.run_until_parked()`. Erfüllt: V1, V4 bis V7, V11, V12, I1, I3, I4. **Fertig, wenn** `cargo test -p labonair-commands` die folgenden Tests namentlich zeigt und besteht: `unknown_command_is_unavailable`, `unknown_argument_is_bad_args`, `explicit_target_on_app_scope_is_unavailable`, `required_target_missing_is_no_target`, `window_scope_without_window_is_unavailable`, `missing_resolver_is_unavailable`, `handler_runs_after_the_calling_update_returns` (dispatch aus `Entity::update`, Handler aktualisiert dieselbe Entity), `dispatch_user_reports_errors_to_the_sink_but_not_cancelled`, `force_without_confirms_is_bad_args`, `confirms_passes_force_to_the_call`, `dropped_decision_sender_resolves_cancelled`, `dropping_the_task_does_not_cancel_detached_owner_work` (Handler nutzt das dokumentierte `oneshot`-Muster; der Test verwirft den Task vor dem Abschluss und prüft, dass die Owner-Arbeit trotzdem lief), `preview_registry_routes_by_owner_and_kind`; `cargo clippy -p labonair-commands --all-targets --features test-support -- -D warnings` grün.

- [x] **UC-3c Sperre am Dispatcher.** Schritte 3 bis 6 des Datenflusses (Snapshot, Ziel-Hosts, `HostId(s)`-Argumente, TOCTOU-Wiederauflösung), V3, I6. `HostAccessSource::snapshot` läuft auf dem Hintergrund-Executor (`background_executor().spawn`) und fasst keine `&App`-Referenz. `Call.hosts` ist für `User` `HostAccess::unrestricted()`. Erfüllt: V3, I6, Sicherheitsregeln 1 und 2. **Fertig, wenn** `cargo test -p labonair-commands` die folgenden Tests namentlich zeigt und besteht: `automation_to_a_blocked_host_is_denied`, `automation_to_an_unknown_host_is_denied`, `automation_with_a_snapshot_error_is_denied`, `user_ignores_host_blocks`, `target_change_during_the_policy_check_is_unavailable`, `host_id_argument_of_a_blocked_host_is_denied`, `host_ids_argument_with_one_blocked_host_is_denied`, `handlers_receive_the_host_access_snapshot`, `snapshot_is_read_for_every_automation_call`; `cargo check --workspace --all-targets` grün.

- [x] **UC-4a CLI-Fehler `wait`.** `labonair-cli` ruft die Methode `terminal.wait` statt `wait` (`lib.rs:250,359,469`; Methodenname als `pub const WAIT_METHOD` in `labonair-cli`). Erfüllt: Befund 4. **Fertig, wenn** `cargo test -p labonair-cli` besteht und `wait_cli_uses_the_terminal_wait_method` sowie `run_wait_uses_the_terminal_wait_method` namentlich zeigt; `cargo test -p labonair-shell --lib cli_wait_method_is_a_registered_control_method` besteht (der Test baut den Control-Dienst und prüft, dass `labonair_cli::WAIT_METHOD` in dessen Methodenliste steht).

- [x] **UC-4b Shell installiert `Commands`.** `labonair-hosts`: neue Funktion `store::agent_access_rows(db) -> Result<AgentAccessRows, String>` (bekannte Host-Ids und die mit `block_agent_access`; baut auf der heutigen Abfrage `host_blocks_agent_access` auf). `labonair-shell`: installiert das Global `Commands`, `CommandServices` (Hauptfenster-Handle, `HostAccessSource` auf Basis von `agent_access_rows` auf dem Hintergrund-Executor, Fehler-Sink auf `notification_center().push(Notification::error(title, message))`; der Resolver folgt in UC-10), `merged_descriptors(cx)`, den Shim `dispatch_command_with` (zuerst `Commands`), `command.list`/Keymap/Palette lesen die Lesesicht. Erfüllt: Übergang (Aufrufreihenfolge, Lesesicht), V6. **Fertig, wenn** `cargo test -p labonair-hosts -p labonair-shell` besteht und diese Tests zeigt: `agent_access_rows_report_known_and_blocked_hosts`, `shell_host_access_source_fails_closed_on_a_database_error`, `no_command_in_both_registries`, `merged_descriptors_prefers_the_new_registry`, `shim_dispatches_new_commands_before_the_old_path` (Fake-Command in `Commands`, ein Aufruf über den Shim erreicht es).

- [x] **UC-4c Control-Schleife nebenläufig, `command.list` live.** `bootstrap.rs:861-1090`: pro Anfrage ein `cx.spawn`-Task, die Antwort geht beim Task-Ende; `command.run` bekommt `timeoutMs` (V7); `ControlAction::Commands` liefert zur Anrufzeit `command_rows(merged_descriptors)` (Befund 3: kein Snapshot beim Einschalten mehr). Der Timeout verwirft den Task (I4). Erfüllt: V7, V9, Befund 3 und 5 (Control-Seite). **Fertig, wenn** `cargo test -p labonair-shell -p labonair-control` besteht und diese Tests zeigt: `second_control_request_answers_while_the_first_is_pending` (erster Handler wartet auf ein `oneshot`), `command_run_times_out_with_the_timeout_code_and_owner_work_continues`, `command_run_rejects_a_timeout_outside_1_to_600000`, `command_list_tracks_runtime_commands_registered_after_start`.

- [x] **UC-5 Gate Teil 1.** Kein Code. Der Orchestrator führt `scripts/check.sh` aus. **Fertig, wenn** `scripts/check.sh` mit Exit 0 endet (Zusammenfassung der Ausgabe im Protokoll).

## Abdeckung

| Auftrag | Pakete |
|---|---|
| Entscheidung 1, 2, 3 | UC-0 (ADR), UC-3a bis UC-3c, Teil 2/3 |
| Entscheidung 4, I2 | UC-0, UC-2, UC-3a bis UC-3c |
| Entscheidung 5 (Actor, Sperre am Dispatcher) | UC-2, UC-3c, UC-4b |
| Entscheidung 6 (Bestätigung) | UC-3b, Teil 2 (UC-12b), Teil 3 |
| Entscheidung 7 (fehlende Argumente) | UC-3b, Teil 2/3 pro Command |
| Entscheidung 8 (async, Timeout) | UC-3b, UC-4c, UC-18 |
| Entscheidung 9 (Abfragen, Methoden löschen) | Teil 2 UC-13, UC-16, UC-17 |
| Entscheidung 10 (Guard) | Teil 2/3 pro Owner (Regel), UC-29a bis UC-29d, UC-35, UC-0 (ADR) |
| Entscheidung 11 (Reihenfolge) | alle |
| Entscheidung 12 (Secrets, Sicherheitsschalter) | UC-24, UC-34 |
| Entscheidung 13 (Crates, Ids) | UC-1, UC-33 |
| Entscheidung 14 (Palette-Zeilen) | UC-31a bis UC-31c |
| V1, V4 bis V7, V11, V12 | UC-3b |
| V2 | UC-4b, UC-16, UC-18, UC-32c |
| V3 | UC-3c |
| V8 | UC-3a |
| V9 | UC-2, UC-4c, UC-16 |
| V10 | UC-33 |
| V13 (Ergebnisformen) | alle Owner-Pakete (benannte Tests je Command) |
| Befund 1 | UC-3c, UC-10, UC-33 |
| Befund 2 | UC-13, UC-14c, UC-16 |
| Befund 3 | UC-4c, UC-16, UC-17 |
| Befund 4 | UC-4a |
| Befund 5 | UC-4c, UC-18 |
| Befund 6 | UC-32b |
| Befund 7 | UC-20a |
| Befund 8 | UC-15 |
| Befund 9 | UC-22a (git), UC-27 (snippets) |
| Randfall Ergebnis über Frame-Limit | UC-16 |
| Leistungsziele | Messwerte im Protokoll (UC-3b, UC-13), kein Pass/Fail-Test |

## Feature-Parität (bei Umbauten)

Der Review prüft jede Zeile. Änderungen sind ausdrücklich genannt.

| Bereich | Muss gleich bleiben | Bewusste Änderung |
|---|---|---|
| Palette | Zeilen, Titel, Gruppen, Fuzzy-Ranking, Recents, Learning, Vorschau von Themes | Zeilen führen Command-ID plus Argumente aus. Navigator-Zeilen entstehen aus dem Untermenü-Descriptor |
| Tastatur | Alle Bindungen in `keymap.json` (auch mit Argumenten), Default-Bindungen, Keymap-Editor | Keine; feste Kürzel bleiben |
| Menü | Einträge, Beschriftungen, macOS-Accelerators | Siehe UC-32a/UC-32b (Prüfung, Rückfalloption) |
| CLI | Alle Subcommands, Ausgaben, Exit-Codes, `--json` | `wait` und `run --wait` funktionieren erstmals; `api call pane.list` und andere benannte Methoden entfallen (benannte Methoden gelöscht), `labonair ls` etc. bleiben |
| Control | Hello, Rahmen, Fehlercodes (Obermenge), `events.subscribe`, `terminal.wait`, `command.list/run` | Benannte Methoden entfallen; `command.run` bekommt `timeoutMs` |
| Lua | `lab.invoke`, `lab.action`, `lab.pane/tab/space/notify`, Budgets | Aufrufe laufen nebenläufig |
| MCP | Alle sechs Tools, Grants, Preferences | Keine |
| Verhalten | Dialoge bei Schließen/Beenden/Löschen, Picker bei fehlendem Argument | `Resize` ohne Nachbar liefert für alle `{"moved": false}` (vorher: still `null` nur für Nutzer ohne explizites Ziel, sonst Fehler). Resultate von Create-Commands liefern für alle die Ids (vorher `null` für Nutzer ohne Ziel) |
| Sicherheit | `block_agent_access` blockiert Automation für alle in `automation_access.rs` geprüften Wege plus `tab.list`-Felder | Strenger: Listen filtern Hostdaten; unbekannte Commands sind unerreichbar |

## Ausführung

- Stand steht in Häkchen, Protokoll und `git log`, so ist ein Lauf wiederaufnehmbar.
- Je Paket: umsetzen, "Fertig, wenn" ausführen, Checks grün, Häkchen, Protokollzeile, Commit `universal-commands: <ID> <Titel>`. Kein Push.
- Lücke: konservativste Variante bauen, "Annahme: …" protokollieren.
- Anhalten bei Datenverlust-, Sicherheits- oder Berechtigungsfragen, bei Unumkehrbarem oder nach außen Gerichtetem und wenn die Spec dem Code grundlegend widerspricht.
- Am Ende prüft ein frischer Agent gegen die Spec (PASS/FAIL). Nach zwei FAIL in Folge anhalten.
- Letzte Zeile (nur wenn alle drei Teile fertig sind): `SPEC-DONE universal-commands` oder `SPEC-BLOCKED <Grund>`.

## Neue Ideen (später)

- Command-Ergebnisse von `user::`-Aktionen abwarten (Lua-Rückgabewert).
- `events.subscribe` nach Host-Sperre filtern.
- MCP-Server baut seine Tools auf `dispatch` (eigene Spec; der Kern ist dafür neutral).
- Eine Befehls-Historie ("zuletzt ausgeführt") aus `dispatch_user`.

## Protokoll

| Datum | Paket | Entscheidung oder Annahme | Grund | Beleg | Ergebnis |
|---|---|---|---|---|---|
| 2026-12-11 | Spec | Annahme: Descriptor-Felder Titel/Section/Icon/Kontexte/Default-Bindungen bleiben im Kern-Descriptor | Keymap, Palette, CLI und Menü lesen sie; ein zweiter Metadatentyp würde Daten duplizieren | Bericht Core-API | offen |
| 2026-12-11 | Spec | Annahme: `Plain`-Handler (nullstellig) entfallen, alle Handler haben die Form `Fn(Call,&mut App)->Task` | Eine Handler-Art statt zwei | Bericht Owner-Handler | offen |
| 2026-12-11 | Spec | Annahme: Übergangszustand mit zwei Pfaden bis UC-33, benannte Entfernungsbedingung | Ein Big-Bang über 25 Crates ist nicht in einer Session prüfbar | Abschnitt Übergang | offen |
| 2026-12-11 | Spec | Annahme: `Resize` und Create-Ergebnisse vereinheitlicht (Parität-Tabelle) | `interactive()` ist ein Verhaltensfork, der entfällt | `command_exec.rs:38-44,469-502` | offen |
| 2026-12-11 | Spec | Annahme: kein generisches `settings::Set` | Würde Sicherheitsschalter erreichen (Entscheidung 12) | Gespräch | offen |
| 2026-12-11 | Spec | Annahme: Navigator-Commands entfallen; Untermenü-Descriptor trägt die Root-Zeile | Handler-lose Descriptoren sind in B nicht darstellbar | Bericht Palette | offen |
| 2026-12-11 | Spec-Review | Entscheidung: Review-Funde eingearbeitet (Handler-Vertrag, Paket-Splits mit Buchstaben, Übergang mit Lesesicht, Tabelle A, benannte Tests, Scope/Ergebnis-Regeln P9 bis P12) | Kaltstart- und Faktencheck-Review vom 2026-12-11 | Reviews | erledigt |
| 2026-12-11 | Spec-Review | Annahme: Zahlen korrigiert (154 Ids, 23 benannte Methoden, 43 Plain-Handler Workspace, 17 Terminal) | Faktencheck gegen den Code | Faktencheck | erledigt |
| 2026-12-11 | UC-0 | Annahme: ADR 0011 Punkt 13 und 18 (CLI-Binary, `cli::InstallLabonairInPath`) bleiben unverändert, weil sie weder Methodenliste noch Sperre betreffen; geändert sind Punkt 1 und 7. Annahme: Punkt 18 der Spec-Liste heißt nur dort so, im ADR 0005 stehen Ziele jetzt als Punkt 23. ADR 0005 nutzt neue Nummern 1 bis 24; ADR 0011/0012/0016 zitieren nur `ADR 0005` ohne Punktnummer. `docs/automation.md` und `crate-graph.toml` unberührt; neue Crate-Namen stehen in Docs, bevor die Crates existieren. `python3 scripts/lint-repo.py` ist nicht grün: 6 R8-Treffer (fehlende Pfade crates/commands, crates/commands-core, crates/workspace/src/targets.rs), alle in `docs/specs/universal-commands*.md`, vor und nach UC-0 identisch; sie verschwinden mit UC-1 bzw. UC-10 | Die Spec-Dateien selbst nennen noch nicht vorhandene Pfade; UC-0 darf sie nicht ändern | Neun Wörter je >= 1 (I1 1, I6 1); Grep Superseded/Amended/^Update ohne Treffer; `git stash`-Vergleich der Lint-Ausgabe | erledigt (Lint-Abweichung gemeldet) |
| 2026-12-11 | UC-1 | Annahme: `CommandPaletteCommandProvider` (`command_provider.rs`) und `CommandRegistryError::DuplicateSubmenu` bleiben in `commands-core` (Provider-Trait und Fehlertyp gehören zur Registry); der gemischte Test `command_search_terms_are_separate_from_alternate_names` liegt nun in `command-palette-core`, da er `SubmenuItem` nutzt. `command-palette-core` braucht `gpui` (`PaletteWorkspace`, `KeybindDisplay`) und `commands-core`; `commands` hängt zusätzlich von `command-palette-core` ab (`PaletteAction`). `labonair-commands` und `-core` haben Owner `commands`. Spec-Abweichung: Zeile 76 nennt `command_provider`-Modul nicht; Provider-Trait steht in `lib.rs`. `python3 scripts/lint-repo.py` hat 2 R8-Treffer, beide in der Spec selbst (Zeile 77 und 392 nennen den gelöschten Pfad command-palette-runtime); die Spec-Zeilen blieben auftragsgemäß unverändert | Mechanischer Split ohne Logikänderung | `cargo test --workspace` 2440 bestanden vorher und nachher (0 failed); `cargo check`, `clippy -D warnings`, `fmt --check`, `check-crate-deps.sh` grün; `ls crates \| grep -c command-palette-runtime` = 0; gezielter Test: 3 + 4 + 13 Tests bestanden | erledigt (Lint-Abweichung gemeldet) |
| 2026-12-11 | UC-2 | Annahme: `HostAccess` ist ein Enum `Unrestricted`/`Restricted{known,blocked}`; `unrestricted()` bleibt der Konstruktor. Annahme: `ArgSemantics::HostId` ist ein String, `HostIds` ein String-Array (`x-labonair-semantics` `host_id`/`host_ids`); die Argv/Input-Exklusivität zählt nur diese beiden. Annahme: `contexts` in `command_rows` sind die Key-Context-Namen (`CommandContext::name`). `ResultSchema` default `any()`. `CommandRegistryError::Unclassified(CommandId)` existiert, wird erst im Übergangsende benutzt. Gemessen: 257 unklassifizierte Descriptoren in der alten Registry, `MAX_UNCLASSIFIED = 257`. | Spec Datenmodell, V9 | `cargo test -p labonair-commands-core`: 21 passed, die 8 benannten Tests in `--list` (args::tests::confirms_adds_force_argument_to_schema_and_validation, force_is_rejected_without_confirms, host_id_semantics_are_exported_in_the_schema; invocation::tests::error_codes_have_stable_wire_names; tests::command_rows_contain_access_scope_and_result, host_access_allows_only_known_and_unblocked_hosts, result_schema_builders_emit_json_schema, unrestricted_host_access_allows_everything); `labonair-shell --lib no_unclassified_descriptors` 1 passed | erledigt |
| 2026-12-11 | UC-3a | Annahme: `Commands` pflegt eine Namensliste für `descriptor_by_name` (O(1)); `CommandRegistry::descriptors()` (Slice) in commands-core ergänzt; der alte private `Handler`-Enum heißt `LegacyHandler`, damit der neue öffentliche `Handler` frei ist; `LogDuplicate` unverändert; `replace_runtime` klont und tauscht atomar | Spec-Datenmodell | `cargo test -p labonair-commands`: 11 passed, darunter `registry::tests::{register_rejects_duplicate_ids, register_rejects_unclassified_descriptors, runtime_commands_must_use_reserved_namespaces, replace_runtime_keeps_the_old_set_when_an_item_is_invalid, revision_increases_on_every_change, remove_source_drops_its_commands, descriptor_by_name_resolves_registered_and_runtime_commands}`; clippy, fmt, check --workspace, lint-repo grün | erledigt |
| 2026-12-11 | UC-3b | Annahme: Schritte 3/5/6 (Host-Sperre) fehlen bewusst, ein Platzhalter in `dispatch.rs::run` setzt `HostAccess::unrestricted()`; Schritt 1 (Lookup, Validierung, Ziel-Regeln) läuft synchron, Fehler als `Task::ready`; `force` wird nach der Validierung aus `args` entfernt; `Scope::Unclassified` ist zur Laufzeit `unavailable`; `futures` (oneshot) als Abhängigkeit für `decision_channel`; `test_support` ist auch unter `cfg(test)` verfügbar; Zusatztest `resolved_target_and_window_reach_the_handler` | Dispatcher, Services, Entscheidungs-Helfer | `cargo test -p labonair-commands --features test-support`: 25 passed; clippy (mit und ohne Feature), check --workspace, fmt, lint-repo, check-crate-deps grün; Tests in `--list` als `dispatch_tests::<name>` (alle 13 benannten vorhanden) | erledigt |
| 2026-12-11 | UC-3c | Annahme: der Hintergrund-Executor-Vertrag liegt bei `HostAccessSource::snapshot` (Task ohne `&App`), der Dispatcher awaitet ihn nur; Host-Sperre in `policy.rs`; `User` loest das Ziel nur einmal auf (kein R2); R2 prueft Teilmenge der Hosts von R1; Argument-Hosts ueber `ArgSemantics::HostId/HostIds`; bestehende Dispatcher-Tests laufen als `User` (Automation ohne `host_access` ist jetzt fail-closed denied); `FakeResolver::answer_next` ergaenzt | Schritte 3-6 Datenfluss, V3, I6 | 35 Tests gruen; --list: dispatch_tests::{automation_to_a_blocked_host_is_denied, automation_to_an_unknown_host_is_denied, automation_with_a_snapshot_error_is_denied, automation_without_a_host_access_source_is_denied, user_ignores_host_blocks, target_change_during_the_policy_check_is_unavailable, host_id_argument_of_a_blocked_host_is_denied, host_ids_argument_with_one_blocked_host_is_denied, handlers_receive_the_host_access_snapshot, snapshot_is_read_for_every_automation_call}; clippy, check, fmt, lint-repo gruen | PASS |
| 2026-12-11 | UC-4a | Annahme: Methodenwahl in `control_method` und `run_wait_request` extrahiert, damit die geplante Anfrage testbar ist; Vor-Fix-Nachweis durch `WAIT_METHOD = "wait"` simuliert (beide CLI-Tests FAILED) | Befund 4 | `cargo test -p labonair-cli` 31 ok; `--list`: `tests::wait_cli_uses_the_terminal_wait_method`, `tests::run_wait_uses_the_terminal_wait_method`; shell lib `bootstrap::tests::cli_wait_method_is_a_registered_control_method` ok | PASS |
| 2026-12-11 | UC-4b | Annahme: `merged_descriptors(&self, cx)` liegt am `CommandDispatcher` (nicht an `AppShell`), weil Palette, Keymap, `ControlSnapshot` und Settings-Services nur den Dispatcher halten; `with_runtime` uebernimmt `Commands` (neue Metadaten gewinnen, `has_execution_handler` kennt die Ids), damit Keymap/Menue-Bruecke dieselbe Sicht nutzen; Keymap beobachtet das `Commands`-Global. `run_control_command` liefert `ControlRun::{Done,Pending}`, weil `dispatch` ein Task ist; Shim `run_registered` (User fuer Key/Palette/Menu, Automation fuer Cli/Lua/Mcp). `labonair-hosts` haengt schon von commands-core ab (command_provider), die neue Funktion nutzt es nicht; Dev-Dependency shell -> commands (test-support). Host-Lookup der alten Control-Schleife unveraendert | Uebergang, V6 | `cargo test -p labonair-hosts -p labonair-shell` ok (hosts 6, shell 34); `--list`: `store::tests::agent_access_rows_report_known_and_blocked_hosts`, `command_services::tests::shell_host_access_source_fails_closed_on_a_database_error`, `commands::tests::no_command_in_both_registries`, `commands::tests::merged_descriptors_prefers_the_new_registry`, `commands::tests::shim_dispatches_new_commands_before_the_old_path`; clippy, workspace check, check-crate-deps, lint-repo ok | PASS |
| 2026-12-11 | UC-4c | Annahme: `ControlDispatch::run` bekommt `timeout_ms` und neue Methode `commands()`; `command.list` ruft sie zur Anrufzeit, `command_rows` der Palette-Crate entfaellt (nutzt `labonair_commands_core::command_rows`). Control-Schleife und Handler in neuem `crates/shell/src/control_loop.rs` (`serve`, ein Task pro Anfrage, Timeout nur fuer `ControlAction::Run`, Lua ohne Timeout). Annahme: `command_run_rejects_a_timeout_outside_1_to_600000` liegt in `labonair-command-palette` (dort wird `timeoutMs` validiert), Fehlercode `invalid_params`. Timeout-Test dispatcht als `Actor::User` (Automation braucht eine HostAccessSource). `futures` als Shell-Dependency. | V7, V9, Befund 3 | `cargo test -p labonair-shell -p labonair-control -p labonair-command-palette` gruen; shell: control_loop::tests::{second_control_request_answers_while_the_first_is_pending, command_run_times_out_with_the_timeout_code_and_owner_work_continues, command_list_tracks_runtime_commands_registered_after_start}, command-palette: control_methods::tests::command_run_rejects_a_timeout_outside_1_to_600000 | erledigt |
| 2026-12-12 | UC-5 | Orchestrator fuehrte scripts/check.sh auf 9a6df964 aus | Gate Teil 1 | Exit 0; fmt, check, clippy, 168 test-result-Zeilen ohne Fehler, crate-deps OK (76 Crates, azyklisch), machete sauber, lint-repo ok | bewiesen |

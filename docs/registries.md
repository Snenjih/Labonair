# Registry Contracts

Registries are the extension mechanism for a capability with multiple providers or consumers that needs discovery. A registry owns discovery, stable metadata, and lifecycle; the owning module owns the behavior behind each entry. With a single provider and consumer, prefer a direct typed trait or event.

## Common contract

Every registry documents: owner and lifecycle (startup, workspace-scoped, or long-lived); stable ID namespace and duplicate-ID behavior; static vs. asynchronous providers; snapshot, refresh, and invalidation semantics; action context and result/error handling; persistence and migration, if any; focused contract tests and a removal path for temporary adapters.

Registration rules:

- Registration is explicit at application startup, performed by the owning module through a typed API. The composition root invokes these functions and connects services but is never a second registry owner or parallel list.
- IDs are stable and unique within their registry; duplicate registration is a descriptive startup error.
- Consumers receive immutable snapshots or typed handles and never mutate another module's registry-owned state.
- Registries are testable without launching the application.
- Adding an entry never requires editing an unrelated central feature table.

## Command registry

`labonair-commands` owns one command registry, `Commands` (a GPUI global), that holds each descriptor together with its handler. `CommandId` in `labonair-commands-core` is the single command identity — an open, string-backed value (its persisted action name) that any owner crate may define without editing core ([ADR 0005](adr/0005-commands.md)). `labonair-commands-core` is UI-free; `labonair-commands` knows GPUI but not the shell or any product module. Owner crates register descriptor and handler with `Commands::register`; the palette UI renders snapshots, and `labonair-command-palette-core` holds only the presentation types (submenus, palette rows). Keymap, control, CLI and scripting depend on `labonair-commands-core`, never the reverse.

A command registers: stable namespaced action ID (opaque to the view); title, aliases, and optional owner-provided search terms; category or submenu; applicable contexts; default keybinding metadata; `Access`, `Scope`, result schema and the optional `target_required` and `confirms` flags; the handler. The palette owns Smart search, filtering, navigation, preview, selection, and bounded local usage ranking, but no feature state or behavior, no giant dispatch table, and no static shell command table. Smart mode ranks by deterministic match class (exact title, exact alias or search term, title prefix, token, phrase, acronym, one-edit typo, subsequence, section only); personalization only breaks ties inside a class. Learning (`command-palette-learning.json`, at most 500 associations, 90 days, 30-day half-life) records explicit root activations only and is cleared by `Clear Command Palette History`. Palette rows forward their command identity, arguments, and optional target to the shared dispatcher, which validates and resolves the call before invoking the owner handler.

Typed execution ([ADR 0005](adr/0005-commands.md)): a descriptor declares its arguments (`CommandDescriptor::with_arg`, `ArgSchema`, JSON Schema export) and its result schema. `labonair_commands::dispatch` (caller `Actor::Automation`) and `dispatch_user` (caller `Actor::User`) are the single execution path for click, key, palette, menu, CLI, socket and Lua: they validate the arguments, resolve the target, apply the SSH host block for automation and call the handler, which returns a task. `dispatch_user` reports errors to Notifications and ignores `cancelled`. A command with `confirms` accepts `force`; without it, automation gets `confirmation_required` and the user gets the owner's confirmation dialog. Commands defined while the app runs (`user::`, `ext_<id>::`) use `register_runtime` / `replace_runtime` / `remove_source`; consumers observe the `Commands` global and its revision. `keymap.json` binds arguments as `["ns::Action", {...}]`, validated at load. A palette row runs its command id with arguments; the palette omits commands with required arguments and descriptors marked `palette_hidden`.

SFTP file actions are owned by `labonair-sftp-ui`: `sftp::Upload`, `Download`, `Delete`, `Rename`, `Mkdir`, `Refresh` and `OpenRemoteFile` use `Scope::Pane`, with Workspace resolving the public pane id to an SFTP view and contributing its SSH host to automation policy. Upload/download validate absolute local and remote paths and return `{transfer}`. Delete uses the owner-held decision and the ADR 0016 `confirm_dialog`; Automation requires `force`. Rename, Mkdir and Refresh use the focused column inside the SFTP view. Local file opening dispatches `editor::OpenFile`; remote file staging remains a Workspace lifecycle action.

The app-scoped transfer queue actions are owned by `labonair-transfers-ui`: `transfer::Cancel`, `CancelAll`, `ClearCompleted` and `Retry`. Cancel targets a queued or running job; CancelAll acts on all active jobs, ClearCompleted removes completed, cancelled and failed history, and Retry accepts a failed or cancelled job, requires its `host` (`HostId`) and returns the new `{transfer}` id. These actions share the same command registry as SFTP file operations.

`argv` runs without shell source (through `/usr/bin/env`) and `cwd`/`argv` are local-only; `input` is typed verbatim. Descriptors declare the accepted scope and whether an explicit target is required. Commands that accept a target use the resolved entity, and an explicit target does not move focus unless the command asks for it. Create commands return `{space, tab, pane}` public ids (`space` is null without shared storage).

Default bindings follow command ownership: providers attach defaults with `CommandDescriptor::with_default_binding`. The keymap adapter composes the platform-specific shipped JSON base, owner defaults, the user `keymap.json` layer, and the runtime Script layer in that order; later layers override earlier ones.

### Palette

Submenus are registered providers. Dynamic entries (hosts, themes, tabs) are immutable snapshots with typed primary and secondary actions; the capability owns loading and action semantics, the palette only common filtering, focus, preview, and picker interaction. Snapshot builders live in the workspace, hosts, editor, theme, snippets, and Git providers; the root supplies live values. Hidden status-bar state and labels are owned by the workspace status registry using the same snapshot contract.

Submenu pages describe themselves: `SubmenuDescriptor` carries title, icon, placeholder, empty hint, count noun and an optional preview-reset action; `SubmenuItem` may add a section, icon, search terms and a live-preview action. Static items use the palette's Smart matcher; dynamic-row providers retain control of their query semantics and ordering. The palette keeps no per-page tables.

The palette records only explicitly activated root commands. Its versioned query associations and usage counts stay in the user's config directory, are bounded and clearable, and never include dynamic submenu queries. `commandPalettePersonalizeSearch` is a user-only setting; the setting does not move search history into Settings storage.

Root command rows run through `dispatch_user`; targeted submenu `Run` rows carry a command id, arguments and `CommandTarget` through `PaletteEvent::Run` to `dispatch_user_to`. `SubmenuAction::Drill` only navigates to another page. Only the live preview of a row is an owner callback, registered in `labonair_commands::PreviewHandlerRegistry` under `(owner, kind)`; `labonair-shell::actions` forwards the active window and application context.

### Menus

Command-backed native menu entries and keymap accelerators carry `RunCommand { command, args }` and use `dispatch_user`. The menu stores registered command ids and arguments; it owns no feature behavior. Six pane actions keep typed GPUI action types so menu availability follows the active pane layout: Split Left/Right/Up/Down, Close Pane, and Toggle Pane Zoom. The shell installs those listeners only when the layout supports them and maps each action back to its registered command id before dispatch. Native editing and window actions remain GPUI actions.

**Command ids.** Owners define their ids in a `command_ids` module (`labonair-editor`, `labonair-workspace`, `labonair-terminal`, ...). `CommandId` is an open identity value in `labonair-commands-core`; names resolve against the live `Commands` registry with `descriptor_by_name` ([ADR 0005](adr/0005-commands.md)).

**Spaces, session and background-host commands.** Owner-defined ids, no core constants. Workspace (`labonair-workspace::command_ids`): `space::New` (auto-named), `space::Switch` and `space::Join` (submenus `spaces-switch` / `spaces-join`, rows show `N tabs · M open · not joined`), `space::Rename`, `space::Close` (Remove Space: always confirms for the user, `force` skips the dialog, ADR 0007), `session::SaveNow`, `workspace::ToggleSessionRestore` (takes effect on next start). Terminal (`labonair-terminal::command_ids`): `terminal::KillSession`, `terminal::TakeResizeControl`, `terminal::ReconnectToHost` (focused hosted terminal; during a running backoff it skips the current wait), `terminal::StartHostNewShell` (replace an ended hosted session with a new shell, starting the host), `terminal::StartHost` (start the host if none runs), `terminal::ShowHostLog` (open the daemon's `host.log` in an editor tab), `terminal::ShowHostStatus`, `terminal::RemoveExitedBackgroundSessions`. The background-host commands share the `Terminal: Background Host — …` title group (`Recover`, `Start`, `Restart`, `Quit and Stop All Sessions`, `Show Status`, `Show Log`, `Remove Exited Sessions`). `OpenBackgroundSession` does not ask for confirmation. `KillBackgroundSession`, `RestartBackgroundHost`, and `QuitAndStopAllSessions` are destructive and use the ADR 0016 `confirm_dialog` for User calls; Automation requires `force`.

**Snippets commands.** `labonair-panel-snippets` owns `snippets::Run {snippet, vars?, mode?}` and `snippets::Insert {snippet, vars?}` (`Scope::Terminal`, `Execute`), `snippets::Duplicate {snippet}` (returns `{snippet}`), `snippets::Delete {snippet}`, `snippets::DeleteGroup {group}` (`Destructive`, `confirms`), and `snippets::CancelRun {run}`. `Run` uses the saved mode unless `mode` selects `terminal` or `silent`; `vars` supplies string values for saved placeholders. `Run` returns `{run}` with the created terminal tab/session identity or silent-run id; `Insert` writes into the resolved terminal pane and returns null. Saved SSH snippets check their host against Automation's `HostAccess` before execution. User deletion waits for the owner's ADR 0016 `confirm_dialog_floating`; Automation requires `force`.

## Keymap registry

Every command-capable action may register a keybinding descriptor. The keymap module owns keymap file loading and persistence, the versioned JSONC document shape and built-in default assets, contexts and precedence, conflict detection, display formatting, and user overrides. It contains no feature behavior: a feature owns its action and stable command ID; keymap only maps that ID to input. The Keymap Settings category embeds the owner editor as a full-page surface ([ADR 0003](adr/0003-settings-owner-surfaces.md)).

- `keymap::adapter::load` is the loading boundary: it takes the command registry, builds the known-action vocabulary and owner-default layer, and returns one immutable snapshot with effective bindings and diagnostics. A platform shell installs the snapshot into GPUI but does not reimplement loading, validation, recovery, or layering.
- The editor-facing `KeymapDocument` keeps the original user source authoritative and exposes parsing/validation as derived state. Saving writes the source unchanged, so invalid or unknown entries are diagnosed, never silently normalized.
- Persisted action names resolve against command descriptors through `keymap::runtime::command_among`, then map to the generic platform action. GPUI context predicates stay in the adapter; no duplicate action-name aliases.
- The adapter composes shipped platform bindings, defaults contributed on command descriptors, the user layer, and runtime script bindings. It resolves persisted command names against registered descriptors; the keymap runtime owns conflicts and effective bindings.
- `labonair-keymap-ui` is the presentation sibling: it takes a `KeymapManagementSnapshot`, provides filtering, diagnostics, and an explicit raw-JSONC action; it does not read files on the GPUI thread, resolve commands, or keep a second shortcut registry. Settings embeds `KeymapManagementView`; the titlebar global menu and `keymap::OpenKeymap` command both open Settings on the Keymap page. Raw JSONC opens in an Editor tab.
- Key modes: `keymap::EnterMode`/`ExitMode`/`ExitAllModes` are keymap actions, not palette commands. `labonair_keymap_ui::modes::install` takes the platform adapter's bindings (action, mode, label); `labonair_keymap_ui::status_item::registration` and `hints::KeySequenceHints` are the owner's status item and overlay, placed by the shell.
- Workspace pane directions use Vim's `h/j/k/l`: Alt+H/J/K/L focuses a pane, Alt+Shift+H/J/K/L moves it, Ctrl+Alt+Shift+H/J/K/L resizes its divider, and Cmd+K then `h/j/k/l` splits on macOS (Ctrl+K on Linux). Terminal split aliases remain available.
- Command ids are `namespace::PascalCase` ([ADR 0005](adr/0005-commands.md)). New actions use the command/keymap contracts.

## Theme registries

The themes module owns separate color-theme and icon-theme registries. Each entry has a stable ID, display name, metadata, and a complete or layered definition. Preview is transactional: navigation applies a temporary preview, confirmation persists the ID. The global menu exposes both through the command palette; neither is a Settings management page.

Built-in themes ship with the app. The icon-theme catalog contains Labonair (`default`) and Material Icon Theme (`material-icon-theme`), bundled with their SVGs and selected via the same preview/commit flow. Icon themes may keep color data embedded in SVGs; monochrome themes use the Explorer foreground tint. Downloaded and user-authored theme extensions are deferred until a concrete workflow and owner exist and are not part of this contract.

## Settings owner-surface registry

`labonair-settings` owns the startup-scoped `SettingsSurfaceRegistry` for capability-owned Settings links. Each contribution has a stable `SettingsSurfaceId`, searchable row metadata, Settings page placement, and an open callback. IDs are unique in the Settings surface namespace; duplicate IDs, empty metadata, and conflicting page metadata are rejected. Contributions are static for the application lifetime and consumers receive an immutable snapshot used by navigation and search. Opening delegates to the canonical capability surface; Settings owns no linked feature's state or persistence, and the registry has no persistence or refresh. The root invokes each owner's registration function and injects the live window/workspace callback; it keeps no parallel row metadata, and adding a contribution does not touch the Settings renderer.

## Tab-icon registry

`labonair-workspace` owns `TabIconRegistry`, the only mapping from a pane to its icon. Rule ids are `namespace.name` (`program.node`, `ssh.zap.lost`, `agent.codex`); duplicates and rules without artwork are errors. Tiers rank `Agent` > `Activity` > `Kind`; within a tier the last registration wins. Conditions are `IconMatch` values (`Kind`, `Agent`, `Process`, `AnyProcess`, `ShellFailed`, `Ssh`, or a `When` predicate over `TabIconQuery`). Built-ins are the default; owners add rules at startup with `TabIconRegistry::contribute`. No persistence or refresh. To add built-in artwork, add a glyph in `scripts/gen-tab-icons.py`, regenerate the assets, and add its rule. Agent marks come from the official SVGs in `scripts/tab-icon-sources/`; their sources are listed in that directory's README.

## Panel and status-item registries

Panels register identity, title, icon, supported docks, and a view factory. Status items register identity, placement metadata, badge behavior, and a view factory. The shell hosts the surface; feature modules own content and actions. Contracts live in `labonair-panel`.

Session host ([ADR 0006](adr/0006-session-host.md)): status item `host-status` (`labonair-workspace::host_status_item`): right side, group 1, order 35, `is_empty` while the host is healthy (shown for an incompatible, unresponsive or failed host; a stopped host is shown by the panes that lost their session); popover shows host and app version with Show log, Details and Restart host.

Port forwards ([ADR 0009](adr/0009-jump-routes-and-port-forwards.md)) contribute:

- Status item `forwards` (`labonair-forwards-ui`): right side, group 1, order 15, show-on-demand (`is_empty` while no forward exists, like Transfers); popover lists forwards grouped by host.
- Palette commands (category `Connections`): `Port Forwards: New…` (`forwards::New`), `Port Forwards: Start Saved…` (`forwards::StartSaved`), `Port Forwards: Stop…` (`forwards::Stop`), `Port Forwards: Stop All` (`forwards::StopAll`), `Port Forwards: Manage` (`forwards::Manage`), `Jump Hosts: Edit Route…` (`connections::EditJumpRoute`) and `Open SSH via…`. Saved and active forwards come from snapshots; host and quick-syntax rows are generated from the current query (`-L`/`-R`/`-D`).
- Typed handler contribution: the forwards view emits `labonair_forwards::ForwardsUiEvent` (`New`, `Close`, `Restart`, `Toggle`, `StopAll`, `Manage`, `EditRoute`, `CopyAddress`, `OpenInBrowser`, prompt answer); the shell subscribes once and routes it to the workspace and Settings. No shell-side command table.

## Activity registry

`labonair-activity::ActivityRegistry` is the sole owner of "work is running" state shown in the statusbar. A feature announces work with `ActivityCenter::begin` and clears it with `finish`; a failure with no other surface begins as `ActivityKind::Failure` and stays until dismissed. Entries may carry a `key` (one language server shared by many editors announces once), a `show_after` delay (short runs never flash the bar), progress, and data-only cancel/click action ids interpreted by the owner via `ActivityActionEvent`; closures are never stored. Failures that already publish a notification do not also publish an activity. Transfers are excluded and keep their badge.

## Render diagnostics

Not a registry: one owner, no providers. `labonair-render-diagnostics` holds the `RenderDiagnostics` global; views report through `render_probe` and nothing is registered ([ADR 0023](adr/0023-render-diagnostics.md)). The shell composes its table overlay at the window root beside the toast overlay.

## Notification center

`labonair-notifications-core` is the single user-message registry. It accepts structured notifications (kind, title, summary, optional details, source, timestamp, actions, optional toast presentation, deduplication metadata), keeps records until dismissed or cleared, and exposes read state for the statusbar badge. It renders no UI and runs no timers. The GPUI adapter stores no closures: owner actions return later as stable action IDs, while typed external-URL targets are handled by the notifications adapter.

Publishing a notification is the complete user-message path: no feature-local duplicate banner for the same event. A notification may opt into a short-lived transient presentation; `labonair-notifications` reads typed `WorkspaceSettings` and selects either an in-app toast or one OS notification. In-app toasts use the configured `workspace.notifications.toastPosition`; System delivery has no in-app fallback. The retained record remains available in the dropdown in either mode, and toast timers affect transient visibility only. Producers without an explicit toast policy continue to appear only in the dropdown. A `SystemNotificationTarget` is opaque navigation data carried through insertion and used only after a new record is accepted; the OS target is not retained with the record. Producers never call the native adapter.

The dropdown groups warnings and errors as Problems and other entries as Activity. Search, clear-all, severity cues, and notification actions are owned by the notifications UI. Actions remain data-only: owner actions emit a stable action ID, while a typed external-URL target is opened by the notifications adapter.

This is a direct notification builder and center contract, not a separate toast-provider registry: there is one registry owner and no discovery or multi-provider lifecycle to manage. See [ADR 0004](adr/0004-notifications-and-problems.md).

Transfer UI publishes a retained terminal-state notification with a toast and a `Show transfers` action only while its queue is closed. It owns the action and opens its existing queue; progress and recovery state remain in the transfer registry ([ADR 0004](adr/0004-notifications-and-problems.md)).

Explorer file-operation notifications may offer `Open destination`. Explorer retains the destination by notification ID, loads it when the action is activated, and emits `ExplorerEvent::OpenDestination`; the shell forwards this typed event to Workspace solely to open the Explorer dock ([ADR 0004](adr/0004-notifications-and-problems.md)).

## Transfer registry

`labonair-transfers::TransferRegistry` is the sole owner of transfer lifecycle state. It lives for the application session and retains queued, active, paused, failed, cancelled, and completed records until the user clears terminal history. It consumes typed `TransferEvent`s and exposes immutable `TransferSnapshot`s. Every job retains its SSH `HostId` through the session-host protocol so `transfer::Retry` can require that host and match it against the stored job before creating new work. `TransferService` is the action contract (enqueue, cancel, conflict/file-error resolution); `TransferEventSource` is the read-only event boundary; `TransferHandle` pairs them for consumers that wait for a job to finish (`enqueue_and_wait`). `labonair-transfers-ssh` translates the raw adapter event bus once; no workspace or statusbar code decodes raw event names. The statusbar-hosted `labonair-transfers-ui` view is the canonical presentation and emits only a typed completion signal for the SFTP pane refresh. History is in-memory; durable history needs a separate persistence decision and schema.

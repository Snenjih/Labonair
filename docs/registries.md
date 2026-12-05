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

The command-palette module owns one command registry; `CommandId` in `labonair-command-palette-core` is the single command identity — an open, string-backed value (its persisted action name) that any owner crate may define without editing core ([ADR 0018](adr/0018-open-command-and-submenu-contracts.md)). The contract is UI-free: capability crates depend on `labonair-command-palette-core` to publish metadata, the palette UI renders its snapshots, and executable owner callbacks use the separate `labonair-command-palette-runtime` bridge (knows GPUI, not the shell or any product module). Keymap depends on the contract, never the reverse.

A command registers: stable namespaced action ID (opaque to the view); title, aliases, and optional owner-provided search terms; category or submenu; applicable contexts; default keybinding metadata; execution callback or typed action payload. The palette owns Smart search, filtering, navigation, preview, selection, and bounded local usage ranking, but no feature state or behavior, no giant dispatch table, and no static shell command table. Execution is resolved by the owner after selection ([ADR 0019](adr/0019-smart-command-palette-search.md)).

Typed execution ([ADR 0034](adr/0034-typed-commands-and-public-ids.md)): a descriptor declares its arguments (`CommandDescriptor::with_arg`, `ArgSchema`, JSON Schema export). `CommandHandlerRegistry::register_typed` handlers receive the validated argument object and a `CommandInvocation` (explicit target, origin) and return a `CommandResult`; zero-argument handlers stay valid but reject arguments and targets. Commands defined while the app runs (`user::`, `ext_<id>::`) use `register_runtime_command` / `remove_runtime_source`; consumers observe the `RuntimeCommands` global. `AppShell::invoke_command` is the single execution path; UI front ends report its errors to Notifications. `keymap.json` binds arguments as `["ns::Action", {...}]`, validated at load. The palette passes no arguments: it omits commands with required arguments and descriptors marked `without_palette_row`.

Commands with arguments (owner schemas export the details):

| Command | Arguments | Target |
|---|---|---|
| `tab::NewTerminal` | `cwd`, `argv` or `input`, `label`, `focus` | open Space (`space:`, or via a tab/pane in it) |
| `pane::Split{Left,Right,Up,Down}` | as above, `ratio` (new pane's share, up to 0.9) | pane or tab |
| `pane::Resize{Left,Right,Up,Down}` | `amount` (fraction, default 0.05) | pane or tab |
| `pane::SendText` / `pane::SendKey` | `text` / `key` (required) | pane or tab |
| `pane::SetLabel` | `label` (required, empty clears) | pane or tab |
| `tab::Select` | `index` (from 1, as `tab::Select1`) or `id` | none |
| `tab::Rename` | `label` (absent edits inline; required with a target) | tab or pane |
| `workspace::OpenProject`, `editor::OpenFile` | `path` (absolute; absent asks) | none |
| `tab::NewSsh` / `tab::NewSftp` | `host` (saved host id; absent opens the picker) | none |

`argv` runs without shell source (through `/usr/bin/env`) and `cwd`/`argv` are local-only; `input` is typed verbatim. Without a target the pane commands act on the focused pane; with one they do not move focus unless `focus` is true. Create commands return `{space, tab, pane}` public ids (`space` is null without shared storage). Other focused-pane commands do not accept targets yet.

Default bindings follow the same ownership: a provider attaches them with `CommandDescriptor::with_default_binding`; the keymap module materializes them into its built-in default layer. The shipped JSONC asset remains a compatibility layer and the user keymap the override layer.

Submenus are registered providers. Dynamic entries (hosts, themes, tabs) are immutable snapshots with typed primary and secondary actions; the capability owns loading and action semantics, the palette only common filtering, focus, preview, and picker interaction. Snapshot builders live in the workspace, hosts, editor, theme, snippets, and Git providers; the root supplies live values. Hidden status-bar state and labels are owned by the workspace status registry using the same snapshot contract.

Submenu pages describe themselves: `SubmenuDescriptor` carries title, icon, placeholder, empty hint, count noun and an optional preview-reset action; `SubmenuItem` may add a section, icon, search terms and a live-preview action. Static items use the palette's Smart matcher; dynamic-row providers retain control of their query semantics and ordering. The palette keeps no per-page tables.

The palette records only explicitly activated root commands. Its versioned query associations and usage counts stay in the user's config directory, are bounded and clearable, and never include dynamic submenu queries. `commandPalettePersonalizeSearch` is a user-only setting; the setting does not move search history into Settings storage.

Row actions are `SubmenuAction::{RunCommand, Drill, Owner(PaletteAction)}`. A `PaletteAction { owner, kind, args }` is routed by `labonair-command-palette-runtime::PaletteActionHandlerRegistry` to the single handler registered under `owner`; the producing crate owns the vocabulary and exposes typed constructors/decoders, and `labonair-shell::actions` only forwards the active window/application context.

## Keymap registry

Every command-capable action may register a keybinding descriptor. The keymap module owns keymap file loading and persistence, the versioned JSONC document shape and built-in default assets, contexts and precedence, conflict detection, display formatting, and user overrides. It contains no feature behavior: a feature owns its action and stable command ID; keymap only maps that ID to input. The keymap editor is a keymap surface, not a Settings category.

- `keymap::adapter::load` is the loading boundary: it takes the command registry, builds the known-action vocabulary and owner-default layer, and returns one immutable snapshot with effective bindings and diagnostics. A platform shell installs the snapshot into GPUI but does not reimplement loading, validation, recovery, or layering.
- The editor-facing `KeymapDocument` keeps the original user source authoritative and exposes parsing/validation as derived state. Saving writes the source unchanged, so invalid or unknown entries are diagnosed, never silently normalized.
- Persisted action names resolve once through `keymap::runtime::command_for_action` into `CommandId`, then map to a concrete platform action. GPUI context predicates stay in the adapter; no duplicate action-name aliases.
- Palette and other surfaces consume effective bindings by `CommandId`. The old `ShortcutId`/`SHORTCUTS` cheat-sheet model is gone; owner descriptors are the only default source and the keymap runtime owns resolution and conflicts.
- `labonair-keymap-ui` is the presentation sibling: it takes a `KeymapManagementSnapshot`, provides filtering, diagnostics, and an explicit raw-JSONC action; it does not read files on the GPUI thread, resolve commands, or keep a second shortcut registry. `KeymapManagementView` is hosted by `labonair-workspace` as the single `Keymap` workspace tab; the titlebar global menu and the `Open Keymap` command (`CommandId::OpenKeymapJson`) both route to `Workspace::open_keymap_tab`.
- Key modes ([ADR 0033](adr/0033-key-modes-in-keymap-file.md)): `keymap::EnterMode`/`ExitMode`/`ExitAllModes` are keymap actions, not palette commands. `labonair_keymap_ui::modes::install` takes the platform adapter's bindings (action, mode, label); `labonair_keymap_ui::status_item::registration` and `hints::KeySequenceHints` are the owner's status item and overlay, placed by the shell.
- Compatibility aliases: `settings::OpenShortcuts` is accepted only for existing keymap files and resolves to `Open Keymap` (`OpenKeymapJson`, historical name kept for file compatibility); it has no palette entry, menu, or Settings page. `connections::OpenHostSettings` is likewise an alias of `settings::OpenHosts`, which opens the Settings `Hosts` page (ADR 0007). Command ids are `namespace::PascalCase`; every renamed id stays readable through `LEGACY_ALIASES` ([ADR 0029](adr/0029-command-id-naming-and-legacy-aliases.md)). New actions use the command/keymap contracts.

## Theme registries

The themes module owns separate color-theme and icon-theme registries. Each entry has a stable ID, display name, metadata, and a complete or layered definition. Preview is transactional: navigation applies a temporary preview, confirmation persists the ID. The global menu exposes both through the command palette; neither is a Settings management page.

Built-in themes ship with the app. The icon-theme catalog contains Labonair (`default`) and Material Icon Theme (`material-icon-theme`), bundled with their SVGs and selected via the same preview/commit flow. Icon themes may keep color data embedded in SVGs; monochrome themes use the Explorer foreground tint. Downloaded and user-authored theme extensions are deferred until a concrete workflow and owner exist and are not part of this contract.

## Settings owner-surface registry

`labonair-settings` owns the startup-scoped `SettingsSurfaceRegistry` for capability-owned Settings links. Each contribution has a stable `SettingsSurfaceId`, searchable row metadata, Settings page placement, and an open callback. IDs are unique in the Settings surface namespace; duplicate IDs, empty metadata, and conflicting page metadata are rejected. Contributions are static for the application lifetime and consumers receive an immutable snapshot used by navigation and search. Opening delegates to the canonical capability surface; Settings owns no linked feature's state or persistence, and the registry has no persistence or refresh. The root invokes each owner's registration function and injects the live window/workspace callback; it keeps no parallel row metadata, and adding a contribution does not touch the Settings renderer.

## Tab-icon registry

`labonair-workspace` owns `TabIconRegistry` ([ADR 0052](adr/0052-tab-icon-registry.md)), the only mapping from a pane to its icon. Rule ids are `namespace.name` (`program.node`, `ssh.zap.lost`, `agent.codex`); duplicates and rules without artwork are errors. Tiers rank `Agent` > `Activity` > `Kind`; within a tier the last registration wins. Conditions are `IconMatch` values (`Kind`, `Agent`, `Process`, `AnyProcess`, `ShellFailed`, `Ssh`, or a `When` predicate over `TabIconQuery`). Built-ins are the default; owners add rules at startup with `TabIconRegistry::contribute`. No persistence or refresh. To add a built-in icon: a glyph entry in `scripts/gen-tab-icons.py`, re-run it, add the rule.

## Panel and status-item registries

Panels register identity, title, icon, supported docks, and a view factory. Status items register identity, placement metadata, badge behavior, and a view factory. The shell hosts the surface; feature modules own content and actions. Contracts live in `labonair-panel`.

Port forwards ([ADR 0016](adr/0016-multi-hop-jump-routes-and-port-forwards.md)) contribute:

- Status item `forwards` (`labonair-forwards-ui`): right side, group 1, order 15, show-on-demand (`is_empty` while no forward exists, like Transfers); popover lists forwards grouped by host.
- Palette commands (category `Connections`): `Port Forwards: New…` (`forwards::New`), `Port Forwards: Start Saved…` (`forwards::StartSaved`), `Port Forwards: Stop…` (`forwards::Stop`), `Port Forwards: Stop All` (`forwards::StopAll`), `Port Forwards: Manage` (`forwards::Manage`), `Jump Hosts: Edit Route…` (`connections::EditJumpRoute`) and `Open SSH via…`. Submenu rows come from the owner's `ForwardsCommandProvider`; the query also accepts the ssh quick syntax (`-L`/`-R`/`-D`).
- Typed handler contribution: the forwards view emits `labonair_forwards::ForwardsUiEvent` (`New`, `Close`, `Restart`, `Toggle`, `StopAll`, `Manage`, `EditRoute`, `CopyAddress`, `OpenInBrowser`, prompt answer); the shell subscribes once and routes it to the workspace and Settings. No shell-side command table.

## Activity registry

**ADR 0018 migration status (audit P-03).** Built-in `CommandId` constants in `labonair-command-palette-core` are a shrinking compatibility block guarded by a ratchet test (`builtin_constant_count_only_decreases`; ADR 0018/0030). Owner-defined ids resolve by action name against the live registry (`labonair_keymap::runtime::command_among`, legacy names first through `canonical_action_name`), never through a core table. Migrated: `labonair-editor::command_ids` (the 80 ids its provider owns). Remaining in core, by id namespace: `editor::` (29: workspace-owned diff/preview/mode toggles, `OpenFile`, `GoToSymbol`), `terminal::` (27), `pane::` (23), `tab::` (20), `git::` (18), `view::` (14), `settings::` (5), `forwards::` (5), `debug::` (3), `workspace::`, `snippets::`, `search::`, `connections::`, `app::` (2 each), and `sidebar::`, `keymap::`, `command_palette::` (1 each). Migrate one owner at a time and lower the ratchet in the same change.

**Spaces, session and background-host commands (audit K-02/K-03/R-06).** Owner-defined ids, no core constants. Workspace (`labonair-workspace::command_ids`): `space::New` (auto-named), `space::Switch` and `space::Join` (submenus `spaces-switch` / `spaces-join`, rows show `N tabs · M open · not joined`), `space::Rename`, `space::Close` (the ADR 0027 close flow), `session::SaveNow`, `workspace::ToggleSessionRestore` (takes effect on next start). Terminal (`labonair-terminal::command_ids`): `terminal::KillSession`, `terminal::TakeResizeControl`, `terminal::ReconnectToHost` (focused hosted terminal), `terminal::ShowHostStatus`, `terminal::RemoveExitedBackgroundSessions`. The background-host commands share the `Terminal: Background Host — …` title group (`Recover`, `Restart`, `Quit and Stop All Sessions`, `Show Status`, `Remove Exited Sessions`; ids unchanged); `Restart` asks through a notification action that names the session count and that all windows are affected.

`labonair-activity::ActivityRegistry` is the sole owner of "work is running" state shown in the statusbar. A feature announces work with `ActivityCenter::begin` and clears it with `finish`; a failure with no other surface begins as `ActivityKind::Failure` and stays until dismissed. Entries may carry a `key` (one language server shared by many editors announces once), a `show_after` delay (short runs never flash the bar), progress, and data-only cancel/click action ids interpreted by the owner via `ActivityActionEvent`; closures are never stored. Failures that already publish a notification do not also publish an activity. Transfers are excluded and keep their badge.

## Notification center

`labonair-notifications-core` is the single user-message registry. It accepts structured notifications (kind, title, summary, optional details, source, timestamp, actions, optional toast presentation, deduplication metadata), keeps records until dismissed or cleared, and exposes read state for the statusbar badge. It renders no UI and runs no timers. The GPUI adapter stores no closures: owner actions return later as stable action IDs, while typed external-URL targets are handled by the notifications adapter.

Publishing a notification is the complete user-message path: no feature-local duplicate banner for the same event. A notification may opt into a short-lived toast presentation; its retained record remains available in the dropdown after the toast expires or is closed. The notifications module owns both presentations, and the shell only composes its toast overlay. Toast timers affect transient visibility only. Producers without an explicit toast policy continue to appear only in the dropdown.

The dropdown groups warnings and errors as Problems and other entries as Activity. Search, clear-all, severity cues, and notification actions are owned by the notifications UI. Actions remain data-only: owner actions emit a stable action ID, while a typed external-URL target is opened by the notifications adapter.

This is a direct notification builder and center contract, not a separate toast-provider registry: there is one registry owner and no discovery or multi-provider lifecycle to manage. See [ADR 0011](adr/0011-actionable-notification-presentations.md).

Transfer UI publishes a retained terminal-state notification with a toast and a `Show transfers` action only while its queue is closed. It owns the action and opens its existing queue; progress and recovery state remain in the transfer registry ([ADR 0012](adr/0012-transfer-notifications.md)).

Explorer file-operation notifications may offer `Open destination`. Explorer retains the destination by notification ID, loads it when the action is activated, and emits `ExplorerEvent::OpenDestination`; the shell forwards this typed event to Workspace solely to open the Explorer dock ([ADR 0013](adr/0013-explorer-notification-navigation.md)).

## Transfer registry

`labonair-transfers::TransferRegistry` is the sole owner of transfer lifecycle state. It lives for the application session and retains queued, active, paused, failed, cancelled, and completed records until the user clears terminal history. It consumes typed `TransferEvent`s and exposes immutable `TransferSnapshot`s. `TransferService` is the action contract (enqueue, cancel, conflict/file-error resolution); `TransferEventSource` is the read-only event boundary. `labonair-transfers-ssh` translates the raw adapter event bus once; no workspace or statusbar code decodes raw event names. The statusbar-hosted `labonair-transfers-ui` view is the canonical presentation and emits only a typed completion signal for the SFTP pane refresh. History is in-memory; durable history needs a separate persistence decision and schema.

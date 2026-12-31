# Module and Crate Rules

Related: [`architecture.md`](architecture.md) (layers, dependency rules, crate map), [`registries.md`](registries.md).

## 1. Ownership

Every capability has exactly one owning module, responsible for its domain models, state and lifecycle, backend operations, UI, commands and keybindings, emitted notifications, persistence, and unit/integration tests. No other module duplicates this.

Each product capability has exactly one canonical capability crate, the default home of its public contract and core behavior. If it grows, sibling `-ui`, `-storage`, or `-integration` crates may be added inside the same module; they are an implementation split, not a new owner. A crate never mixes unrelated product capabilities.

> One product capability has one owning module and one canonical capability crate. More crates are allowed only as named siblings within that module and only when a real boundary exists.

This prevents both mixed god-crates and forests of empty facade crates.

## 2. When to create a module or crate

Create a **module** when a capability has its own user intent, lifecycle, state, or persistence (SSH, SFTP, transfers, themes, backgrounds, hosts, notifications). A visual primitive or one-line helper is not a module: reusable buttons, lists, badges, and other controls belong to `labonair-ui-kit`.

Split a module into **multiple crates** when at least one holds: core logic is testable without GPUI; UI and backend have different dependency needs; persistence is an independent boundary; several consumers need a stable contract; compilation isolation materially helps; a platform integration must be isolated. Do not split to mirror a theoretical layer. A new crate needs one responsibility, a current consumer or independent test boundary, and a public API that reduces coupling.

```text
crates/<capability>/             # canonical capability crate (may hold UI+backend for a small capability)
crates/<capability>-ui/          # optional GPUI views and interaction
crates/<capability>-storage/     # optional substantial persistence boundary
crates/<capability>-integration/ # optional external protocol/platform adapter (e.g. -ssh, -transport)
crates/<capability>-host/        # optional injected contract so consumers avoid depending on the owner
```

Every sibling exposes a narrow public API. Public APIs contain domain values, commands, events, traits, and registration functions; they do not expose internal GPUI entities, storage schemas, or implementation-specific widgets unless the owning layer requires it.

## 3. Feature change workflow

Before: identify the owning module; define the user flow and canonical entry point; define the public contract and events; check for an applicable registry or UI-kit component; document new settings, commands, persistence, and notifications.

During: keep state and behavior in the owner; send user-visible messages through notifications; use UI-kit components; add no shell conditionals; test the contract and the user flow; update `scripts/crate-graph.toml` if a new edge is intentional. A feature registers its own commands, keybindings, panels, status items, theme entries, and notification action handlers through the typed registries; the composition root only calls registration functions and injects services.

Before completion: remove compatibility code made obsolete by the change; verify all affected surfaces; update the relevant normative doc or ADR; run the verification gates ([`architecture.md`](architecture.md) §11).

## 4. Removal and migration

Removing a capability requires checking command IDs, keymap entries, settings, persistence, migrations, registries, status items, menus, docs, and tests. Do not keep dead UI compatibility.

For a migration, write down the current owner and all consumers, establish the target contract and owner, and move one boundary at a time. Keep any temporary adapter behind a named removal condition, update the matrix and `crate-graph.toml` together, and delete the old registration and compatibility path once consumers moved; never run two implementations in parallel indefinitely.

## 5. Capability matrix

The authoritative index of product capabilities: one owner, one canonical crate, one canonical entry point per row. Siblings remain under the same owner. The Application row makes the composition boundary visible; it has a coordination responsibility instead of a capability. Reusable foundation crates are listed in [`architecture.md`](architecture.md) §3. Reopen a deferred or removed capability only through an explicit product decision and an owner-backed contract.

| Capability | Disposition | Contract / domain crate | UI crate | Storage / integration | Canonical entry point | Current state |
|---|---|---|---|---|---|---|
| Application composition | Keep / simplify | `labonair-shell` | `labonair-shell` | named integration siblings composed by the shell | App startup | Construction and registration only. |
| Workspace | Redesign | `labonair-workspace` | `labonair-workspace` | `labonair-layout` (GPUI-free pane tree, geometry, drop zones); `labonair-workspace-storage` (`workspace.db`, opened by the session server only); `labonair-power` | Horizontal tab strip (top or bottom), or Tabs dock panel when `tabsLocation == "sidebar"`; Spaces popover | Server-authoritative Spaces and tabs ([ADR 0007](adr/0007-server-authoritative-workspace.md)); behavior in [`workspace-model.md`](workspace-model.md). |
| Backgrounds | Keep / isolate | `labonair-background`, `labonair-background-host` | `labonair-background` | local image storage, decoded cache | Themes page hosts the Background owner editor (inline surface; no modal) | Rendered through the injected `BackgroundHost`. |
| Terminal | Keep / isolate | `labonair-terminal-core` (GPUI-free engine, PTY, scrollback, Kitty image state), `labonair-terminal` | `labonair-terminal` + workspace integration | `labonair-terminal-host` (server `labonair-host`); `HostControl` | Terminal tab or standalone terminal | The terminal core parses direct Kitty PNG/RGB/RGBA transfers and cell placements; the workspace paints them. Detached snapshots include image state ([ADR 0006](adr/0006-session-host.md)); wire format in [`host-protocol.md`](host-protocol.md). |
| Editor | Keep / isolate | `labonair-editor` | `labonair-editor-ui`, hosted by Workspace | filesystem adapter; local language servers and project trust (ADR 0015) | Editor tab or standalone editor | Preview is an editor content form (see capability notes). |
| Filesystem | Keep | `labonair-filesystem` | consuming feature UI | local filesystem and watcher | Explorer/editor consumers | Sole provider of data and config paths. |
| SSH | Keep / redesign entry points | `labonair-ssh` | SSH connection surface | `labonair-ssh-transport`: russh, auth, jump chains, prompt broker | Host action or standalone SSH | Jump chains and prompt broker ([ADR 0009](adr/0009-jump-routes-and-port-forwards.md)). |
| SFTP | Keep / isolate | `labonair-sftp` | `labonair-sftp-ui` (browser view and pane-scoped commands, hosted by Workspace) | `labonair-sftp-ssh`: russh-sftp adapters | Host action or standalone SFTP | Workspace resolves SFTP command targets and owns remote-editor staging; transfer queue is separate. `SftpView::active_location()` publishes the active side and directory (`SftpEvent::LocationChanged`) for the statusbar breadcrumb, and rows drag out to other apps ([ADR 0022](adr/0022-gpui-outgoing-file-drag.md)). `SftpServices` carries one `TransferHandle`. The panes own a pane-internal clipboard (copy, cut, paste, duplicate; same-pane operations run locally or through `SshRemoteCommandService::copy`, cross-pane paste queues a transfer, cut across panes is refused) and a configurable toolbar (`sftpQuickActions`). |
| Hosts | Redesign | `labonair-hosts`, `labonair-hosts-host` | `labonair-hosts-ui` | `labonair-persistence`, credentials, SSH/SFTP siblings | Titlebar global menu / palette → Settings `Hosts` page ([ADR 0003](adr/0003-settings-owner-surfaces.md)) | Settings embeds the owner view; saved forwards in `hosts.tunnels`. |
| Port forwards | New | `labonair-forwards` | `labonair-forwards-ui` | `labonair-ssh` contract; engine `labonair-ssh-transport::forwards`; host protocol `SshForward*` | Statusbar item `forwards` (only while forwards exist) + palette commands | GPUI-free core; UI sibling dispatches through `labonair-commands` ([ADR 0005](adr/0005-commands.md), [ADR 0009](adr/0009-jump-routes-and-port-forwards.md)). |
| Credentials | Keep / isolate | `labonair-credentials` | Hosts UI consumer | `labonair-secrets`, keychain | Host management | Extracted. |
| Transfers | Redesign | `labonair-transfers` | `labonair-transfers-ui` (queue and app-scoped commands) | `labonair-transfers-ssh`: SFTP worker and adapters | Statusbar Transfers badge | Conflict prompts go to the initiating connection; SFTP uploads and downloads enqueue through the transfer owner. `TransferHandle` bundles `TransferService` and `TransferEventSource` and owns `enqueue_and_wait`. |
| Git / source control | Keep / isolate | `labonair-git` | `labonair-panel-scm` (panel, Project Diff and its request mapping; Workspace hosts the Diff tab and the handlers), `labonair-panel-git-graph` | `labonair-git-transport`: local/remote Git execution and adapters | Source Control panel / palette | Contracts and integration isolated. |
| Explorer | Redesign | `labonair-panel-explorer`, `labonair-explorer-host` | `labonair-panel-explorer` | `labonair-filesystem`; shell-injected SSH/SFTP adapter | Explorer dock panel | No `workspace`/`ssh`/`sftp` edges. |
| Snippets | Keep / isolate | `labonair-snippets`, `labonair-snippets-host` | `labonair-panel-snippets` | persistence; `labonair-snippets-ssh` SSH executor | Snippets panel / palette | No `workspace` edge. |
| Settings | Redesign | `labonair-settings` | `labonair-settings-ui` | `-settings-content`, `-settings-json`, `-settings-macros` | Settings window | See [`settings.md`](settings.md). |
| Keymap | Redesign | `labonair-keymap` | `labonair-keymap-ui` | keymap file, binding registry | Titlebar global menu → Settings › Keymap; command palette | Settings embeds the owner editor as a full-page surface ([ADR 0003](adr/0003-settings-owner-surfaces.md)); includes key modes, mode status item and chord hints. |
| Command core | Redesign | `labonair-commands-core` (UI-free types), `labonair-commands` (`Commands` registry, dispatcher, `Actor`/`Scope`/`Access` pipeline, SSH host block) | none | `TargetResolver` (implemented by `labonair-workspace`), `HostAccessSource` (implemented by `labonair-shell`), owner crates register descriptor and handler | none | Every front end runs a command id plus arguments through `dispatch`/`dispatch_user` ([ADR 0005](adr/0005-commands.md)); mutating owner methods are `pub(crate)`. |
| Command Palette | Redesign | `labonair-command-palette-core` (presentation types) | `labonair-command-palette` | typed providers with owner-contributed search terms and page metadata; rows run a command id, arguments and optional target, live previews use `PreviewHandlerRegistry` (ADR 0005) | Titlebar global menu / global shortcut | Owns ranking and personalization ([`registries.md`](registries.md)). |
| Activity indicator | New | `labonair-activity` | `labonair-activity-ui` | none; producers: Git, SSH, language servers, Updates, Explorer, SFTP | Statusbar activity item (left cluster) | Transfers keep their own badge. |
| Automation events | New | `labonair-automation-core` | None | owner adapters composed by the shell | Public typed event API | See [`automation.md`](automation.md). |
| Automation control | New | `labonair-control`, `labonair-cli` | `labonair-control` (transport/protocol), `labonair-cli` (arguments/output) | typed owner handlers; app dispatch | User-only local CLI and opt-in same-user socket | Off by default ([`automation.md`](automation.md)). |
| Agent skill setup | New | `labonair-cli` | `labonair-cli` | Claude Code / Codex skill directories | CLI commands and confirmed palette action | Preserves foreign content ([`automation.md`](automation.md)). |
| Scripting | New | `labonair-scripting` | `labonair-scripting-ui` (GPUI runtime: load, command sync, pumps, reload) | `ScriptSink` supplied by Shell (settings, keymap, notifications, file watching); owner commands through the command registry | User config `init.lua` and palette commands | See [`scripting.md`](scripting.md). |
| Notifications | Redesign | `labonair-notifications-core` | `labonair-notifications` | typed Workspace presentation preferences | Statusbar dropdown plus opt-in toast or macOS system delivery | One registry for retained entries; the Notifications owner selects transient delivery and toast position ([ADR 0004](adr/0004-notifications-and-problems.md)). |
| Themes (color and icon) | Redesign | `labonair-theme`, `labonair-theme-ui` | `labonair-theme` (runtime + catalogs); `labonair-theme-ui` (settings→store policy, Settings link, palette handler) | none | Titlebar global menu → Themes / Icon Themes → palette submenu | No remote distribution. |
| Updates | Keep / isolate | `labonair-updater` | `labonair-updater-ui` | release manifest, signed artifact verification, macOS installation | Settings/global menu update action | macOS install only. |
| Onboarding | Redesign | `labonair-onboarding` | `labonair-onboarding` | per-installation progress file in the data dir; consumes `labonair-ssh` `SshConfigService` | First launch (workspace tab), then palette `Onboarding: Open` | See capability notes. |
| AI | Keep | `labonair-ai` | none while the AI frontend is parked | provider/session persistence | AI panel / workspace context (frontend removed) | Backend retained; frontend parked. |

Command ids live in each capability owner's `command_ids` module (for example, `labonair-editor::command_ids`, `labonair-workspace::command_ids`, and `labonair-terminal::command_ids`) and use that owner's `namespace::PascalCase` namespace ([ADR 0005](adr/0005-commands.md)). `CommandId` is an open value in `labonair-commands-core`; the registry contract is described in [`registries.md`](registries.md).

Foundation crates that own no capability (`labonair-util`, [ADR 0001](adr/0001-modular-product-architecture.md); the path provider in `labonair-filesystem`, [ADR 0001](adr/0001-modular-product-architecture.md)) are listed in [`architecture.md`](architecture.md) §3, not in this matrix.

## Capability notes

**Editor preview.** The editor tab has two content forms, `ViewMode::Source` and `ViewMode::Preview`; there is no preview tab kind. `labonair-editor-ui` owns `PreviewView`, the Markdown parser and classification (`preview_mode`). Images and PDF open directly in Preview; text kinds toggle with `editor::TogglePreview` (no side-by-side). Each view group (split pane onto the same file) chooses its form independently and the choice is persisted per pane. Markdown renders in a centred reading column.

**Onboarding.** A singleton workspace tab, never a modal; the workspace only hosts the view the shell supplies. Steps are registry contributions (`OnboardingStep`, namespaced ids, duplicates are errors) and write through existing owners. Progress is per installation in `<data_dir>/onboarding.json`, not a setting. The page opens while an applicable step is incomplete. The host import step never carries identity paths or credentials and masks address, port and user by default.

**Agent activity.** Workspace reads `workspace.agentIntegrations` and `workspace.notifications.agentActivity`. It recognizes `Working`, `Blocked`, `Error`, and `Done`, publishes status events and configured alerts, and owns tab markers and pane navigation. `labonair-notifications` chooses in-app or system delivery for transient notification records.

**Agent keep-awake.** `workspace.agentIntegrations.keepAwake` (default off) and `keepAwakeCooldownMinutes` (default 10). Workspace holds an OS request while an agent is unfinished or in Error, then uses the configured cooldown after all agents finish; `labonair-power` adapts `caffeinate -i` on macOS.

### Explicit product dispositions

Surfaces, strategies, or predecessor behaviors that are not independent ownership boundaries:

| Item | Decision | Consequence |
|---|---|---|
| Duplicate Settings management surfaces for Hosts, Themes, Icon Themes, Shortcuts | Remove | Settings embeds the Keymap and Hosts owner surfaces (ADR 0003); owners keep state and persistence. |
| Toast notifications | Integrate | Selected events use the retained notification's opt-in transient presentation; toast and dropdown share one record and actions ([ADR 0004](adr/0004-notifications-and-problems.md)). |
| Feature-local operation-error banners | Remove | Failures publish notifications; dialogs and field validation remain only where a decision or correction is needed. |
| Jump-host primary menu/badge | Remove surface, keep capability | Jump hosts stay in SSH connection configuration/execution; no statusbar item or menu of their own. Multi-hop routes are shown on the connection (tab title, hover, loading screen), in the hosts list and via palette entries ([ADR 0009](adr/0009-jump-routes-and-port-forwards.md)). |
| Remote theme/icon-theme downloads | Open | Owner, trust model, and service boundary must be defined before implementation. |
| User theme-file import/export (local `.json`) | Open | Existing code stays dormant until an owner exposes a defined workflow. |
| Static shell-wide command tables | Remove | Commands and submenus are contributed by owners through the command registry. |

### Rules for changing the matrix

1. Add a row before adding a product capability, with exactly one owner and one canonical crate; name siblings in the same row.
2. A new crate needs one responsibility, a current consumer or test boundary, and a real dependency/lifecycle/storage/platform reason; visual primitives go to `labonair-ui-kit`.
3. Record the canonical entry point first; alternate entry points delegate to it and never duplicate behavior.
4. Update the matrix and `scripts/crate-graph.toml` in the same change as a new internal edge or ownership move.
5. Do not delete a row because a feature is parked; mark its disposition. Remove it only on an explicit `remove` decision with data/command migration complete.


## Problems (ADR 0004)

`labonair-problems` owns the problem registry: every problem kind is a `ProblemSpec` (id, severity, `Blocking` or `Transient`, actions, log). Owner crates declare specs in their own `problems.rs` (`transient!` macro or blocking statics). Blocking problems render the UI-kit `state_screen` in place of the surface; transient ones are published through `Notification::problem`/`problem_titled`. No feature builds its own error card or toast text.

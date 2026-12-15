# Labonair Product Contract

## Product identity

Labonair is a fast, keyboard-first Dev-Op workspace for local and remote work, combining terminal, SSH, SFTP, editor, Git, and AI capabilities without becoming a terminal emulator or a traditional IDE. The primary unit is a workspace: a project, a remote environment, or a temporary collection of tools ([`workspace-model.md`](workspace-model.md)). Every tool also supports standalone use without project context.

## Goals

1. Make local and remote development tasks fast to start and easy to finish.
2. Give terminal and remote workflows first-class status.
3. Keep the default interface quiet and intentional; make power features discoverable by keyboard.
4. Let features evolve independently without inconsistent UI or cross-module coupling.
5. One interaction model, one visual language, one location per responsibility.

## Non-goals

- Labonair owns its scope, interaction model, implementation, and assets. Product behavior is specified by this contract, the capability matrix ([`modules.md`](modules.md)), and the design system.
- Marketplace, remote extension index, accounts, collaboration, and hosted-service workflows need an explicit product decision, capability owner, service contract, and security and distribution review first. Local extensions are covered by the product decision below; they do not approve these workflows.
- Settings keeps typed value ownership; capability management stays with its owner and is exposed through its canonical entry point ([`settings.md`](settings.md)).
- No feature is preserved merely because it existed in the Tauri predecessor.

## Principles

- **Simple by default.** Only the active task occupies permanent UI; secondary actions use the command palette, contextual menus, or focused dialogs.
- **Keyboard-first, mouse-complete.** Every user-invokable action exposes a stable command ID; frequent navigation and workflow actions ship with a default binding, rare or destructive ones stay reachable through the palette. No important workflow is mouse-only.
- **One responsibility, one home.** Each feature has one canonical owner (a module with one canonical capability crate, plus siblings only for real boundaries) and one primary entry point; alternates are allowed only for discoverability without duplicated logic. Users experience one coherent feature.
- **Local and remote parity.** Equivalent workflows share workspace concepts; differences live in the owning module, not in shell-wide special cases.
- **Progressive replacement.** Existing implementation is reused only if it satisfies this contract; compatibility code is temporary with a removal plan.
- **Deliberate scope.** The capability matrix defines feature scope; every retained capability has an owner, entry point, contract, and acceptance evidence. Deferred or removed work stays out of scope until a product decision reopens it.

## Product surfaces

The permanent chrome has four zones and one overlay layer:

1. **Titlebar** — tabs and one global menu button. Absent with the tabs in the sidebar ([ADR 0002](adr/0002-panes-and-shell-chrome.md)).
2. **Workspace** — active tab content and split panes.
3. **Docks** — registered panels on the left, right, or bottom.
4. **Statusbar** — panel controls on the left; global status and information items on the right.
5. **Overlay layer** — command palette, dialogs, focused pickers, other explicitly modal surfaces.

No feature adds a new permanent global strip, badge row, or shell toolbar without an ADR showing existing surfaces cannot host it.

## Product decisions

- One universal tab bar manages workspace content (Editor, Terminal, Source Control, Git Graph, DiffView, Onboarding, feature views).
- Themes and icon themes are selected through command-palette submenus with live preview.
- Hosts are selected through a command-palette submenu; `Enter` opens SSH, `Shift+Enter` opens SFTP.
- The titlebar global menu opens Keymap in Settings and exposes Themes, Icon Themes, and Hosts. Keymap management is the owner's full-page surface on Settings › Keymap; host management is the Hosts owner's full-page surface on Settings › Hosts (below Keymap, [ADR 0003](adr/0003-settings-owner-surfaces.md)). Host selection stays a palette submenu.
- Notifications are retained entries in the statusbar dropdown. Producers may opt into a brief toast for selected events; the toast and dropdown share the same entry and actions ([ADR 0004](adr/0004-notifications-and-problems.md)).
- Transfers are a statusbar item with progress and history.
- Jump hosts (multi-hop chains, [ADR 0009](adr/0009-jump-routes-and-port-forwards.md)) are part of connection configuration and execution, not a standalone menu or statusbar item; the route is shown on the connection (tab title, hover, loading screen) and reachable from the palette.
- Port forwards (local, remote, dynamic) are a first-class capability with a statusbar item that appears only while forwards exist, palette commands, and per-host saved forwards.
- AI and agent workflows follow the same owner-first design as other capabilities.
- Local Lua scripting (`init.lua`) and later local extension packages are in scope by owner decision (2026-12-02). Scripting is implemented ([ADR 0012](adr/0012-luau-scripting.md)); extension packages still need an owner, permission model and review. A marketplace, accounts, a hosted service, or a remote extension index is **not** approved.

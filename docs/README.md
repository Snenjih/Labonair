# Labonair documentation

Authority order when sources disagree: the user's current decision → these documents → accepted ADRs → open tasks ([tasks/](tasks/)) → everything under `archive/`.

| Document | Content |
|---|---|
| [product.md](product.md) | Product identity, non-goals |
| [architecture.md](architecture.md) | Layers, dependency rules, composition root, runtime, repository layout |
| [modules.md](modules.md) | Module/crate rules and the capability ownership matrix |
| [registries.md](registries.md) | Registry contracts (commands, panels, themes, …) |
| [workspace-model.md](workspace-model.md) | Project vs. standalone workspaces, panes, tabs |
| [settings.md](settings.md) | Settings ownership, value model, scope, persistence and UI contract |
| [design-system.md](design-system.md) | UI-kit and visual consistency rules |
| [host-protocol.md](host-protocol.md) | Detached session host wire protocol: framing, versions, messages, compatibility |
| [security.md](security.md) | Threat model, trust boundaries, secrets, AI guards, remote access, detached host |
| [scripting.md](scripting.md) | User `init.lua` scripting contract and current runtime status |
| [cli.md](cli.md) | Headless `labonair` CLI commands and current control-client support |
| [resume.md](resume.md) | Session restore matrix and OSC 7577 program-resume status |
| [automation-events.md](automation-events.md) | Versioned public event vocabulary and delivery guarantees |
| [control-protocol.md](control-protocol.md) | Local same-user automation control socket protocol |
| [automation.md](automation.md) | MCP bridge: grants, limits, tool catalog |
| [performance.md](performance.md) | Budgets and baselines |
| [testing.md](testing.md) | Visual verification and native capture runbook |
| [release.md](release.md) | Versioning, packaging, signing (conditional), updater, CI/release workflows, rollback, platforms |
| [gotchas.md](gotchas.md) | Non-obvious GPUI / terminal / settings / build API discoveries, grouped by topic |
| [LICENSES.md](LICENSES.md) | Third-party license notes |
| [ideas/](ideas/) | Non-normative exploratory ideas |
| [tasks/](tasks/) | Task queue (`rework/`) and archived historical tasks |
| [adr/](adr/) | Accepted architecture decision records |
| [archive/](archive/) | Superseded ADRs, old roadmap and audits — historical only |

## ADR index

| ADR | Title | Status |
|---|---|---|
| [0001](archive/adr/0001-crate-decomposition.md) | Decompose the `ui` monolith into ~22 crates | Superseded by 0003 (archived) |
| [0002](archive/adr/0002-app-event-bus.md) | Keep the `AppEvent` bus; add `BackendEventBridge` | Superseded by 0003 (archived) |
| [0003](adr/0003-modular-product-architecture.md) | Establish the modular product architecture | Accepted |
| [0004](archive/adr/0004-editor-internal-splits.md) | Editor-internal splits | Superseded by 0005 (archived) |
| [0005](adr/0005-universal-panes.md) | Universal panes: every tab is a pane group | Accepted (item 7 amended by 0007) |
| [0006](adr/0006-settings-hosts-owner-surfaces-inline.md) | Settings may host owner surfaces inline | Accepted |
| [0007](adr/0007-hosts-settings-page.md) | Hosts management is a full-page Settings surface | Accepted |
| [0008](adr/0008-onboarding-module.md) | Onboarding module, shown as a workspace tab | Accepted |
| [0009](adr/0009-detached-session-host.md) | Detached session host | Accepted (multi-client exclusion superseded by 0010; lifecycle and orphan rules partly superseded by 0026) |
| [0010](adr/0010-shared-workspaces-and-multi-client-detached-sessions.md) | Shared Workspaces and multi-client Detached sessions | Accepted; implemented in code (protocol v4); completion gates open (R07-008) |
| [0011](adr/0011-actionable-notification-presentations.md) | Actionable notification presentations | Accepted |
| [0012](adr/0012-transfer-notifications.md) | Transfer terminal notifications | Accepted |
| [0013](adr/0013-explorer-notification-navigation.md) | Explorer notification navigation | Accepted |
| [0014](adr/0014-native-os-notifications-and-toast-lifetime.md) | Native OS notifications and fixed toast lifetime | Accepted |
| [0015](adr/0015-preview-merged-into-editor.md) | Preview merged into the Editor | Accepted |
| [0016](adr/0016-multi-hop-jump-routes-and-port-forwards.md) | Multi-hop jump routes and first-class port forwards | Accepted |
| [0017](adr/0017-unified-typography-pipeline.md) | Unified typography pipeline (UI/editor/terminal) | Accepted |
| [0018](adr/0018-open-command-and-submenu-contracts.md) | Open command and submenu contracts | Accepted |
| [0019](adr/0019-smart-command-palette-search.md) | Smart, personalized command-palette search | Accepted |
| [0020](adr/0020-agent-driven-keep-awake.md) | Agent-driven keep-awake | Accepted |
| [0021](adr/0021-shared-util-crate.md) | Shared std-only util crate | Accepted |
| [0022](adr/0022-single-data-dir-provider.md) | Single data-dir provider | Accepted |
| [0023](adr/0023-protocol-v4-typed-errors-and-list-ids.md) | Protocol v4: typed session errors and ListSessions request ids | Accepted |
| [0024](adr/0024-per-session-scrollback-and-per-connection-auth-sock.md) | Per-session scrollback and per-connection ssh-agent socket | Accepted |
| [0025](adr/0025-async-host-control-contract.md) | Asynchronous Host-Control contract | Accepted |
| [0026](adr/0026-session-lifecycle-close-quit-orphans.md) | Session lifecycle: close, quit and orphans | Accepted |
| [0027](adr/0027-space-lifecycle-leave-and-delete.md) | Space lifecycle: leave and delete | Accepted |
| [0029](adr/0029-command-id-naming-and-legacy-aliases.md) | Command id naming and legacy aliases | Accepted |
| [0030](adr/0030-terminal-cursor-force-style-and-font-fallbacks.md) | Terminal cursor force style and user font fallbacks | Accepted (extends 0017) |
| [0031](adr/0031-terminal-program-notifications.md) | Terminal program notifications and their forwarding through the detached host | Accepted |
| [0032](adr/0032-agent-status-alert-channels.md) | Agent status alert channels and macOS attention adapters | Accepted |
| [0033](adr/0033-key-modes-in-keymap-file.md) | Key modes in the keymap file format | Accepted |
| [0034](adr/0034-typed-commands-and-public-ids.md) | Typed command arguments, explicit targets, results and public ids | Accepted |
| [0035](adr/0035-public-automation-event-catalog.md) | Public automation event catalog | Accepted |
| [0036](adr/0036-local-automation-control-socket-and-cli.md) | Local automation control socket and CLI | Accepted; settings path superseded in part by 0049 |
| [0037](adr/0037-cli-settings-validation.md) | CLI settings validation | Accepted |
| [0038](adr/0038-luau-user-scripting-runtime.md) | Dedicated Luau runtime for user scripting | Accepted; process/filesystem restriction superseded by 0047 |
| [0039](adr/0039-async-user-settings-reload.md) | Asynchronous user settings reload | Accepted |
| [0040](adr/0040-per-process-control-sockets.md) | Per-process control sockets | Accepted |
| [0041](adr/0041-cli-path-install-link.md) | Confirmed CLI PATH install link | Accepted |
| [0042](adr/0042-script-callback-lifecycle.md) | Script callback lifecycle | Accepted |
| [0043](adr/0043-program-resume-protocol.md) | Program resume protocol and ownership | Superseded by 0044 |
| [0044](adr/0044-program-resume-phase-one-scope.md) | Program resume phase-one scope | Accepted |
| [0045](adr/0045-agent-skill-installation.md) | User agent-skill installation | Accepted |
| [0046](adr/0046-deferred-power-user-settings-and-extensions.md) | Deferred power-user settings and extensions | Accepted |
| [0047](adr/0047-user-script-host-bridge.md) | User script host bridge | Accepted; remaining UI, dynamic status, function-binding, and layout APIs superseded by 0048 |
| [0048](adr/0048-defer-lua-ui-and-contribution-apis.md) | Defer Lua UI and dynamic contribution APIs | Accepted |
| [0049](adr/0049-move-control-socket-setting-to-general.md) | Move the control socket setting to General | Accepted |
| [0050](adr/0050-no-titlebar-with-sidebar-tabs.md) | No titlebar with sidebar tabs; remove the header Zen setting | Accepted |
| [0051](adr/0051-settings-visibility-and-single-density.md) | Conditional Settings rows and one density control | Accepted |
| [0052](adr/0052-tab-icon-registry.md) | Tab-icon registry and tile artwork | Accepted |

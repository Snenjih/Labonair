# Labonair Architecture

Related: [`product.md`](product.md), [`modules.md`](modules.md), [`registries.md`](registries.md), [`workspace-model.md`](workspace-model.md), [`settings.md`](settings.md), [`design-system.md`](design-system.md). Machine-readable crate graph: [`scripts/crate-graph.toml`](../scripts/crate-graph.toml).

## 1. Objective and terms

Labonair is a single native Rust application built with GPUI, composed from independently owned feature modules. The composition layer connects modules; it contains no business logic. The architecture optimizes for:

- **Isolation:** a module owns its state, behavior, UI, persistence, and tests.
- **Consistency:** shared interaction and visual behavior comes from foundation crates.
- **Replaceability:** a module can be rewritten or removed without rewriting unrelated modules.

Terms:

- **Capability:** a user-facing ability (SSH, SFTP, terminal, themes, transfers).
- **Module:** the complete ownership boundary of one capability.
- **Capability crate:** the canonical Rust crate of one product capability; the default home of its contract and core behavior. It never contains unrelated capabilities.
- **Sibling crate:** an additional crate inside the same module, only for a real core/UI, storage, or integration boundary. Splitting never splits ownership.
- **Composition root:** startup code that constructs services and invokes registration functions (`labonair` and `labonair-shell` only).
- **Registry:** an extensible collection of metadata and providers owned by a foundation or host contract (see [`registries.md`](registries.md)).
- **Workspace:** a runtime context of tabs, panes, tools, and optional project/remote identity (see [`workspace-model.md`](workspace-model.md)).

Every product capability has exactly one owning module and one canonical capability crate. Foundation crates are not product capabilities and have one explicit, reusable responsibility.

## 2. Layers and dependency rules

```text
Application composition   labonair / labonair-shell
        ↓
Workspace orchestration   workspace, tabs, panes, docks, sessions
        ↓
Feature modules           terminal, editor, ssh, sftp, hosts, transfers, git, themes,
                          keymap, notifications, command-palette, settings, ai, ...
        ↓
Foundation / platform     ui-kit, theme-tokens, gpui-ext, filesystem, secrets, persistence
```

Layer labels in `scripts/crate-graph.toml` (`application`, `product`, `integration`, `foundation`) describe a crate's role, not its owner: a product owner may have a foundation contract sibling and an integration sibling.

| Layer | Responsibility | May depend on |
|---|---|---|
| `application` | Process startup, shell composition, window actions, service wiring. | Anything, through explicit composition edges. |
| `product` | User-facing capabilities, workspace orchestration, panels, presentation. | Foundation contracts/services; other capabilities only via typed contracts, registries, or events. |
| `integration` | Concrete protocol/process/filesystem/external-service adapters. | UI-free capability contracts and foundation services. |
| `foundation` | Values, contracts, UI primitives, persistence, errors, platform services. | External libraries and lower foundation crates; never product modules. |

Rules:

1. Dependencies point downward. Foundation crates never depend on product crates, the shell, or the binary.
2. Feature crates never depend on `labonair-shell` or on another feature's private types/state. A feature may depend on another module's public contract crate when its user flow requires it, never on its private state or feature UI.
3. Integration crates implement typed contracts; they never become a second owner of product state. Concrete integration code belongs in the owning module's named sibling crate and is injected through its public contracts. No capability code is added to an application-composition crate.
4. Core crates do not depend on GPUI unless their state genuinely requires it. UI-free engines (`ai`, `editor`) stay UI-free transitively.
5. `labonair-ui-kit` contains no product-specific behavior and renders against `labonair-theme-tokens` (a foundation leaf), never the `labonair-theme` feature crate.
6. Panels never depend on another panel; the panel contract (`labonair-panel`) stays below Workspace and the shell.
7. Persistence and secrets are reached through narrow service contracts.
8. Shared discovery uses a typed registry only when there are multiple providers or consumers; a single caller gets a narrow typed contract.
9. A dependency that cannot be explained by ownership, a typed contract, a registry, or composition wiring is a boundary defect. Every new edge needs a reason (manifest entry or ADR); removed edges are removed from manifest, code, and docs.
10. The graph is acyclic.

Contract crates that keep the graph acyclic:

- `labonair-commands-core` is the UI-free command contract: identity, arguments, descriptors, actors, targets and errors. Capability crates depend on it for command metadata and do not depend on palette UI.
- `labonair-commands` owns the GPUI `Commands` registry, which keeps descriptors and handlers together, resolves command names and dispatches with target-based host policy.
- `labonair-commands` is the GPUI-facing execution bridge. Owner crates contribute handlers that capture their own entities and services, and owner UI code that dispatches user actions may call it directly; the shell supplies only the active window/application context. It must never become a product facade or hold a central feature dispatch table.
- A UI may depend on another capability's public command ids when an existing user flow triggers that action; it dispatches through `labonair-commands` and does not call the capability's methods. `labonair-settings-ui` uses this edge for the Terminal-owned background-host controls.
- `labonair-command-palette-core` holds palette page/submenu presentation types and values palette and workspace views share (`KeybindDisplay`, `PaletteWorkspace`). Palette runs carry a command id, arguments and target. Only composition roots depend on the palette view crate.
- `labonair-background`, `labonair-theme-ui`, and `labonair-keymap-ui` register Settings entry points through the public `labonair-settings::SettingsSurfaceRegistry` contract. These edges expose only surface metadata and an owner callback, not Settings storage or another feature's state. `labonair-shell` depends on `labonair-keymap-ui` to compose its registration function.

The dependency guard is `scripts/check-crate-deps.sh` (`scripts/check_crate_deps.py`). It requires a manifest entry for every workspace crate, enforces a per-crate allow-list of workspace dependencies, acyclicity, and transitive must-not-reach invariants (panels do not reach the shell or each other; the panel contract and `ui-kit` stay below product modules; UI-free engines reach no UI crate). Tolerated transitional edges are listed in `scripts/crate-graph.toml` with a removal condition, review trigger, last-reviewed date, and review interval (the checker does not enforce these yet). A green check means "no untracked violation", not "migration complete".

## 3. Crate map

The workspace has the crates below (verify with `ls crates/` and `scripts/crate-graph.toml`). Sibling crates are added only for a demonstrated dependency, lifecycle, storage, or platform boundary; do not pre-create empty `-core`/`-ui` crates.

### Application

| Crate | Role |
|---|---|
| `labonair` (`crates/app`) | Binary and process entry point. |
| `labonair-shell` | Permanent chrome, composition wiring, native window shell. |

### Foundation

| Crate | Responsibility |
|---|---|
| `labonair-gpui-ext` | GPUI helpers and small shared primitives. |
| `labonair-theme-tokens` | Design tokens (`Theme`, `RadiusScale`, `ThemeMetrics`, `ActiveTheme`, colour structs, `IconThemeContent`) and the `UiTheme` accessor contract. Leaf below `ui-kit`; `labonair-theme` depends on it, not the reverse. |
| `labonair-ui-kit` | Reusable components: buttons, inputs, lists, dropdowns, dialogs, icons, badges, disclosure, sliders, tabs (classic and floating), empty states, motion engine and exit-state helper, generic pane bar/frame, grouped Settings widgets. See [`design-system.md`](design-system.md). |
| `labonair-filesystem` | Local filesystem abstractions and watchers; the only provider of `paths::data_dir()` (`<data_local_dir>/Labonair`) and `paths::config_dir()` ([ADR 0001](adr/0001-modular-product-architecture.md)). |
| `labonair-power` | Platform sleep-prevention request handle; currently implemented on macOS. |
| `labonair-errors` | Structured, UI-free domain error contract and recovery metadata. |
| `labonair-events` | UI-free in-process transport primitives for adapter-level events. Owns no product event vocabulary or state; SSH and Transfers translate raw events into their own typed contracts. No feature semantics or second global event registry may be added. |
| `labonair-automation-core` | UI-free public automation event catalog and bounded subscriber contract ([ADR 0011](adr/0011-automation-control.md)); feature owners adapt their typed events into this vocabulary. It does not depend on feature modules or replace `labonair-events` transport primitives. |
| `labonair-control` | Same-user Unix control protocol and framed client/server transport ([ADR 0011](adr/0011-automation-control.md)); dispatches only through typed owner handlers. Per-process socket naming is defined by [ADR 0011](adr/0011-automation-control.md). |
| `labonair-cli` | Headless-capable CLI parser, presentation, and confirmed PATH-link operation and the separate `labonair-cli` executable bundled next to the app ([ADR 0011](adr/0011-automation-control.md)); it starts the app when run without arguments. Per-instance discovery is defined by [ADR 0011](adr/0011-automation-control.md). |
| `labonair-scripting` | User-only Luau worker, staged contributions, and typed host-call protocol ([ADR 0012](adr/0012-luau-scripting.md)); no GPUI or shell dependency. |
| `labonair-scripting-ui` | GPUI runtime of scripting: startup load, command sync, event and host-call pumps, reload ([ADR 0012](adr/0012-luau-scripting.md)); the composition root supplies the `ScriptSink` for settings, keymap, notifications and file watching. |
| `labonair-util` | Std-only, dependency-free leaf with tiny shared primitives: poison-tolerant `sync::lock`, `hash::fnv1a`, unix-epoch `time` helpers, `fs::atomic_write` and `fs::create_private_dir_all` (ADR 0001). No product logic. |
| `labonair-secrets` | Keychain and secret references. |
| `labonair-persistence` | Shared SQLite connection and schema lifecycle; feature modules own their stores and queries. |
| `labonair-panel` | GPUI panel, dock, and status-item contracts (traits and registries, no feature views) for workspace-owned surfaces. |
| `labonair-terminal-integration` | UI-free OSC 7/133 shell-integration payloads shared by local PTY and remote SSH adapters. |
| `labonair-activity` | UI-free registry of running work shown in the statusbar. |
| `labonair-*-host` (`background-host`, `explorer-host`, `hosts-host`, `snippets-host`) | Narrow injected contracts so a consumer does not depend on the providing capability (e.g. `RemoteExplorerService`, `SnippetExecutionHost`, `BackgroundHost`, `HostView`). |

### Capability modules

One row per capability, with canonical crate and siblings: the [capability matrix](modules.md).

Transport and integration splits are contract-first:

- `labonair-ssh` and `labonair-sftp` own UI-free contracts; `labonair-ssh-transport` and `labonair-sftp-ssh` own concrete implementations and receive SSH state and the raw event transport explicitly. The composition root wires them; no broad backend package owns transport code.
- Explorer consumes remote listings through `RemoteExplorerService`; the shell adapts `labonair-sftp`/`labonair-ssh` services into it. Remote roots support browse, create, rename and delete; their rows are not draggable and accept no drops (no move or copy-in).
- Transfers are separate from the SFTP browser contract. The shell and SFTP only connect services and submit typed transfer requests; the statusbar owns the trigger/anchor, not transfer state.
- SSH lifecycle events follow the same rule: `labonair-ssh` exposes typed event sources; shell composition supplies adapters; Workspace owns only the GPUI bridges and feature reaction and never subscribes to a transport adapter directly.

## 4. Composition root

Only `labonair` and `labonair-shell` may know all concrete feature modules. They:

- initialize platform services; construct the GPUI application, window shell, and workspace entities;
- load settings, themes, keymap, persistence, secrets;
- construct integration adapters (SSH, SFTP, Git, transfers) and inject them into owner-defined contracts;
- call owners' registration functions (panels, commands, status items, notifications, palette providers, Settings surfaces) and connect typed events;
- select the initial workspace and recoverable startup state.

They must not: contain SSH/transfer logic, theme definitions, settings field definitions, or feature-specific rendering; store feature state or duplicate feature persistence; contain a feature-name switch for command, panel, status, or notification behavior; expose a backend facade every feature calls instead of its owner; add a second settings, notification, command, or surface registry; reinterpret an owner's domain events; reach into private module state when a typed contract exists; or serialize a feature's private state into Settings.

Concretely: `shell/src/actions.rs` sends palette runs through `Commands` and previews through their own registry; it has no feature-specific command table. The shell installs the keymap snapshot returned by `keymap::adapter::load` into GPUI and wires file watching.

For each injected service, the contract (owner or shared foundation crate), adapter (integration or composition boundary), construction site, and failure behavior must be identifiable. If construction needs a new permanent shell surface, write an ADR first and show that no existing surface can host it.

```text
configuration and platform services → typed capability contracts
  → owner registration and feature views → typed events back through the root
```

## 5. Communication, commands, and persistence

Use the smallest mechanism that fits: (1) a direct trait for a synchronous request; (2) a typed event for an asynchronous state change; (3) a registry for discoverable multi-provider contributions; (4) a shared identifier/value type only with stable domain meaning. Stringly typed global events, arbitrary global mutable state, and cross-module entity mutation are prohibited in new code. The event bus is a transport boundary: each module translates external events into its own typed state, and user-visible messages go to the notification center.

Persistence follows the same ownership: the owner writes its own file or store through a narrow boundary. The root may order migrations and provide services only.

**Command dispatch.** Owners register a descriptor and handler together in `Commands`. UI surfaces call `dispatch_user` or `dispatch_user_to`; control, CLI, and Lua call `dispatch` as `Actor::Automation`. The dispatcher validates arguments and scope, resolves the target and declared `HostReach`, loads host policy off the foreground thread for Automation, checks every resolved host and typed host argument, resolves again to close the policy race, then awaits the owner handler. User dispatch captures the source window and reports failures through Notifications. A targeted call keeps its target and does not change focus unless the command requests it. See [ADR 0005](adr/0005-commands.md).

Command and keymap plumbing (details in [`registries.md`](registries.md)):

- Palette rows carry a command id, JSON arguments and target; dynamic rows are built from the owner snapshot and current query. Page navigation and preview requests remain palette-specific values ([ADR 0005](adr/0005-commands.md)).
- Persisted keymap action names resolve against registered descriptors through `keymap::runtime::command_among`. Platform adapters map the resulting command id to the generic GPUI action; they must not add a second string alias table. Rich GPUI context predicates remain an adapter concern, while portable resolution uses typed command contexts.
- Command owners publish default bindings on the command descriptor; the keymap module turns them into the default layer and applies the user keymap as override. No feature-wide default-shortcut table exists.
- Command owners publish aliases and search terms on command/submenu contracts. The palette prepares searchable documents, applies Smart ranking, and stores bounded local root-command usage; Settings search continues to use the separate legacy `match_score` behavior.
- The keymap editor keeps raw JSONC source separate from its parsed view so comments, unknown commands, and malformed edits are never lost in a round trip.

## 6. UI ownership

Feature crates own feature-specific views; `labonair-ui-kit` owns reusable visual and interaction primitives. Features use the kit for buttons, dropdowns, lists, menus, inputs, badges, popovers, dialogs, and standard rows, and may compose but not fork its styling. New shared behavior is added to the kit first, with a documented API and a component test. The kit is a component boundary, not a product module: it may provide generic buttons, inputs, lists, menus, dropdowns, dialogs, badges, tabs, disclosure, scrolling, and focus behavior, but knows nothing of hosts, themes, transfers, or other capabilities.

`modal_overlay` and `dialog_surface` are the shared modal scrim and dialog card; they standardize placement and visuals only — focus, dismissal, validation, and decisions stay with the owning feature.

## 7. Workspace shell and pane model

### Chrome

Zones: titlebar when tabs are at the top, workspace content, docks (left/right/bottom), bottom tabbar when tabs are at the bottom, statusbar (panel toggles left, info items right), and an overlay layer (see [`product.md`](product.md)). Workspace chrome state (dock membership, open/closed, active panel, size, zoom, primary dock edge) is runtime layout state persisted by `labonair-workspace` in `workspace-layout.json`; it is not `SettingsContent` and never project settings. Shared Space/tab/pane/lease/revision/change-log state lives in the server's `workspace.db` via `labonair-workspace-storage` and reaches the app through `ServerWorkspace` pushes; see [ADR 0007](adr/0007-server-authoritative-workspace.md).

- **Titlebar** is a shell surface, not a feature owner. Its single global-menu button publishes `TitlebarEvent` intent; the composition root routes it to Settings, the Keymap Settings page, a palette page, or the Settings `Hosts` page (`WorkspaceEvent::OpenHosts`, [ADR 0003](adr/0003-settings-owner-surfaces.md)). The menu uses the shared `popover_menu`, anchored to the button and flipped at window edges; no second menu or feature behavior.
- **Tab strip** renders in the titlebar by default. `appearance.tabBarPosition == "bottom"` places the strip and global menu directly above the statusbar and removes the top titlebar. In both no-titlebar layouts, upper pane bars and side-dock strips move the window, and the owning top corner reserves the platform window controls ([ADR 0002](adr/0002-panes-and-shell-chrome.md)). With `tabsLocation == "sidebar"` the strip renders in the Tabs dock panel, owned and registered by `labonair-workspace` (a thin wrapper; the tab list and behavior stay with the tab owner); the global menu sits in the panel footer or the window-controls corner when that panel is hidden. `Workspace` reconciles dock membership with the setting.
- **Workspace context.** `labonair-workspace::context` owns the UI-free distinction of identity (`Standalone`/`Project`) and activity (`Empty`/`Active`). Requests needing a platform surface the workspace cannot present (native project picker, Settings window) are typed `WorkspaceEvent`s for the shell. Identity changes use the single `WorkspaceTransition` (`OpenProject` / `ReturnToStandalone`); a terminal cwd event is never a transition. Details in [`workspace-model.md`](workspace-model.md).

Inside `labonair-workspace`, everything one pane owns is one `PaneRecord`, so teardown is one removal; editor documents are keyed separately because several panes can show one. SSH connect (`SshConnect`), port forwards (`PortForwards`), remote edits (`RemoteEdits`) and project search (`ProjectSearch`) are controllers with their own state; `Workspace` calls them and reacts to their typed events.

The pane model, drag and drop, hover list and session snapshot are in [`workspace-model.md`](workspace-model.md#pane-model-adr-0002).

## 8. Runtime lifecycle

Initialization is explicit and ordered:

1. platform/runtime services;
2. persistence, secrets, settings, keymap stores;
3. theme registry and active theme;
4. notification center and transfer service;
5. command, panel, status-item, and theme registrations;
6. workspace and shell;
7. optional feature workers.

I/O is asynchronous. The GPUI foreground thread only performs bounded state updates and rendering. The rule is that no startup or render path does blocking filesystem, network, process, or database work (use async tasks or `spawn_blocking`, return descriptive errors for predictable failures). Host control (status, list, kill, ack, stop, restart) goes through the asynchronous `HostControl` (`crates/terminal/src/host_control.rs`) with hard timeouts. New terminal and SSH panes are created without waiting for the host (`DaemonHost::deferred`, `SshHostedHost::deferred`): input and size are buffered until the session exists, and a failure ends the pane with the reason. Existing host sessions (restore, opening a background terminal) are attached the same way, on a worker thread: a restored pane that cannot attach falls back to a new shell or a new SSH connection, and a background terminal gets its tab only once attached.

A feature is integrated only when traceable through these states:

| State | Owner | Required evidence |
|---|---|---|
| `construct` | Composition root | Concrete service and owner contract wired without a duplicate owner. |
| `register` | Owning module | Commands, panels, status items, notifications, palette providers use canonical registries. |
| `load` | Owner plus injected services | Settings, persistence, or remote state loads asynchronously; failure is typed. |
| `render` | Owning UI crate | View uses `labonair-ui-kit`, preserves shell zones, has native visual evidence when UI changes. |
| `interact` | Owning module | User actions update owner state and emit typed events. |
| `persist` | Owning module | Values and lifecycle state written through the capability's persistence boundary. |
| `shutdown` | Root and service owner | Tasks, sessions, watchers, windows release resources without blocking the GPUI thread. |

For a lifecycle change, record: owner and crate; construction site and injected contract; entry point and affected shell zones; state transitions, persistence, notifications, events; failure, retry, cancellation, shutdown behavior; and source, test, or native visual evidence for each claim. A successful build proves only the paths it covers, not visual layout, ownership, or remote runtime behavior.

## 9. Repository layout

```text
Labonair-rust/
├── crates/                 # one folder per crate (see §3)
│   ├── app/                # binary and process entry point
│   ├── shell/              # permanent chrome and composition wiring
│   ├── <capability>/       # canonical capability crate
│   ├── <capability>-ui/    # optional sibling UI boundary
│   ├── <capability>-host/  # optional injected consumer contract
│   ├── <capability>-ssh/   # optional transport/integration boundary
│   └── ...                 # foundation crates
├── docs/                   # normative contracts (this tree)
│   ├── adr/                # accepted decisions
│   ├── ideas/              # non-normative proposals; binding only once accepted into docs/ or an ADR
│   └── tasks/              # open task queue
├── reference/              # gitignored frozen predecessor copy; read-only, never a dependency
├── scripts/                # dependency guard, crate-graph.toml, packaging, capture tooling
├── packaging/  vendor/
└── target/                 # build output; never an architectural dependency
```

Placement rules:

- Every product capability has one canonical crate; siblings only for a real boundary (UI vs. UI-free logic, independent persistence, platform integration, or a stable contract consumed by several modules). No empty `core`/`api`/`facade` crates.
- Stable domain values, traits, and typed events live in the owner's public contract or a clearly named foundation contract. Feature behavior belongs to the owner, never to `shell`, `workspace`, or a backend merely because those can reach it. Reusable controls go to `ui-kit`. Platform and storage implementations are injected at the composition root. Compatibility adapters sit next to the boundary they bridge with a documented removal condition.
- A small capability may be a single `lib.rs`; a larger one may use optional files `domain.rs`, `state.rs`, `contract.rs`, `registry.rs` (only with multiple providers/consumers), `commands.rs`, `view.rs`, `storage.rs`, `integration.rs`. These are not a requirement to create files without a responsibility.
- The frozen predecessor is consulted for migration evidence only; it is not imported or treated as architecture authority.
- When an ownership or dependency rule changes, update the relevant doc, [`modules.md`](modules.md), and `scripts/crate-graph.toml` in the same change.

## 10. Adding and migrating a capability

1. Record the user flow, disposition (`keep`, `redesign`, `defer`, `remove`), owner, canonical entry point, and canonical crate in the capability matrix ([`modules.md`](modules.md)).
2. Define the owner's domain state, public typed contract, events, persistence, commands/keybindings, notifications, and UI-kit components. Choose a direct trait, typed event, or registry by number of providers/consumers; no registry by default.
3. Implement state, behavior, UI, and tests inside the owner; register through typed registration APIs, never a second central table.
4. Wire concrete implementations only in the composition root; consumers use public contracts or immutable snapshots.
5. In a migration, move the contract first, then adapters and consumers. Mark each compatibility path with a removal condition, update the matrix and `crate-graph.toml`, and remove the old path before calling the migration complete.

No new abstraction, permanent surface, or sibling crate without a current consumer and documented boundary. A capability with no current workflow is removed or parked outside the permanent surface.

## 11. Verification

Architecture changes require `cargo fmt --check`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `scripts/check-crate-deps.sh` (all run by `scripts/check.sh`), and a visual check for any UI or layout change ([`testing.md`](testing.md)).

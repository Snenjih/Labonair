# ADR 0001: Modular product architecture

## Status

Accepted

## Context

Terminal, editor, SSH, SFTP, hosts, transfers, themes, keymap, notifications, command palette, settings, Git and AI are independent capabilities that must work both inside and outside a project workspace. A shared backend crate, settings-owned management screens, static palette tables and a shell that knows feature behavior make each of them harder to change.

## Decision

Labonair uses capability-owned modules with explicit composition at application startup.

1. Each capability has one owner responsible for its state, UI, backend behavior, persistence, commands, notifications and tests.
2. A module may be split into core, UI, storage and integration crates only where that creates a real dependency or lifecycle boundary.
3. Foundation crates provide reusable infrastructure and UI primitives and contain no product-specific behavior.
4. Cross-module interaction uses typed contracts, typed events or registries.
5. The shell and app crates compose modules and render permanent surfaces; they implement no feature behavior.
6. Settings contain values only. Hosts, themes, icon themes, keymap editing, transfers, notifications and command registration have separate module ownership.
7. Notifications are persistent statusbar-dropdown entries. Producers may opt into a toast; there are no feature-local error surfaces ([ADR 0004](0004-notifications-and-problems.md)).
8. The command palette is a registry consumer. Dynamic submenus are contributed by providers, not held in a central feature table.

9. `labonair-util` (`crates/util`) is a foundation leaf crate depending only on `std`: `sync::lock`, `hash::fnv1a`, `time::{now_millis, now_secs}`, `fs::{atomic_write, create_private_dir_all}`.
10. It contains only generic primitives: no product logic, domain types, GPUI or async runtime.
11. It has no external and no workspace dependencies; `scripts/crate-graph.toml` declares it with an empty edge list.

12. `labonair-filesystem::paths` is the provider of `data_dir()` and `config_dir()`. The data directory is `Labonair` (capital L) under `dirs::data_local_dir()`; the config directory is `labonair` under `~/.config` (under `dirs::config_dir()` on Windows).
13. Application crates obtain these directories from `paths` (or receive them from the composition root, e.g. `AppComposition::new` takes `paths::data_dir()`) and do not call `dirs::data_dir`, `dirs::data_local_dir` or `dirs::config_dir` for them.

14. A feature view that Workspace shows in a pane lives in its owner's crate: the SFTP browser in `labonair-sftp-ui`, Project Diff in `labonair-panel-scm`. Workspace only hosts it: it constructs the view with injected services, handles its typed events and calls its public methods.

## Consequences

- Feature changes compile and test within narrower boundaries; new commands, panels, status items, themes and notifications need no central-table edits.
- Explicit contracts and registration code add some boilerplate.
- Module ownership must be reviewed whenever a feature spans several capabilities.
- Buttons, lists and similar primitives belong to the UI kit, not to separate capability crates.
- Each helper has one tested implementation and needs no new dependency edge.
- Anything beyond these primitives belongs in an owning capability crate.
- One data directory on every platform.
- `labonair-settings` and `labonair-keymap` depend on `labonair-filesystem` (a foundation leaf).
- The `labonair` CLI and the `labonair-host` binary run without `labonair-filesystem` and compute their own paths from `dirs`; they must stay consistent with `paths` by hand.

# 0022: Single data-dir provider

## Status

Accepted

## Context

Two different data directories were in use. `AppComposition` (via `crates/app/src/main.rs`), `workspace::session` (`snapshot_path`), `workspace::recent_projects` (`store_path`) and `shell::window_state` (`state_path`) used `dirs::data_dir()/labonair`, while `labonair_filesystem::paths::data_dir()` is `dirs::data_local_dir()/Labonair`. On macOS (case-insensitive APFS) both resolve to `~/Library/Application Support/Labonair`; on Linux they are two directories (`~/.local/share/labonair` vs `~/.local/share/Labonair`) and on Windows `%APPDATA%` vs `%LOCALAPPDATA%`. `config_dir()` was likewise re-implemented, with `expect` panics, in `labonair-settings` and `labonair-keymap`.

## Decision

- `labonair-filesystem::paths` is the only provider of `data_dir()` and `config_dir()`. The data directory is `Labonair` (capital L) under `dirs::data_local_dir()`. No other crate calls `dirs::data_dir`/`data_local_dir`/`config_dir` for these locations.
- `AppComposition::new` receives `paths::data_dir()`.
- `paths::migrate_legacy_data_dir()` runs once at startup before `data_dir()` is first used. With `legacy = <base>/labonair` and `target = <base>/Labonair`:
  - legacy missing: nothing to do;
  - legacy and target are the same directory (same device and inode, i.e. a case-insensitive filesystem): nothing is touched, ever;
  - target missing: the legacy directory is renamed to the target;
  - both exist and are distinct: legacy is merged into target recursively. Entries absent in the target are moved; directory pairs recurse; file/file and type conflicts stay in legacy and are reported, never overwritten or deleted. The legacy directory is removed only if it ends up empty (`remove_dir`, never `remove_dir_all`).
  - The migration is idempotent, tolerates `NotFound` races from a concurrent instance, and failures are logged and non-fatal.
- The legacy directory name `labonair` carries the removal condition: remove the migration after two minor releases past 1.0.x, or when no installs of pre-0022 builds can plausibly remain (no telemetry exists, so this is a judgement call); revisit 2027-06-01.

## Consequences

- One data directory on every platform; Linux/Windows users of earlier builds get their data moved on first start.
- Conflicting files remain in the legacy directory and are logged with `log::warn!` for manual resolution.
- `labonair-settings` and `labonair-keymap` gain a `labonair-filesystem` edge (foundation leaf, no cycle).
- Supplements ADR 0009/0010 storage locations; their relative paths under the data dir are unchanged.

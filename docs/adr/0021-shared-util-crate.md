# 0021: Shared std-only util crate

## Status

Accepted

## Context

Small primitives were copy-pasted across crates: a poison-tolerant `Mutex` lock helper (7 copies), FNV-1a hashing (2), unix-epoch timestamps (9), and atomic file writes / private (0700) directory creation with ad-hoc permission handling. `labonair-filesystem` and `labonair-errors` are not leaves (they pull heavy dependencies), and low-level crates such as `labonair-terminal-host` and `labonair-credentials` must not depend on them just for these helpers.

## Decision

- Add `labonair-util` (`crates/util`), a foundation leaf crate that depends only on `std`: `sync::lock`, `hash::fnv1a`, `time::{now_millis, now_secs}`, `fs::{atomic_write, create_private_dir_all}`.
- It may contain only such generic primitives. No product logic, no domain types, no GPUI, no async runtime.
- It must remain dependency-free: no external crates and no workspace crates. `scripts/crate-graph.toml` declares it with an empty edge list.

## Consequences

- Duplicated helpers can be migrated to a single tested implementation without new dependency edges.
- Growth of the crate needs scrutiny; anything beyond these primitives belongs in an owning capability crate.

## Status

`✅ Done`

## Owner

- Module: Automation event contract
- Capability-matrix row: [`../../modules.md`](../../modules.md)
- Composition entry point: app/shell construction and owner event adapters

## Goal

Publish a versioned, typed event catalog for automation consumers with bounded asynchronous delivery and consistent events from local and detached terminal sessions.

## Scope

- In scope: `labonair-automation-core`, typed event catalog and fanout, app lifecycle, terminal, and agent-status source adapters, detached-host parity, contract/security documentation.
- Follow-up owner publishers: settings/theme/workspace lifecycle, SSH, transfers, and `agent.session_reported` (WP8). Their stable public event descriptors are present; producers belong with the respective feature-owner work packages.
- Out of scope: control socket transport and CLI (WP6), Lua subscriptions (WP7), resume reports (WP8), extensions (WP11).

## Contracts and ownership

- Public domain values: `crates/automation-core`.
- Service traits or typed events: versioned `AutomationEvent`, `EventDescriptor`, and bounded subscriber API in `labonair-automation-core`.
- Registry contributions: owner-defined stable event descriptors; no global string event bus.
- UI surface: None.
- Shared UI-kit components: None.

## Dependencies

- Existing edges removed: None.
- New edges: `labonair-automation-core` depends on serialization/value foundations only; app composition depends on event owners to adapt their typed events.
- Dependency verifier change: register crate and explicit allowed edges in `scripts/crate-graph.toml`.

## Persistence and migration

- Settings: None.
- Storage: None.
- Compatibility: additive detached-host protocol fields; older peers remain readable.

## User-visible behavior

- Canonical entry point: public event API, consumed later by control socket and Lua.
- Notifications: None.
- Inline errors/toasts: None.

## Implementation plan

1. Define event envelope, descriptors, schemas, and bounded nonblocking subscribers → verify contract tests.
2. Adapt owners and detached terminal event protocol → verify local/host parity and secret exclusion tests.
3. Update ownership, protocol, and security docs → verify full gates and diff check.

## Acceptance criteria

- [x] Ownership and public contract are explicit.
- [x] Each WP5 event has a stable descriptor and payload field-contract test.
- [x] Delivery is asynchronous and bounded; slow consumers receive `events.lagged` without blocking producers.
- [x] Events include required envelope identity/time fields and exclude secrets, credentials, resume commands, and clipboard contents.
- [x] Detached-host terminal events map to the same public event vocabulary; existing typed protocol values were sufficient, so no wire additions were needed.
- [x] `scripts/check.sh` and `git diff --check` pass.

## Notes and follow-ups

ADR 0035 records the public event contract boundary. Next task: R14-007 (WP6 control server and CLI).

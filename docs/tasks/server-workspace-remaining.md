# Server-authoritative workspace: remaining work

Status: in-progress
Owner crate: `labonair-workspace` (client projection), `labonair-terminal-host` (server), `labonair-layout`

## Goal

Finish [ADR 0007](../adr/0007-server-authoritative-workspace.md): the server owns Spaces, tabs, the split tree, revisions and persistence; the app only sends intents and renders pushes. Phases 1-3e, 4, 5a, 5b, 6 and the skew policy (ADR 0006, ADR 0008) are in code: layout crate, server store with connection-bound leases, server-created sessions, push-driven tab and pane intents (`tab_intents.rs`), read-only other Spaces, disconnected pane screen, `general.serverLifetime`, snapshot restore, `InProcessHost` and the SQLite revision poll are gone.

## Open acceptance items

- [ ] Move the remaining direct (non-intent) mutations to server intents, then delete `plan_changes` (capture-and-diff, `crates/workspace/src/shared_workspace.rs`): SSH and editor tabs, tabs opened by commands, splits of SSH and SFTP panes, splits and ids from automation commands, moves between tabs, detaching and merging, pane labels, Space name and identity.
- [ ] Native window check of the server path (see `native-verification.md`, "Server workspace"); each phase was gate-tested only.
- [ ] Latency of intents over the local socket stays imperceptible during drag and resize; if not, add client-side preview with server confirmation.
- [ ] Decide what happens to unsaved editor buffers when the app dies (client leaves persist only path and cursor).

## Verification gates

`scripts/check.sh` and `git diff --check`.

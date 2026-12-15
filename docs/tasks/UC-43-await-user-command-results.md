# UC-43 - Await results from user commands
Status: open
Owner crate: `labonair-scripting`, `labonair-commands`, `labonair-shell` (capability rows in [docs/modules.md](../modules.md); script action contract in [ADR 0012](../adr/0012-luau-scripting.md), command execution in [ADR 0005](../adr/0005-commands.md))
## Goal
Return the completed result of a `user::` command handler to its caller instead of reporting only that the action started.
## Open acceptance items
- [ ] Keep the command task pending until the script action returns, then propagate its JSON result or error through the dispatcher.
- [ ] Await completion without blocking GPUI; cancellation and timeout must settle the caller without leaving a stale waiter.
- [ ] Test delayed success, handler error, timeout/cancellation, and a second independent command completing while the first is pending.
## Verification gates
scripts/check.sh and git diff --check (plus focused tests)

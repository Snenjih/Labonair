# UC-40 - Filter automation events by host policy
Status: open
Owner crate: `labonair-automation-core`, `labonair-control`, `labonair-shell` (capability rows in [docs/modules.md](../modules.md); event contract in [ADR 0011](../adr/0011-automation-control.md), host policy in [ADR 0005](../adr/0005-commands.md))
## Goal
Apply the current SSH host block policy before delivering host-backed events to `events.subscribe` clients.
## Open acceptance items
- [ ] Keep source host identity available until the subscription delivery boundary; drop events from blocked or missing hosts and fail closed when the policy lookup fails.
- [ ] Continue delivering local and allowed-host events without changing their public payload contract.
- [ ] Add regression coverage for allowed, blocked, missing-host, and policy-lookup-failure cases.
## Verification gates
scripts/check.sh and git diff --check (plus focused tests)

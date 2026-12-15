# UC-41 - Document scripting exec and SSH trust boundary
Status: open
Owner crate: `labonair-scripting`, `labonair-commands`, `labonair-shell` (capability rows in [docs/modules.md](../modules.md); scripting trust model in [ADR 0012](../adr/0012-luau-scripting.md), dispatch policy in [ADR 0005](../adr/0005-commands.md))
## Goal
Make clear that trusted scripts can launch local processes with `lab.exec`, while Labonair-mediated SSH actions use `lab.invoke` and the command host policy.
## Open acceptance items
- [ ] Document that `lab.exec` may launch `ssh` or another program with the app user's OS authority; runtime/output limits do not sandbox trusted user code or apply `block_agent_access` to external processes.
- [ ] Distinguish external process access from SSH work dispatched through `lab.invoke`, which remains subject to current host policy.
- [ ] Keep tests for allowed and blocked `lab.invoke` host targets; add coverage if any SSH-facing script behavior changes.
## Verification gates
scripts/check.sh and git diff --check (plus focused tests)

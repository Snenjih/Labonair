# UC-42 - Route MCP command calls through the shared dispatcher
Status: open
Owner crate: `labonair-mcp-server`, `labonair-mcp-core`, `labonair-commands`, `labonair-shell` (capability rows in [docs/modules.md](../modules.md); command policy in [ADR 0005](../adr/0005-commands.md), MCP trust boundary in [ADR 0011](../adr/0011-automation-control.md))
## Goal
Execute MCP command calls through the shared dispatcher as Automation so they inherit argument validation, target resolution, and SSH host authorization.
## Open acceptance items
- [ ] Define a typed MCP request/result mapping for command id, arguments, target, timeout, and stable command errors.
- [ ] Route each MCP command call through `labonair_commands::dispatch` with `Actor::Automation`; deny blocked, unknown, or unreadable SSH host policy state.
- [ ] Preserve MCP authentication and explicit terminal-tab grants for existing terminal tools; do not add a parallel owner-handler path.
- [ ] Test allowed and blocked host targets, invalid arguments, unknown command ids, and dispatcher failures.
## Verification gates
scripts/check.sh and git diff --check (plus focused tests)

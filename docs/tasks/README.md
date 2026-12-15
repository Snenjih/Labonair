# Tasks

Open work only: a backlog and contract reference, not a gate. A direct user instruction always wins; do not refuse a request because it is not the earliest task here. Finished work is deleted (git history is the archive, tag `pre-cleanup-2026-12-06`). Decisions live in [`../adr/`](../adr/), not here. Pending native/visual checks live in [`native-verification.md`](native-verification.md).

## Task file template

Name: `<ID>-<slug>.md`, English, no history, no emoji. Delete the file when done.

```text
# <ID> - <title>
Status: open | in-progress
Owner crate: <crate(s)> (capability row in docs/modules.md)
## Goal
<one observable outcome; link the governing ADR instead of retelling it>
## Open acceptance items
- [ ] <only what is still missing>
## Verification gates
scripts/check.sh and git diff --check (plus focused tests)
```

## Open tasks

| File | State | What is left |
|---|---|---|
| [R07-007](R07-007-transitional-edge-review.md) | open | Checker does not enforce transitional-edge review fields/expiry; re-review 6 edges by 2027-01-07 |
| [R08-010](R08-010-actionable-notifications.md) | in-progress | Publish-to-PR action and toast lifecycle tests |
| [editor-followups](editor-followups.md) | open | Command/keymap audit, gutter alignment and failure notifications, save-policy tests |
| [R10-001](R10-001-ciel-design-system-adoption.md) | open | View sweep (hand-rolled radii/heights/padding), light-theme visual check |
| [R15-001](R15-001-preview-registry.md) | open | Whole task: preview registry, then audio/video on macOS (nothing implemented) |
| [UC-40](UC-40-filter-events-by-host-policy.md) | open | Filter `events.subscribe` deliveries by the current SSH host block policy |
| [UC-41](UC-41-scripting-exec-ssh-trust-boundary.md) | open | Document the trust boundary for `lab.exec`, SSH, and command-dispatched scripting actions |
| [UC-42](UC-42-mcp-command-dispatch.md) | open | Route MCP command calls through the shared dispatcher and Automation host policy |
| [UC-43](UC-43-await-user-command-results.md) | open | Return completed results from `user::` command actions to their callers |
| [server-workspace-remaining](server-workspace-remaining.md) | in-progress | Remaining direct mutations to intents (delete `plan_changes`), latency, unsaved-buffer loss |
| [W2](W2-update-signature-version.md) | open | Bind the version to the update signature; postponed, needs a release signing change |
| [dependency-advisories](dependency-advisory-check.md) | open | Whole task: advisory check for dependencies |
| [app-drive](automated-app-drive.md) | open | Whole task: automated drive of the running app |
| [release-gate](release-gate.md) | open | Run the checks in the release workflow and keep the signing key away from build code; postponed, needs approval |
| [gui-launch-path](gui-launch-path.md) | open | Whole task: find language servers when the app is launched from the GUI |
| [structure-followups](structure-followups.md) | open | Editor pane document model, repeated SFTP contract wrapper, duplicated date algorithm |

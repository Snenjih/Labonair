# structure-followups - Editor pane model and duplicated helpers

Status: open
Owner crate: `labonair-workspace`, `labonair-sftp-ssh`, `labonair-sftp-ui`, `labonair-panel-git-graph`, `labonair-util` (capability rows in docs/modules.md)

## Goal

Each editor document and each shared helper has one representation.

## Open acceptance items

- [ ] Editor panes: replace the owner/alias model (`PaneRecord::alias` in `crates/workspace/src/pane_record.rs`) by documents keyed with their own id, and make the `PaneRecord` content one enum instead of parallel `terminal`/`ssh`/`sftp`/`alias` options.
- [ ] `crates/sftp-ssh/src/contract.rs`: one helper for the wrapper each browser method repeats (clone state and events, get the session, map the error through `handle_sftp_error`).
- [ ] The days-to-date algorithm in `crates/sftp-ui/src/view/entries.rs` and `crates/panel-git-graph/src/panel_git_graph.rs` duplicates `crates/util/src/time.rs`; use `labonair-util`.

## Verification gates

scripts/check.sh and git diff --check (plus focused tests)

## One target resolver

`terminal.wait` (`crates/terminal/src/control_methods.rs`), `pane::Get` and `control_tab_action` resolve Space and pane targets with different rules (Space outside this window, match by name, matching order). Workspace should own one rule set that all three use.

# Session restore and program resume

This document describes what Labonair restores from workspace state and what
the OSC 7577 Program Resume implementation currently supports. Layout restore
recreates panes; it does not imply that a foreground process is restarted.

## Layout restore matrix

| State | Result | Evidence / limit |
|---|---|---|
| Tabs and spaces | Restored when session restore is enabled; invalid or empty tabs are dropped. | `session_v3::parse_any_reads_v2_spaces_and_flat_files`, `session_v3::capture_then_restore_preserves_shape_and_skips_transient_panes` |
| Split tree and ratios | Restored from the serialized tree. If a pane is dropped, remaining flex weights are renormalized; malformed weights become an even split. | `session_v3::capture_then_restore_preserves_shape_and_skips_transient_panes`; `session_v3::restore_drops_bad_leaves_and_collapses_the_tree` |
| Active tab, space, and pane | Restored when the referenced item survives validation; otherwise a surviving item is selected. | `session_v3::active_index_survives_a_dropped_active_tab`; `SerializedTree::capture` stores the active pane |
| Working directory | Saved for local terminals and used when creating their replacement shell. Missing/unusable directories are handled by the terminal spawn path and may fall back to the shell default. | `session_v3` terminal state round trip; native shell startup is not visually verified here |
| Pane labels | Restored for surviving panes. | `session_v3::pane_labels_round_trip_and_old_leaves_load_without_one`; `shared_session::shared_records_keep_pane_labels_and_old_ones_still_load` |
| Terminal scrollback | Saved and replayed for local non-SSH panes when a session snapshot is written. SSH scrollback is not saved. With `terminal.sessionHost = "app"` (the default), workspace snapshots and scrollback captures are not written; an app crash therefore loses app-hosted terminal scrollback. Detached sessions retain daemon-owned processes and snapshots across app restarts. | `workspace::session_snapshot_collect` and `workspace::maybe_save_session`; the app-hosted crash path has no preservation test and is explicitly not guaranteed |
| Editor tabs | Existing files are restored; editor-owned snapshot data carries view state and unsaved-buffer recovery. Missing files are dropped. | `session_v3::editor_legacy_preview_and_sftp_tabs_become_single_leaves`; `session_io` restores editor-owned state |
| SFTP tabs | Restored only when the referenced host still exists; reconnect behavior is handled by the SFTP owner. | `session_v3::editor_legacy_preview_and_sftp_tabs_become_single_leaves`; `restore_tree` caller host validation |
| Pane zoom | Not restored. Zoom state is runtime-only and starts cleared after restart. | `docs/architecture.md` § Pane actions and zoom; `workspace::zoom::toggle_zooms_moves_and_ends` covers runtime behavior |
| SSH terminal panes | Reconnect eagerly when the saved host still exists; missing hosts are dropped. Hosted SSH sessions can be reattached by their stable SSH session tag. Password prompts may recur. | `session_v3::single_ssh_terminal_keeps_its_host`; `session_io::restore_hosted_ssh_pane`; connection establishment is not visually verified here |
| App-hosted foreground process | Not restored after app crash. The PTY child is owned by the app process, and the default `sessionHost` is `app`. Legacy process-name resume suggestions are confirmation-only; authenticated report execution is not yet connected. | `crates/settings-content/assets/settings/default.json`; `workspace::resume::decide`; no crash-survival test |
| OSC 7577 report records | Detached-host reports are stored privately and can be listed/cleared while their pane's host session is active. App-hosted records are not yet persisted. The detached host cleans records when a pane is deliberately removed; owner exit/PID start-time cleanup and list-after-restart are not implemented. | `terminal-host::resume_storage`; host integration test `osc7577_report_is_private_persisted_listable_and_clearable` |

## Program resume status

OSC 7577 revision 0.5 reports are authenticated in `labonair-terminal-core`.
Each local PTY gets its own fresh token. Tokens are not sent over SSH or through
the detached-host protocol. Reports are sensitive requests, not execution
authorization. The current trust evaluator is not connected to restore, so no
report can launch a program. Legacy process-name suggestions can only be
reviewed manually.

`labonair resume report` emits an authenticated report from the current local
PTY. `labonair resume wrap -- PROGRAM ARG...` reports the program, replaces
the wrapper with it to preserve the PID, and strips `OSC7577_TOKEN` before the
program starts; `scripts/resume-wrap PROGRAM ARG...` is a shell entry point.
`labonair resume list` and `labonair resume clear` currently address
reports attached to active detached-host sessions; listing omits argv. A
native record-management view, pane filtering, app-hosted persistence, and
listing records after the corresponding host session has stopped are not yet
available.

Claude Code's current official hooks reference says command hooks have no
controlling terminal and cannot open `/dev/tty`; its `terminalSequence` hook
output is restricted to OSC 0/1/2/9/99/777, not OSC 7577. Therefore a
SessionStart hook cannot use the current `resume report` path. Hook reporting
remains deferred until a token-safe control-socket reporting method is
designed. The general-purpose `resume wrap` path is available now; it strips
the token from the wrapped program's environment.

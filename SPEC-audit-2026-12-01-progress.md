# Progress — SPEC-audit-2026-12-01

Baseline (WP0): `scripts/check.sh` on unchanged main = green (exit 0).

| ID | Status |
|---|---|
| B-01 | fixed (WP4a+4b, ADR 0023): typed errors; Gone=death, Rejected=notification |
| B-02 | fixed (WP4b client resend + WP4c oldest-attachment successor) |
| B-03 | open |
| B-04 | open |
| B-05 | fixed (WP4a, ADR 0023) |
| B-06 | fixed (WP4c, RESYNC_MAX_DELAY) |
| B-07 | fixed (WP5a, ADR 0024): app now sends live scrollback per session; later Hello no longer overrides; clamped |
| B-08 | fixed (WP5a, ADR 0024): per-connection auth_sock |
| B-09 | fixed (WP5b): prune grace 24h + atomic install |
| B-10 | fixed (WP5b): host.log rotation at start, 5 MiB |
| B-11 | fixed (WP4c: wait up to 5s; unknown -> -1 not 0). Server-side slow-reaper not reproducible; defensive |
| B-12 | fixed (WP4b) |
| B-13 | fixed differently (WP4c): bounded retention (32) because ADR 0010 §8 needs retained sequences across reconnect |
| B-14 | fixed (WP5a): random persist key for untagged sessions; save_in errors on invalid key |
| B-15 | open |
| B-16 | open |
| B-17 | open |
| B-18 | open |
| B-19 | fixed (WP5b): restart starts fresh host; ct_eq + Origin check + poison-safe lock (rmcp already checks Host); drag-ghost token; Linux PasteText ctrl-alt-shift-v; registry Mutex locks poison-tolerant (RwLock unwraps remain) |
| R-01 | fixed (WP7, ADR 0026, session_lifecycle.rs). Close dialog copy for running job still says 'Discard unsaved changes' -> WP11; close_space bulk-close detach-only -> WP8 B-04 |
| R-02 | fixed (WP6, ADR 0025) except pane creation start=true + restore_hosted_ssh_pane per-pane list: deferred, recorded in ADR 0025 with removal condition |
| R-03 | partial (WP5b): 'Remove all exited sessions' added. Deferred: daemon version/uptime/PID display (needs client plumbing + uptime protocol field), Open host log (no reveal-file contract), SFTP-only orphan UI (needs ADR; out of scope) |
| R-04 | open |
| R-05 | open |
| R-06 | fixed (WP5b): explicit two-step confirm naming all windows; no automatic path replaces a host. Palette 'Restart Host' has no confirm -> WP10 |
| P-01 | fixed (WP3, ADR 0022) |
| P-02 | open |
| P-03 | open |
| P-04 | fixed (WP6): HostControl in terminal |
| P-05 | fixed (WP4b, hosted_pane.rs) |
| P-06 | open |
| P-07 | open |
| D-01 | fixed (WP1) |
| D-02 | code now matches ADR 0009 dec. 8 (offer); doc edits in WP12 |
| D-03 | open |
| D-04 | open |
| D-05 | fixed (WP1) |
| D-06 | fixed (WP1) |
| D-07 | open |
| D-08 | open |
| D-09 | open |
| D-10 | fixed wording (WP1) |
| D-11 | open |
| D-12 | fixed (WP1) |
| D-13 | open |
| D-14 | open |
| C-01 | fixed (WP2) |
| C-02 | fixed (WP2) |
| C-03 | fixed (WP2) |
| C-04 | fixed (WP2) |
| C-05 | fixed (WP6) |
| C-06 | fixed (WP4b) |
| C-07 | fixed (WP3) |
| C-08 | deferred with Z-03 (recent.rs already routed through persistence.rs and now atomic; placement move pending) |
| C-09 | open |
| C-10 | open |
| F-01 | open |
| F-02 | open |
| F-03 | open |
| F-04 | open |
| F-05 | open |
| F-06 | fixed (WP6): restore fetches list once |
| F-07 | fixed (WP4a, ADR 0023) |
| F-08 | open |
| K-01 | open |
| K-02 | open |
| K-03 | open |
| K-04 | open |
| U-01 | open |
| U-02 | open |
| U-03 | open |
| U-04 | open |
| U-05 | open |
| U-06 | open |
| U-07 | open |
| U-08 | open |
| Z-01 | open |
| Z-02 | open |
| Z-03 | deferred: moving machine-written state out of config_dir needs per-file legacy migration across 5 owner crates + settings migrator v2 reads workspace-layout.json; separate ADR/follow-up |
| Z-04 | fixed (WP7): terminal.orphanSessions ask|open|ignore |
| Z-05 | open |
| S-01 | fixed (WP2) |
| S-02 | open |
| S-03 | open |
| S-04 | fixed (WP2) |
| S-05 | open |

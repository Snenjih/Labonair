# Progress — SPEC-audit-2026-12-01

Baseline (WP0): `scripts/check.sh` on unchanged main = green (exit 0).

| ID | Status |
|---|---|
| B-01 | fixed (WP4a+4b, ADR 0023): typed errors; Gone=death, Rejected=notification |
| B-02 | fixed (WP4b client resend + WP4c oldest-attachment successor) |
| B-03 | fixed (WP8b): bounded final sync+release (500ms), quit command releases lease; test-first by design (old detach could not satisfy) |
| B-04 | fixed (WP8c, ADR 0027): leave_and_delete_if_empty, delete epoch in probe, dirty confirm; close flow untested at Workspace level |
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
| B-15 | fixed (WP8a): startup_opens_terminal falls back to schema default |
| B-16 | fixed (WP8a): open() repairs loose dir/db perms when owned |
| B-17 | fixed (WP8b): rejoin_if_idle + SpaceOccupied + explicit Join notification |
| B-18 | fixed (WP8a): backoff + log throttling |
| B-19 | fixed (WP5b): restart starts fresh host; ct_eq + Origin check + poison-safe lock (rmcp already checks Host); drag-ghost token; Linux PasteText ctrl-alt-shift-v; registry Mutex locks poison-tolerant (RwLock unwraps remain) |
| R-01 | fixed (WP7, ADR 0026, session_lifecycle.rs). Close dialog copy for running job still says 'Discard unsaved changes' -> WP11; close_space bulk-close detach-only -> WP8 B-04 |
| R-02 | fixed (WP6, ADR 0025) except pane creation start=true + restore_hosted_ssh_pane per-pane list: deferred, recorded in ADR 0025 with removal condition |
| R-03 | partial (WP5b): 'Remove all exited sessions' added. Deferred: daemon version/uptime/PID display (needs client plumbing + uptime protocol field), Open host log (no reveal-file contract), SFTP-only orphan UI (needs ADR; out of scope) |
| R-04 | fixed (WP8a): default true everywhere; toggle applies next start (documented); workspace.rs:1087 missing-settings fallback still false (headless tests) -> noted |
| R-05 | fixed (WP8a): active-tab keyed by space uuid, legacy file read as fallback |
| R-06 | fixed (WP5b): explicit two-step confirm naming all windows; no automatic path replaces a host. Palette 'Restart Host' has no confirm -> WP10 |
| P-01 | fixed (WP3, ADR 0022) |
| P-02 | fixed minimal (WP9): rules in session_lifecycle.rs with one decision table. Recommendation: extract SessionLifecycle/HostSessions component (restore_alive, orphan offer state, async kill/ack via HostControl) and SpaceController (shared-lease transitions, sync poll); route shell window-close via quit_action; one lifecycle at a time with table tests as safety net |
| P-03 | partial (WP10b): 80 editor ids moved to labonair-editor::command_ids, core 238->158 with ratchet test; remaining owners (terminal, pane, tab, git, view, settings, forwards, ...) staged per ADR 0018, plan in docs/registries.md; blocked on by-name fallback in shell/menu.rs action_for + default-keymap validation |
| P-04 | fixed (WP6): HostControl in terminal |
| P-05 | fixed (WP4b, hosted_pane.rs) |
| P-06 | fixed (WP8c, ADR 0027): local ids keyed by shared id |
| P-07 | fixed handling only (WP13): updater 404 = 'no update' (manifest_from_response); endpoint unchanged per owner |
| D-01 | fixed (WP1) |
| D-02 | fixed (WP12): Update note in ADR 0009 listing sentences superseded by ADR 0026 |
| D-03 | fixed (WP12): Update note in ADR 0009 with the actual env/log state (ADR 0024) |
| D-04 | fixed (WP12): ADR 0010 Update note (implemented; protocol v4) + README index row |
| D-05 | fixed (WP1) |
| D-06 | fixed (WP1) |
| D-07 | fixed (WP12): performance.md quit path now describes bounded sync (500 ms) |
| D-08 | fixed (WP12): architecture §8 states target + remaining blocking spots (ADR 0025) |
| D-09 | fixed (WP12): security.md lists exactly which dirs are 0700/files 0600 |
| D-10 | fixed wording (WP1) |
| D-11 | fixed (WP12): sessionRestore default + purge documented |
| D-12 | fixed (WP1) |
| D-13 | fixed (WP12) + code gap closed: SSH loading-screen Restart host now needs confirmation |
| D-14 | fixed (WP12): docs/host-protocol.md reference |
| C-01 | fixed (WP2) |
| C-02 | fixed (WP2) |
| C-03 | fixed (WP2) |
| C-04 | fixed (WP2) |
| C-05 | fixed (WP6) |
| C-06 | fixed (WP4b) |
| C-07 | fixed (WP3) |
| C-08 | deferred with Z-03 (recent.rs already routed through persistence.rs and now atomic; placement move pending) |
| C-09 | fixed (WP13): host_sessions_notices.rs typed helpers |
| C-10 | fixed (WP13): all Mutex/RwLock unwraps poison-tolerant; infallible leftovers listed in report |
| F-01 | fixed (WP8b): storage probe + needs_full_load + dirty/fallback capture |
| F-02 | closed-no-change (WP8a): reads are plain SELECTs, Immediate only in mutating methods; note read_space SELECTs not in one txn |
| F-03 | fixed (WP8a): code comment corrected; ADR 0009 '1-4 MB' is accurate |
| F-04 | deferred: no measurements possible without a real-app run; docs/performance.md has no host baseline (target, not measured) |
| F-05 | closed-no-repro (WP8a): retire already parallel; regression test added (2.3s for 4 stubborn sessions) |
| F-06 | fixed (WP6): restore fetches list once |
| F-07 | fixed (WP4a, ADR 0023) |
| F-08 | deferred: Linux/multi-platform; P-01/B-08 groundwork done, host is cfg(unix); no Linux env to verify |
| K-01 | fixed (WP10a, ADR 0029): 86 renames to namespace::PascalCase + LEGACY_ALIASES; keymap/recents/learning resolve aliases; defaults use new names. Title/category duplication deferred (spans many cmds, prefix helps flat search) |
| K-02 | partial (WP10c): space::New/Switch/Join/Rename/Close, session::SaveNow, workspace::ToggleSessionRestore, terminal::KillSession/TakeResizeControl/ReconnectToHost/ShowHostStatus/RemoveExitedBackgroundSessions added by owners. Deferred: space::MoveTabToSpace (no move-tab op exists: new feature), session::ClearSaved (state is shared SQLite; destructive across windows, needs ADR), Open Host Log (no reveal-file contract); terminal::Detach -> WP10d |
| K-03 | partial (WP10c): background-host group titles + restart confirmation; Recover kept. Deferred: parametrized tab::Select/pane::* (keymap/alias churn, low value), debug gating done in WP10a |
| K-04 | fixed except deferred Space-menu extras (WP10d, WP10e): hosted context menus; SHA-256 host-key fingerprints additive (WP10e) |
| U-01 | fixed (WP11b): compact top-right pill; not visually verified |
| U-02 | fixed (WP11a): confirmation dialog replaces 3s notification; Quit/Quit-and-stop-all/Cancel. Decision for user: hosted-only windows still close without asking (ADR 0009 l.85); Cmd-Q bypasses the hook as before |
| U-03 | superseded by R-01 (WP7): close now ends unreferenced sessions; explicit 'Detach' (WP10d) keeps them; dialog copy per reason (WP11a) |
| U-04 | fixed (WP8c): dirty confirmation + explanatory menu label; label width not visually verified |
| U-05 | partial (WP10c): palette rows show participants/occupied; tab-strip occupied indicator not added (new chrome needs ADR) |
| U-06 | fixed (WP11b): Retry action on startup failure; not run in app |
| U-07 | audited (WP11b): no raw colors in scm/diff/sftp; ~86 spacing px(..) duplicate palette.space (panel_scm 55, project_diff 24, git_change_row 3, sftp 4) and row heights 20/22 maybe ListItem; migration deferred as churn, list in progress notes |
| U-08 | closed (WP11b): docs note only; GPUI 0.2.2 has no a11y API; TODO(a11y) in status_bar.rs:107 |
| Z-01 | docs in WP12 (defaults sessionRestore=true now, defaultStartupTab=Empty) |
| Z-02 | fixed: live scrollback (WP5a); sessionHost hint already present in settings-ui schema.rs:686 |
| Z-03 | deferred: moving machine-written state out of config_dir needs per-file legacy migration across 5 owner crates + settings migrator v2 reads workspace-layout.json; separate ADR/follow-up |
| Z-04 | fixed (WP7): terminal.orphanSessions ask|open|ignore |
| Z-05 | closed-no-bug: code default is 'claude --continue' (terminal/src/resume.rs:16) = ADR 0009; 'claude -c' in settings-content test is a user-override fixture |
| S-01 | fixed (WP2) |
| S-02 | fixed (WP5b): constant-time bearer compare, Origin check, poison-safe lock; rmcp Host check verified by source |
| S-03 | fixed (WP10e): SHA256 shown first, MD5 second; trust logic unchanged; tested vs ssh-keygen |
| S-04 | fixed (WP2) |
| S-05 | deferred: accepted risk per spec (same-UID peers, 32 MiB frames); a per-connection memory cap needs protocol/design work and measurements |

## Notes
- Open product decisions for the owner: hosted-only windows close without quit prompt (ADR 0009 l.85); `workspace.rs:1087` sessionRestore fallback when settings missing still false; `crates/workspace/src/orkspace.rs` is a tracked empty file (typo) - not touched.
- U-07 px(..) classification: panel_scm 55 spacing hits, project_diff 24, git_change_row 3, sftp 4 duplicate palette.space; row heights 20/22 may duplicate ListItem.

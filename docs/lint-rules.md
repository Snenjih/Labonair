# Lint rules

Each rule exists because the problem happened once. When a fix introduces a new class of guard, add a row here. Gate: `scripts/check.sh`.

## Clippy (`[workspace.lints]` in `Cargo.toml`, `clippy.toml`)

| Rule | Prevents |
|---|---|
| `unwrap_used`, `expect_used` | Panics on predictable runtime errors (allowed in tests) |
| `print_stdout`, `print_stderr` | Ad-hoc output that bypasses the Problem registry, Notifications and `tracing` |
| `dbg_macro`, `todo`, `unimplemented` | Unfinished code reaching production (`unimplemented!` stubs in trait impls) |
| `allow_attributes_without_reason` | Silent `#[allow]`: every allow states why |
| `too_many_arguments` | Argument lists that should be a typed struct |
| rustc `unused_must_use` | Dropped `Result`s and futures |
| rustc `unreachable_pub` | `pub` items that no other crate can reach, hiding dead code from the compiler |

## Repo guards (`scripts/lint-repo.py`)

| Id | Prevents |
|---|---|
| R1 | Dead relative Markdown links |
| R2 | `ADR NNNN` citations of deleted ADRs |
| R3 | ADR history chatter (`Superseded`, `Amended`, `Update`), wrong title/status format |
| R4 | Task ids, phases and deleted specs cited in comments (history belongs to git) |
| R5 | `TODO`/`FIXME`/`XXX`/`HACK` markers; open work lives in `docs/tasks/` |
| R6 | Legacy, deprecated, shim and history-narrating wording in comments (`formerly`, `this replaced`, `instead of the old`, `old version`, `used to be`, `previously held`, `no longer owns`; history belongs to git). State descriptions like "no longer exists" and purpose phrases like "used to map" are allowed |
| R7 | Crate roots without a `//!` doc |
| R8 | Backticked repo paths in docs that do not exist |
| R9 | `docs/*.md` not indexed in `docs/README.md` |
| R10 | Tracked build/OS artifacts (`.DS_Store`, `__pycache__`) |
| R11 | Side writers of `config.json` that bypass the comment-preserving writer and drop settings |
| R12 | Hand-rolled temp-then-rename writes with colliding temp names |
| R13 | Feature crates running and parsing git themselves (quoted non-ASCII names lost) |
| R14 | A setting default written twice (content defaults and an accessor literal) and drifting |
| R15 | Services reached through process globals instead of being injected |
| R16 | Parallel tests sharing a temp directory because its name came from the clock |
| R17 | Comments narrating the predecessor app instead of this one |
| R18 | Views formatting the same byte size differently |
| R19 | Large files growing further (limit 2000 lines; baselined files may only shrink) |
| R20 | `process::exit` outside a binary's `main.rs`, skipping the quit confirmation and `on_app_quit` |
| R21 | Views phrasing the same relative time differently |
| R23 | Hand-built dialogs with a destructive button instead of `labonair_ui_kit::confirm_dialog` ([ADR 0016](adr/0016-confirmation-dialog.md)) |
| R24 | Wire types changing without a reviewed `API_REVISION` (`crates/terminal-host/api-revision.lock`; updating it needs a raised revision or `--no-wire-change`, [ADR 0006](adr/0006-session-host.md)) |
| R25 | Text properties in a `.focus(..)` or `.active(..)` style: GPUI replaces the element's whole text style at layout, so a focused or pressed label jumps to the default size |
| R26 | Release bundle not gated by `scripts/check.sh` in job `build`, or the updater key readable outside the `release` job (supply chain) |
| R27 | Days-to-civil date conversion copied outside `labonair_util::time`, with formats drifting apart |
| R28 | Shell quoting reimplemented outside `labonair_util::shell` (a `shell_quote` fn or the `"'\\''"` escape literal; a plain `replace('\'', …)` for other formats is allowed), with always-quote and quote-when-needed variants drifting apart |
| R29 | `crates/settings` referencing `labonair-commands`, which would make the value service register commands for features it does not own |
| R30 | Feature logic accumulating in `crates/app/src` (composition root; total line cap that only shrinks) |
| R31 | Crates reading `labonair_settings::` directly more and more (per-crate reference baseline that only shrinks; crates outside the baseline have none) |
| R32 | A feature crate re-declaring the ui-kit `Palette` fields as a local `struct Colors` (resolved theme tokens drifting from the design system) |
| R33 | Dock panels deciding card vs. flush from `metrics().pane_layout` themselves, so one control keeps floating chrome when the interface style is Flush (`Palette::is_framed` / `dock_surface` are the single source) |

`scripts/lint-repo.py --self-test` (in `scripts/check.sh`) feeds every pattern rule a bad sample, so a broken pattern cannot pass silently. A new rule needs samples there.

## Other guards

| Guard | Prevents |
|---|---|
| Process identity, tab icon registry and asset tests in `crates/terminal/src/agent.rs`, `crates/workspace/src/tab_icons.rs`, `crates/workspace/src/agent_integration.rs`, `crates/ui-kit/src/tab_icon.rs`, and `crates/shell/src/assets.rs` | Version-named Claude CLI processes with a Claude OSC title resolving to Claude marks independently of status tracking, and tab tile assets/stacks preserving measured geometry |
| `python3 -I scripts/gen-tab-icons.py --check` in `scripts/check.sh` | Generated tab icon SVGs drifting from their source marks, palettes, or current asset set |
| `dispatch_tests::automation_to_a_blocked_host_is_denied`, `host_id_argument_of_a_blocked_host_is_denied` and `host_ids_argument_with_one_blocked_host_is_denied` in `crates/commands/src/dispatch_tests.rs` | Automation reaching a blocked SSH host through a command target or typed host argument |
| `settings-ui` field-placement, lifetime-row and host-card ordering tests | Background-host scrollback returning to the Session host group, lifetime choices separating from their explanation, or live sessions appearing above the lifetime setting |
| `labonair-ui-kit` slider scale tests | Slider endpoints, equal stop spacing, or value selection drifting away from thumb positions |
| `cargo machete` (pinned 0.9.2, in `scripts/check.sh`) | Cargo dependencies nothing uses |
| `cargo deny check advisories` (pinned 0.18.9, `deny.toml`; CI job in `ci.yml` and weekly `advisories.yml`) | Dependencies with known vulnerabilities, unsound code or yanked releases; every ignore states its reason |
| `scripts/check-crate-deps.sh` | Dependency-graph violations (`scripts/crate-graph.toml`) |
| `crates/shell/tests/typography_guard.rs` | Hard-coded text sizes and font families outside ui-kit |
| `crates/shell/tests/no_pictograph_icons.rs` | Emoji/pictograph icons in any crate |
| commented-config tests in `background`, and `workspace` status placements | A `config.json` writer dropping comments or other settings |
| `crates/transfers-ssh/src/tests.rs` | Transfers truncating a target before success, unknown resolutions overwriting, failed creates reported as conflicts |
| `crates/ssh-transport/src/remote_files.rs` tests | Remote edits overwriting a changed server copy; losing the old file when the final rename fails |
| `crates/ssh-transport/src/client.rs` known_hosts tests | A changed host key shown as an unknown host; an unreadable `known_hosts` trusted as empty; replacing a port-specific key deleting the port-22 entry |
| `crates/ssh-transport/src/host_auth.rs` tests, `crates/ssh-transport/tests/forwards_e2e.rs` | Entry points resolving a host's credential, secret or keep-alive differently |
| `detect_preview_url_ignores_a_scheme_without_a_host` in `crates/workspace/src/views/terminal.rs` | Terminal output containing a bare `http://` crashing the app |
| `crates/workspace/src/workspace_tests.rs` | Closed panes leaving per-pane state behind; a lost trailing dock-layout save; a failed Space lookup ending hosted sessions; restore or host restart blocking the UI thread on a stalled host; closing a remote edit the server never accepted, or quitting over one, without asking; creating a terminal or SSH pane blocking the UI thread; a pane closed before its session exists leaving one behind; leaving a Space disconnecting the SSH connections of its panes; SSH prompts, forward prompts or a project search outliving or answering for the wrong owner; inline name fields committing on Escape or losing Enter |
| `workspace-storage::catalog_display_order_is_persisted_separately_from_recency`, `workspace::parked_tabs_keep_each_pane_kind_and_remote_state`, and `SpaceStore::sync_catalog` ordering assertion | Space picker order drifting with last-used recency, or unjoined pane groups losing their pane icons |
| `workspace-storage::schema_mismatch_names_both_versions` | An older database being reported as newer than the build |
| `crates/workspace/src/workspace_tests.rs` language-server tests, `crates/editor/src/servers.rs` tests | Language servers unreachable from the app, outliving their documents, restarting after a crash, missing refreshed diagnostics, or started from inside a project or for a remote copy |
| `crates/panel-explorer/src/panel_explorer.rs` subfolder decoration test | Repository-relative Git paths joined to an opened subfolder |
| Chart-token mapping tests in `crates/panel-git-graph/src/panel_git_graph.rs` | Git graph lanes and author avatars bypassing the active theme's chart colors |
| `editor_syntax_colors_follow_the_app_theme_by_default` in `crates/settings-content/src/editor.rs` | The default editor syntax scheme ignoring active app theme colors |
| `crates/panel-explorer/src/panel_explorer.rs` hidden-files test | The hidden-files default setting having no effect |
| `control_methods` tests in `workspace`, `terminal`, `settings`, `keymap`, `command-palette`, `notifications`; `crates/scripting/src/host_calls.rs` tests | Untested public automation methods and script host calls accumulating in composition roots |
| `scripts/crate-graph.toml` (no `labonair-workspace`/`labonair-shell` edge to `labonair-ai`) | The parked AI frontend being fed live terminal contents |
| `labonair_layout::snapshot::leaf_kind` constants and the single `PaneKind` enum (compiler exhaustiveness) | A second tab-kind enum or misspelled leaf tags drifting between layout and workspace |
| `every_setting_has_a_declared_default` in `crates/settings/src/concrete.rs` | A setting without a declared default silently reading as `false`/`0` |
| `#[deny(clippy::wildcard_enum_match_arm)]` on the frame dispatch in `crates/terminal-host/src/client.rs` | A new protocol reply silently dropped, leaving its caller to time out |
| `scripts/check_crate_deps.py` palette-view rule | Feature crates depending on the command palette UI crate |
| `registry_is_complete_and_well_formed` in `crates/shell/src/commands.rs` | Malformed command ids, debug-only commands in release builds, or destructive commands without confirmation (except the explicitly covered local resume-record clear) |
| `no_command_accepts_secrets_or_policy_switches` in `crates/shell/src/commands.rs` | Command arguments or results exposing secrets or security-policy switches |
| `restart_asks_the_composition_root_instead_of_exiting` in `crates/updater-ui/src/lib.rs`, quit tests in `crates/workspace/src/workspace_tests.rs` | An update restart bypassing the quit confirmation |
| Trust tests in `crates/editor/src/servers.rs` and `crates/workspace/src/workspace_tests.rs` | A server starting without the required answer; an unreadable trust file permitting servers or being overwritten |
| `saving_again_retries_a_failed_upload` in `crates/workspace/src/workspace_tests.rs` | A failed remote-edit upload that saving cannot retry |
| `crates/ssh-transport/src/host_auth.rs` key-path test, `crates/cli/src/lib.rs` settings-path test | A `~` key path read literally; the CLI checking a settings file the app does not use |
| Hostile-name tests in `crates/util/src/fs.rs` and `crates/transfers-ssh/src/tests.rs` | A server-supplied file name escaping the target directory |
| `command_run_rejects_unknown_params_and_non_object_arguments` in `crates/control/src/lib.rs` | The command protocol accepting params outside its schema |
| `a_stale_trust_refusal_keeps_the_newer_server` in `crates/editor-ui/src/editor/language_services/local_server.rs` | A stale trust check detaching the newer language server |
| `concurrent_writes_keep_every_entry` in `crates/secrets/src/lib.rs` | Concurrent secret writes dropping entries |
| `a_theme_without_pane_tokens_colours_its_panes_from_its_own_base`, `bundled_themes_load_without_warnings_and_have_both_modes` in `crates/theme/src/registry.rs` | A theme showing panes in the default theme's colours; a bundled theme with ignored tokens or a missing mode |
| `registered_header_entries_join_the_panes_own_and_terminals_fill_with_their_surface` in `crates/workspace/src/workspace_tests.rs` | Terminal padding painted in a colour other than the terminal background |
| `crates/terminal-host/tests/link.rs` | A started host over a hung one; an observer that starts or replaces a host; endless crash restarts; a requested stop or another window's replacement read as a crash; a busy or newer host replaced; a connection that ignores pings staying "connected" |
| `host_control_status_reads_unresponsive_link_without_waiting_for_handshake` in `crates/terminal/tests/daemon_host.rs` | Settings and status surfaces re-probing an unresponsive host and timing out before showing management actions |
| `the_handshake_stays_readable_across_revisions` in `crates/terminal-host/src/protocol/tests.rs` | A required handshake field making peers of another revision unreadable instead of incompatible |
| `cli_wait_method_is_a_registered_control_method` in `crates/shell/src/bootstrap.rs`, `wait_cli_uses_the_terminal_wait_method` and `run_wait_uses_the_terminal_wait_method` in `crates/cli/src/lib.rs` | A CLI subcommand calling a control method name the app never registered (`method_not_found`) |
| `configure_overrides_inherited_color_environment` in `crates/terminal-core/src/shell_integration.rs`, `osc_color_queries_are_answered_from_the_palette` in `crates/terminal-core/src/engine.rs` | A terminal inheriting `TERM`/`NO_COLOR` from the app launch environment, or leaving OSC 10/11 color queries unanswered, so TUIs such as Codex render without color |
| `filesystem::paths::tests::app_directories_are_private_and_a_broader_one_is_tightened`, `labonair-host` log test | App data/config directories or `host.log` readable by other users |
| `a_replaced_generation_does_not_fail_the_new_generations_requests` in `crates/editor/src/lsp_process.rs` | A replaced language-server process failing the requests of its successor (`ProtocolEof` on restart) |
| `cached_dock_mount_gives_the_row_list_height` in `crates/panel-explorer/src/tests.rs` | A dock panel root sized with `flex_1` inside the cached dock mount (ADR 0025) collapsing its row list to zero height, leaving the sidebar empty |

# Progress: SPEC 2026-12-02 Power-User Platform

Tracks [`SPEC-power-user-platform-2026-12-02.md`](SPEC-power-user-platform-2026-12-02.md), one row per work package (WP) or sub-item. Status values: `open`, `in progress`, `done`, `deferred`. Deviations from the spec are recorded in the last column.

## Current status: paused

Paused on 2026-12-02 at the owner's request after WP4.

- Done: WP0 to WP4. Last full gate: `scripts/check.sh` 2254 passed, 0 failed, 26 ignored; `git diff --check` clean.
- Open: WP5 to WP11. Resume with WP5 (public event catalog).
- Not verified anywhere: native visual behaviour and all macOS code (headless Linux), including the sound and Dock badge adapters of ADR 0032.
- ADR numbers used so far: 0030 to 0034. The next free number is 0035.

## Baseline gate

Run on 2026-12-02 against the unchanged tree (`58df15e`, headless Linux):

- `scripts/check.sh`: **failed** at `cargo clippy -D warnings` (unused imports `Command`, `Stdio` in `crates/power/src/lib.rs` on non-macOS).
- Run separately on the same tree: `cargo test --workspace --no-fail-fast` 2171 passed, 0 failed, 26 ignored; `scripts/check-crate-deps.sh` OK (68 crates, 313 internal edges).
- After gating the two imports to macOS: `scripts/check.sh` passes in full (2171 passed, 0 failed, 26 ignored) and `git diff --check` is clean. macOS was not verified.

## Progress

| Item | Status | Note | Deviations |
|---|---|---|---|
| WP0 Baseline and decisions | done | Product and ideas doc updates, task R14-001 ([`docs/tasks/rework/R14-001-wp0-baseline-and-decisions.md`](docs/tasks/rework/R14-001-wp0-baseline-and-decisions.md)); baseline recorded above | WP0 expected no code change; a two-import `cfg` fix in `crates/power` was needed to make the gate pass on Linux |
| WP1.1 `terminal.terminalPaddingX` / `terminalPaddingY` | done | Integer px, default `-1` (automatic: 9 px Comfortable, 0 Compact), range -1..64, density-scaled, user scope, live. Geometry in `frame_insets::terminal_padding`, applied around the terminal body in `pane_view.rs`; the view measures its inner bounds, so PTY size and mouse mapping follow. Gate-tested (geometry, defaults, bounds, Settings rows). Visual check and live resize in a running window: open (headless Linux, not verified) | Explicit values apply in both pane layouts. The padded strip shows the surrounding surface, not the terminal background (as the automatic margin does). The framed single pane keeps its separate corner inset |
| WP1.2 `workspace.focusFollowsMouse` | done | Bool, default `false`, user scope, live, General › Panes. Pure decision `takes_focus` in `workspace/src/focus_follows_mouse.rs`; pointer motion only; vetoed by held button, drag, inactive window, dialogs/renames/menus, ui-kit popups (`take_popup_on_screen`) and keyboard focus in inputs. Gate-tested (decision, setting, row); the event wiring and popup marker have no automated test. Visual check: open (headless Linux, not verified) | Editor completion/hover boxes are not ui-kit popups and do not veto. A focus inside a view (editor find bar, panel input) holds until clicked elsewhere |
| WP1.3 `workspace.autobalanceSplits` | done | Bool, default `false`, user scope, live (next open/close), General › Panes. `workspace/src/pane_balance.rs`; dragged or keyboard-resized dividers are pinned per boundary until their axis is reset. No persistence or sync format change, so no ADR. Gate-tested on the pane tree. Visual check: open (headless Linux, not verified) | Pins are runtime only: after restore or shared rebuild every divider of an uneven axis counts as pinned (`docs/workspace-model.md` §Split sizes) |
| WP1.4 `terminal.terminalCursorForceStyle` | done | Bool, default `false`, user scope, live. Render-time override in `TerminalEmulator::render` (configured shape and blink win; hidden cursor stays hidden); also in `SessionOptions` for new sessions and detached panes (app-side emulator; no host protocol change). Gate-tested. Visual check: open (headless Linux, not verified) | Program requests are recorded and ignored at render, not dropped at parse time. SSH panes and reattached detached panes now get the current cursor, scrollback and word-separator settings at creation (gap fixed with WP1.1/1.5); reattached ones keep at least max(host, engine default) scrollback until the next settings change. ADR 0030 |
| WP1.5 `terminal.terminalMinimumContrast` | done | Float, default `1.0` (off), range 1.0..21.0, user scope, live. `ensure_contrast` in `theme-tokens::contrast` (reached through `labonair-theme`; no new crate edge), applied per style run in the terminal renderer; off skips all math. Gate-tested. Visual check: open (headless Linux, not verified) | Reference is the cell background colour; translucency, background images and the selection overlay are not composited. Hidden text is not adjusted |
| WP1.6 `terminal.terminalFontFallbacks` | done | String array, default `[]`, user scope, live. Resolver (`theme-tokens`) puts installed user fallbacks after the chosen family and before the stack's extra families and built-in fallbacks; uninstalled names are skipped and reported in `FontSpec::missing_fallbacks`, which marks them in the new `FontFamilyList` row (move, remove, add from system fonts). Gate-tested. Visual check: open (headless Linux, not verified) | User fallbacks are ordered before other families of a CSS stack (not specified). The list editor is a new `FieldControl`, not a text field. `theme-tokens` gets the list as data from `theme-ui`. ADR 0030 |
| WP1.7 `terminal.terminalNotifications` | done | Bool, default `true`, user scope, live, Terminal › Bell. OSC 9/777 sniffer in `terminal-core` (sanitised, bounded, 3 per 10 s per session), `TerminalEvent::Notification`, Notifications registry with "Show terminal", OS notification when no window is active; detached host forwarding to the resize-lease holder (ADR 0031). Gate-tested (parsing, replay, lease, setting, row); the view/workspace wiring and a live daemon round trip have no automated test. Visual check: open (headless Linux, not verified) | `OSC 9` with an all-digit first field is ignored. Notifications of unattached sessions are dropped, not queued |
| WP1.8 `terminal.agentStatusAlerts` | done | ADR 0032; macOS sound/Dock badge unverified; visual verification OPEN (headless Linux) | |
| WP1.9 `terminal.agentAlertVolume` | done | ADR 0032; macOS sound unverified; visual verification OPEN (headless Linux) | |
| WP2.1 Resume entry from detected agent identity | done | `resume_command` takes the OSC title; node/bun-wrapped Claude Code resolves via `Agent::detect_process` (R14-003). Tests: terminal `resume`, workspace `snapshot_resolves_node_wrapped_claude_from_the_title`. Native check of restore: open (headless Linux) | User `resumeCommands` keep their lookup under the raw process name; a user `claude` entry also applies to wrapped Claude |
| WP2.2 Default resume commands for Pi and OpenCode | done | Confirmed from the installed CLIs run with a temporary HOME: `pi --help` and `opencode --help` both list `--continue, -c`. Defaults `pi --continue` and `opencode --continue`; test `pi_and_opencode_continue_the_last_session` | None |
| WP2.3 Single auto-run per agent and directory | done | `AutoRunGate` in `workspace/src/resume.rs`: one continue-latest auto-run per program and directory per restored space (both shared loops and `restore_session`); the others become `Offer` with a note line in the banner. Pure decision, gate-tested. Stopgap until WP8 | Scope is the restore loop only; a live pane is not counted. Explicit session ids (`-s`, `--session*`) are never limited |
| WP3 Key modes and sequence hints | done | ADR 0033, task R14-004. `mode`/`exclusive` blocks, `keymap::EnterMode`/`ExitMode`/`ExitAllModes`, mode status item, `workspace.showKeySequenceHints`, read-only mode list in the keymap editor, resize example in `docs/settings.md`. Gate-tested (parser, merge, conflicts, headless dispatch). Visual verification OPEN (headless Linux) | Modes are per window. Mode keys resolve in a keystroke interceptor, not through GPUI contexts. `once` is written as `{"name": …, "once": true}`. Mode actions are not palette commands |
| WP4 Typed command arguments, targets, results | done | ADR 0034, task R14-005: argument schemas, invocation, results and error codes, runtime commands, `keymap.json` arguments, argument commands, public ids, persisted pane labels. Gate-tested (2254 passed). Visual verification: open (headless Linux) | Close, clear, zoom and move commands take no target yet; `argv` runs through `/usr/bin/env`; without shared storage ids and new labels last only for the process; execution on a live Workspace is untested; the SSH `block_agent_access` check is left to WP6 |
| WP5 Public event catalog | open | | |
| WP6.1 Control server: transport and security | open | | |
| WP6.2 Control server: protocol | open | | |
| WP6.3 CLI (`labonair`) | open | | |
| WP7 Lua scripting and `init.lua` | open | | |
| WP8.1 OSC 7577 Program Resume Protocol | open | | |
| WP8.2 Trust rules | open | | |
| WP8.3 Agent reporting | open | | |
| WP8.4 Inspection | open | | |
| WP8.5 Layout restore gaps | open | | |
| WP9 Agent skill | open | | |
| WP10.1 (P2) Link opening policy | open | | |
| WP10.2 (P2) SSH agent selection | open | | |
| WP10.3 (P2) Character spacing, bold and italic rendering | open | | |
| WP10.4 (P2) Selection colours, rounded selection, copy animation | open | | |
| WP10.5 (P2) Smooth (pixel) scrolling | open | | |
| WP10.6 (P2) Extended palette and theme import | open | | |
| WP10.7 (P2) Update channel and automatic install | open | | |
| WP10.8 (P2) Pane header behaviour | open | | |
| WP10.9 (P3) Quick terminal | open | | |
| WP10.10 (P3) App icon, Dock and menu-bar visibility, launch behaviour, client label | open | | |
| WP10.11 (P3) Developer mode | open | | |
| WP11 Lua extensions | open | Starts only after WP7 is stable | |

## Decisions

The owner was not asked about D2 and D5a to D7 (this session runs autonomously). The spec's proposed defaults are used for those. Each one must be recorded in its ADR when the ADR is written. D1 and D5 are owner-decided and binding.

| ID | Decision | Status | Planned ADR |
|---|---|---|---|
| D1 | `init.lua` is the highest settings layer, above user and project (`Default < User < Os < Profile < Project < Language < Script`); values and keybindings set by Lua override UI-written ones | owner-decided (binding) | C |
| D2 | Lua runtime: Luau through the `mlua` crate; keep the runtime private to the scripting crate | proposed default, not asked | C |
| D3 | `config.json` and `keymap.json` stay the declarative source the UI writes; Lua is a layer on top | proposed default, not asked | C |
| D4 | Project-level Lua is never executed automatically | proposed default, not asked | C |
| D5 | The CLI command is called `labonair` | owner-decided (binding) | B |
| D5a | One binary: no arguments starts the app; a subcommand runs the CLI without GPUI; CLI logic lives in `labonair-cli` | proposed default, not asked | B |
| D6 | `automation.controlSocket` is `"off"` by default, with a palette command and settings switch | proposed default, not asked | B |
| D7 | Drop permission-bypass flags (for example `--dangerously-skip-permissions`, `--yolo`) from resumed commands by default | proposed default, not asked | D |
| D8 | Lua global is `lab` | proposed default, not asked | C |

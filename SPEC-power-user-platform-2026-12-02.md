# SPEC 2026-12-02: Power-User Platform (Settings, CLI, Lua, Session and Agent Restore, Extensions)

Written against `main` @ `58df15e`. Produced by reading code and docs plus external research. When it was written, nothing in it had been implemented.

**Implementation status (2026-12-02):** WP0 to WP9 are resolved within the recorded implementation and deferral scopes and gate-tested. WP7 implements the core runtime and owner bridge; UI prompts, function-valued bindings, dynamic status items, and layout APIs are deferred by ADR 0048. WP8 restore launch, app-host lifecycle, complete inspection, and agent-hook follow-ups are deferred by ADR 0044. WP10 P2/P3 and WP11 are deferred by ADR 0046. Native visual and macOS behaviour remains unverified. [`SPEC-power-user-platform-2026-12-02-progress.md`](SPEC-power-user-platform-2026-12-02-progress.md) is authoritative for item-level status and deviations. Sections 4 and 6.4 describe the state before implementation.

This document is self-contained: an agent with no prior conversation context should be able to work from it, together with the repository's `CLAUDE.md` and `docs/`.

---

## 0. How to work with this document

### 0.1 Reading order before touching code

1. `CLAUDE.md` (project rules; they override this spec where they conflict, except for the owner decisions in section 2).
2. `docs/architecture.md`, `docs/modules.md`, `docs/registries.md`, `docs/settings.md`, `docs/security.md`.
3. This spec, sections 1 to 6.
4. The work package you are about to start (section 7) and the ADRs and docs it names.

### 0.2 Rules of engagement

- Work through the work packages (WP) in dependency order (section 7.0). One WP at a time; finish its acceptance criteria before starting the next.
- A direct instruction from the owner in the current session always wins over this spec.
- Keep a progress file `SPEC-power-user-platform-2026-12-02-progress.md` in the repository root: one row per WP or sub-item with status (`open`, `in progress`, `done`, `deferred`), a one-line note, and deviations from the spec. Record the baseline gate result before the first change.
- **ADRs are mandatory and come first** (see `CLAUDE.md`). Never edit an Accepted ADR's decision; supersede it.
- Gates before calling a WP done: `scripts/check.sh` (fmt, check, clippy with `-D warnings`, tests, crate-graph) and `git diff --check`. Report failures with output.
- Do not commit or push unless the owner asks.
- Code, comments, commits and normative docs are in English. New source files carry the SPDX header used in the repo (`GPL-3.0-or-later`).
- Line numbers and file paths below may drift; symbol names are more stable. Verify before relying on them.
- Evidence labels used here: **[code]** = read in the source at the commit above. **[grep]** = not found by a text search; confirm before building on the absence. **[rex]** = taken from Rex's public documentation. **[verify]** = assumption that must be checked before implementation.

### 0.3 Environment

- Development happens on a headless Linux VPS. The product targets macOS first, Linux later. Native visual checks are usually not possible here: follow `docs/testing.md`, record Xvfb captures as non-release evidence, and never claim a UI was visually verified if it was not.
- Rust toolchain pinned in `rust-toolchain.toml` (1.95.0). GPUI 0.2.2 (vendored source in `vendor/gpui`), gpui-component 0.5.1, alacritty_terminal 0.24.
- `reference/` is gitignored and was not present on this machine.
- Never use `open -a Labonair` (a legacy app has the same name).
- **Never modify the developer's real agent configuration** (`~/.claude`, `~/.codex`, `~/.agents`) or real Labonair config during development or tests. Use temporary `HOME` and config directories.

---

## 1. Goals

### 1.1 What the owner wants

1. Labonair should be **as configurable as possible**: power users can set, add and edit practically everything.
2. A form of **extensions through Lua scripts plus settings**.
3. A **CLI** for Labonair.
4. **Session restore** for panes, tabs and **agents** (coding agents resume their own conversation).
5. Adopt useful settings and ideas from Rex (https://www.superlogical.com/rex), a terminal/session product used here as a feature reference.

### 1.2 Success criteria (end state)

- A user can express their whole setup in `config.json`, `keymap.json` and `init.lua`.
- Every command that exists in the command palette can be run from a keybinding, from Lua and from the CLI, through one command registry.
- A user can define new commands, key modes, event hooks, pickers and status items in Lua without recompiling.
- `labonair` can create tabs and splits, send input, capture output, wait for results and stream events.
- After an app restart or machine reboot, tabs, panes, working directories and scrollback come back, and supported agents resume **the exact session they were in**, per pane.
- None of this weakens the existing security boundaries without an explicit, documented, user-controlled switch.

### 1.3 Non-goals (for this spec)

- No public marketplace, accounts or hosted service.
- No revival of the parked AI frontend (git tag `ai-ui-v1`).
- No WebView or JavaScript runtime.
- No Windows support work.
- No Rex compatibility layer. Rex is inspiration only. **Do not copy Rex code or documentation text.** The only interoperability target is the generic, published OSC 7577 Program Resume Protocol (WP8).
- Not planned: cursor shaders, Display P3 switch, Tailscale integration.

---

## 2. Decisions

### 2.1 Decided by the owner (binding)

| ID | Decision |
|---|---|
| D1 | **Lua sits above the UI configuration.** Values, and keybindings, set by `init.lua` override what the settings UI and keymap editor write. |
| D5 | **The CLI command is called `labonair`.** |
| G | The goals in section 1.1, including Lua scripting, a CLI and session restore for panes, tabs and agents. |

Interpretation of D1 used in this spec (state it in the ADR and tell the owner if it has to change): `init.lua` is the **highest** settings layer, above both the user and the project layer: `Default < User < Os < Profile < Project < Language < Script`.

### 2.2 Proposed defaults (not yet confirmed by the owner)

Proceed with these unless the owner says otherwise. Each one must be recorded in the relevant ADR as it is made.

| ID | Topic | Proposed default | Reason / alternative |
|---|---|---|---|
| D2 | **Lua runtime** (open question; ask before WP7 if the owner is available) | **Luau** through the `mlua` crate | Rex runs **Lua 5.1** with the full standard library except `io.popen` and `os.execute` [rex]. Luau derives from Lua 5.1 and adds a real sandbox mode, an interrupt hook (to stop runaway loops) and a memory limit, which extensions need. Cost: no `io` library and a reduced `os`; Labonair must provide `lab.fs`, `lab.exec` and a custom `require`. Alternative: Lua 5.1 via `mlua` (closest to Rex, full stdlib, weak sandbox) or Lua 5.4. Keep the runtime private to the scripting crate so it can be swapped. |
| D3 | JSON config | `config.json` and `keymap.json` stay the declarative source the UI writes; Lua is a layer on top, not a replacement | The UI cannot write back into arbitrary Lua losslessly. |
| D4 | Project-level Lua | **Never executed automatically** | Opening an untrusted repository must not run code. |
| D5a | How `labonair` serves both GUI and CLI | **One binary.** No arguments starts the app; a subcommand runs the CLI without initialising the GUI. The CLI logic lives in the library crate `labonair-cli`; `crates/app` only dispatches | The GUI binary is already named `labonair` (`crates/app`). One binary avoids renaming it and touching `cargo run -p labonair`, packaging and smoke tests. Alternative: a second binary and a renamed GUI binary. |
| D6 | Control socket | setting `automation.controlSocket`: `"off"` (default) or `"on"`, with a palette command and settings switch | Matches the MCP bridge being disabled by default. |
| D7 | Agent resume safety | Implement OSC 7577; **drop permission-bypass flags** (for example `--dangerously-skip-permissions`, `--yolo`) from resumed commands by default | Rex's shipped Claude rule keeps `--dangerously-skip-permissions` [rex]. Labonair should require the user to opt in. |
| D8 | Lua global | `lab` | |

---

## 3. Project facts an implementer needs

- Labonair: native Rust/GPUI Dev-Op workspace (terminal, editor, SSH, SFTP, Git, transfers, themes, keymap, notifications). About 68 crates under `crates/`.
- Core invariant: one product capability, one owning module, one canonical capability crate; siblings only for real boundaries.
- `crates/app` and `crates/shell` are composition roots only. No feature logic and no central static feature tables there.
- Foundation crates never depend on product crates. New dependency edges need a reason, an entry in `scripts/crate-graph.toml`, and must keep the graph acyclic.
- Settings hold values only. Hosts, themes, keymap, transfers, notifications and command registration belong to their own modules.
- All reusable controls come from `labonair-ui-kit`. User-facing messages go through the Notifications registry. New permanent chrome needs an ADR.
- Never block the GPUI foreground thread. No `unwrap()` on predictable runtime errors. Never expose secrets in source, logs, SQLite, tests or commits.
- `docs/product.md` states that extension and marketplace workflows need an explicit product decision, capability owner, service contract and security/distribution review. The owner's goal G is the product decision for **local Lua extensions**; the owner, contract and security review still have to be written (WP0, WP11). It is not approval for a marketplace.
- `docs/architecture.md` says `labonair-events` is a transport primitive only: **no feature semantics or second global event registry may be added there.** The public automation event catalog needs its own contract (WP5).

---

## 4. Current state of the code

### 4.1 Configuration and settings [code]

- Files: `<config_dir>/config.json` (JSONC), `<config_dir>/keymap.json`, `<project>/.labonair/settings.json`. `config_dir()` and `data_dir()` come only from `labonair_filesystem::paths` (ADR 0022). Data dir is `<data_local_dir>/Labonair`.
- Crates: `settings`, `settings-content`, `settings-json`, `settings-macros`, `settings-ui`.
- Layers: `SettingsLayer` in `crates/settings/src/store.rs`; **declaration order is merge order** (`Default, User, Os, Profile, Project(id), Language(name)`). `Os` and `Profile` currently have no loader.
- UI writes are surgical JSONC edits (comments and unknown keys preserved) on one writer thread. Files are watched and live-applied. `set_field_value` (`settings-ui/src/view.rs`) is the single UI write path. `SettingsStore::source_of(path)` reports which layer supplies a value.
- Groups: `general`, `appearance`, `terminal`, `editor`, `fileManager`, `workspace`, `connections`. Defaults: `crates/settings-content/assets/settings/default.json`, which must equal `SettingsContent::defaults()` (test `defaults_matches_shipped_default_json`).
- Project whitelist: `PROJECT_SETTINGS_WHITELIST` in `crates/settings/src/project.rs`.

**Recipe for adding a setting:** (1) `Option<T>` field and default in `settings-content/src/<area>.rs`; (2) entry in `default.json` with a comment; (3) accessor in `settings/src/concrete.rs`; (4) `field!` entry in `settings-ui/src/schema.rs`; (5) placement in `settings-ui/src/pages.rs`; (6) decide project whitelist; (7) consume it in the owning crate with live reload; (8) tests; (9) update `docs/settings.md`. A field without a consumer must not be added.

### 4.2 Commands and keymap [code]

- `labonair-command-palette-core`: `CommandId(&'static str)` (`Copy`), `CommandDescriptor` (title, section, aliases, search terms, contexts, default bindings), `CommandRegistry` (register only, duplicate is an error), `CommandProvider`, `SubmenuRegistry`/`SubmenuDescriptor`/`SubmenuItem`. `CommandId::new(&'static str)` supports owner-defined ids; `from_action_name` resolves only built-ins, owner ids are resolved against the live registry (`keymap::runtime::command_among`). Roughly 150 command ids in `command_id.rs`.
- Naming rule (ADR 0029): `^[a-z_]+::[A-Z][A-Za-z0-9]*$`; renames go through `LEGACY_ALIASES`.
- `labonair-command-palette-runtime`: `CommandHandlerRegistry` with handlers `Fn(&mut Window, &mut App)` (**no arguments, no result, no explicit target**); `PaletteActionHandlerRegistry` routes `PaletteAction { owner, kind, args }`.
- Shell: `crates/shell/src/commands.rs` (`CommandDispatcher`), `menu.rs` (`action_for` maps command ids to GPUI actions, with a generic bridge for owner handlers), `keymap_loader.rs` (load, apply, watch).
- `keymap.json`: array of `{ "context": ..., "bindings": { "ctrl-k ctrl-s": "keymap::OpenKeymap" } }`. `null` unbinds. Multi-stroke chords work. A string argument (`["terminal::SendText", "ls\n"]`) is accepted only for `terminal::SendText` and `terminal::SendKeystroke` (`ARGUMENT_ACTIONS` in `keymap/src/file.rs`). **No key modes.** Invalid edits keep the last good document. `KeybindSource` is `Default`, `BaseKeymap` (reserved), `User`.

### 4.3 Sessions and restore [code]

- Snapshot types: `crates/workspace/src/session.rs` and `session_v3.rs` (`SpacesSnapshot`, `TabSnapshot::{Workspace, Editor, Sftp, ...}`, `PaneSessionSnapshot { kind: Local|Ssh, cwd, host_id, scrollback_id, resume_command, host_session_id, host_kind }`).
- Shared storage: `crates/workspace-storage` (`workspace.db`) with durable UUIDs for Space, Tab, Pane and split nodes (ADR 0010). In memory, `PaneId = u64` (`workspace/src/pane.rs`). Sync loop in `workspace/src/shared_workspace.rs` (200 ms sync interval, 1 s capture fallback).
- `general.sessionRestore` (default `true`). Scrollback is persisted (`terminal.sessionScrollbackLines`, `scrollbackMaxSizeMb`, `scrollbackRetentionDays`).
- `terminal.sessionHost`: `"app"` (default; sessions end with the app) or `"detached"` (daemon `labonair-host`, Unix only, protocol v4, `docs/host-protocol.md`, ADRs 0009, 0010, 0023 to 0026).

### 4.4 Agent integration and resume [code]

- Detection: `crates/terminal/src/agent.rs`: `Agent::{ClaudeCode, Codex, Pi, OpenCode}`; `detect(process_name)`, `detect_process(name, title)` (handles node/bun-wrapped Claude through the title), `detect_screen` (SSH). Status heuristics: `Working`, `NeedsInput`, `Done`.
- UI: `crates/workspace/src/agent_integration.rs` (tab icon, badge, "finished" notification, keep-awake per ADR 0020).
- Resume: `crates/terminal/src/resume.rs` maps process name to a command: built-in `claude -> claude --continue`, `codex -> codex resume --last`; user overrides in `terminal.resumeCommands` (empty value disables). `crates/workspace/src/resume.rs` decides `Off | Offer | Run` from `terminal.resumeOnRestore` (`off | ask | auto`, default `ask`). Capture happens in `workspace/src/session_io.rs` from `view.handle().foreground_process()`; an unanswered offer is preserved.

**Known weaknesses** (derived from code, not reproduced at runtime):

1. No session ids: two panes running the same agent in the same directory would both resume the most recent conversation.
2. Launch flags (model, permission mode, ...) are lost.
3. Resume uses only the process name. A node/bun-wrapped Claude Code is detected for the tab badge but gets **no resume command**.
4. Pi and OpenCode are detected but have no default resume command.
5. SSH panes never resume.
6. One heuristic string per pane; no trust model beyond "contains no control characters".

### 4.5 Automation surfaces [code]

- **No CLI**: the `labonair` binary parses no arguments. `labonair-host` accepts only `--data-dir`. The host daemon knows sessions but not tabs, panes or layout.
- **No scripting, no extension system.** `docs/ideas/extensions-system.md` is a non-normative idea (data-only extensions first, code later, probably WASM). This spec replaces its code-execution direction with Lua; update or supersede that idea document in WP0.
- **MCP bridge** (`mcp-core`, `mcp-server`, `docs/automation.md`): localhost HTTP, bearer token, off by default, per-tab grants, six tools (`list_sessions`, `run_command`, `read_output`, `send_keys`, `open_tab`, `close_tab`), honours host `block_agent_access`. `docs/security.md` records a **known gap**: the host-block check fails open when the host row is missing or the query fails.
- `labonair-mcp-core::LocalTerminalAccess` (write, subscribe) is a narrow terminal contract; `crates/shell/src/local_terminal_access.rs` adapts it.

### 4.6 Terminal plumbing [code]

- `crates/terminal-core/src/engine.rs`: `OscSniffer` taps OSC 0/1/2 (title), 7 (cwd, ignored while a command runs), 133 A/B/C/D (prompt and command boundaries, exit code); buffer limit 8192 bytes. OSC 8 hyperlinks are captured in the grid snapshot.
- `crates/terminal-core/src/shell_integration.rs` sets `TERM`, `COLORTERM`, `TERM_PROGRAM=Labonair`, `LABONAIR_TERMINAL=1` and shell rc injection for zsh and bash (`crates/terminal-integration/src/scripts`).
- Terminal view: `crates/workspace/src/views/terminal.rs`. `TerminalSessionHandle` (`crates/terminal/src/registry.rs`) offers `write`, `foreground_process`, `host_session_id`, `is_hosted`.
- Padding is a constant: `TERMINAL_PADDING = 9.0` in `crates/workspace/src/frame_insets.rs`.
- Font fallbacks are hardcoded in `crates/theme-tokens/src/typography.rs` (`glyph_fallbacks`); typography pipeline is ADR 0017.
- [grep] Not found: OSC 9/777 notifications, OSC 7577, clicking links in the terminal view, focus-follows-mouse, split autobalance, minimum contrast for terminal text, Dock badge, notification sounds, key-sequence hints, quick terminal, Ghostty/iTerm theme import.

### 4.7 Other contracts to reuse

- Notifications: `labonair-notifications` (`Notification`, `notification_center(cx)`), ADRs 0011, 0012, 0014.
- Panels and status items: `labonair-panel` (`Panel`, `PanelRegistry`, `StatusItem`, `StatusItemRegistry`).
- Settings pages: `SettingsSurfaceRegistry` (owner surfaces).
- Snippets: `labonair-snippets` with command-palette submenu.

---

## 5. Rex reference (research summary)

Sources are listed in Appendix E. Rex is a server/client terminal product; its server owns sessions ("session > window > block").

### 5.1 Configuration

- One Lua file `~/.config/rex/init.lua` (`REX_CONFIG` overrides), `require` for splitting. Used for key bindings, custom actions, modes, other servers, resume rules.
- Reload is manual (`rex config reload`); `rex config check` validates; `rex keymap` lists effective bindings with source lines.
- A bad API call is skipped with a warning and the rest loads; a syntax error fails the load and the last good configuration stays.
- **Rex has no general declarative settings file.** Its Mac app has GUI settings (Appendix A); `rex.set` currently covers only resume rules, and the docs announce general settings for a future version.
- Key binding precedence: client defaults < config file < shortcuts set in the app. (Labonair deliberately differs per D1.)

### 5.2 Lua API (Lua 5.1)

- Keys: `rex.bind(key, action|fn, args)`, `rex.unbind(...)`, `rex.mode(name, {exclusive})`, `rex.bindings()`, `rex.modes()`. Sequences use `>`; modes use `mode/key`; `once`, `exit`, `exit_all`; Escape leaves a mode.
- Actions: `rex.action{ name, title, run(ctx,args), description, category, keywords, args, repeats }`; `args` types `string number integer boolean object array any`, `?` marks optional, or a JSON Schema; `ctx` has session, block, client and `origin` (`key|palette|cli|api|script`). `rex.invoke`, `rex.client.queue`.
- Server calls: `rex.session.<method>{}`, `rex.call(method, args)`, `rex.block.call(...)`, `rex.layout.*`.
- Events (scripts only; handlers in the config file are never called): `rex.on`, `rex.wait(event, filter, timeout)`, `rex.sleep`, `rex.stop`.
- Timers: `rex.after`, `rex.every` (never concurrent with other Lua; missed ticks coalesce; max 1024).
- Processes: `rex.exec(argv, {cwd, env, timeout})` without a shell, returns `ok, code, stdout, stderr`; `rex.exec.start` with streaming callbacks and `detach`.
- Misc: `rex.json.encode/decode`, `rex.log`, `rex.set`, `rex.match.{uuid,id,name,any,under}`, `rex.host`.
- Prompts: `rex.ui.input{title, placeholder, value, confirm, timeout}` and `rex.ui.pick{items, multiple, allow_other, ...}` (max 2000 items; item `id,title,subtitle,icon,detail,selected`); failure returns `nil, reason` (`cancelled, timeout, no_client, unsupported, busy, failed`); only usable inside an action's `run`. An action should accept the value as an argument and prompt only when it is missing.
- Actions have 30 s to finish.

### 5.3 Events

Session: `window_created/closed/label_changed`, `active_window_changed`, `block_created/closed`, `session_label_changed`, `session_view_changed`, `client_connected/disconnected/connection_changed`. Terminal: `child_exited{exit_code}`, `pwd_changed{pwd}`, `title_changed{title}`, `bell`, `process_changed`, `desktop_notification{title,body}`, `progress_report`, `clipboard_written`, `program_status_changed/removed`, `program_resume_changed` (never includes commands, because they can hold secrets). Server: `session_created/destroyed`, `client_joined/left/changed`, `keymap_changed`, `hosts_changed`. Unknown event names are not errors.

### 5.4 CLI and server API

- Commands include `new, ls, run, split, do, send, send-key, capture, kill, open, cp, forward, focus, zoom, move, swap, resize, session/window/block/client ..., events, wait, api list|describe|call, actions, server ..., config check|reload, keymap, hosts, completion, terminfo, skill, version`.
- Targets `-s/-w/-b/-C/-S`; resolution order: full id, case-insensitive label, 1-based position, id suffix of at least 4 characters. Ambiguity changes nothing and lists matches.
- Exit codes: 0 ok, 1 failure, 2 bad command line, 3 target missing or ambiguous, 4 server unreachable, 130 interrupted.
- `--json` output; `--wait` returns the program's exit status.
- Environment in every terminal: `REX_BLOCK`, `REX_SERVER`, `REX_BIN_DIR` (also prepended to `PATH`).
- The API documents itself: `api list`, `api describe <method>` (input/output JSON Schema and examples), `api call <method> <json|@file|->`.

### 5.5 Agent skill

`rex skill setup|status|remove|show` installs a skill (`~/.claude/skills/rex`, `~/.agents/skills/rex`) plus a session-start hook (Claude Code `~/.claude/settings.json`, Codex `~/.codex/hooks.json`; OpenCode and Pi have no hook). Flags `--agent`, `--dry-run`, `--project`, `--force`, `--session-naming`, `--json`. States: `current, outdated, missing, foreign, unreadable, unsupported`. Honours `CLAUDE_CONFIG_DIR` and `CODEX_HOME`.

### 5.6 Session restore and resume rules

- Server restart restores sessions, tabs, panes and labels. Programs are relaunched, not preserved: (1) a program's own report (OSC 7577), else (2) a `detect` rule, else (3) a shell in the saved directory.
- Resume rules: `command` (prefix with matchers), `flags` (`keep | drop | refuse`, value arity `none | 1 | optional | many`), `dir` restriction, `except` subcommands, `detect`, `run`, `prefix`. A rule with `flags` is strict: an unlisted flag means no resume.
- Shipped command shapes: `claude --resume <uuid>`, `codex resume <uuid>`, `copilot --resume <uuid>`, `crush --session <uuid>`, `gemini --resume <uuid>`, `opencode --session <id>`, `pi --session <uuid>`. In Rex only Claude Code (via hook) and newer Pi actually report. Confirm each shape against the installed CLI before shipping it [verify].
- A failed resume is never retried; no resume as root; saved commands are plain text in `0600` files; a wrapped/sandboxed program is not resumed.

### 5.7 Ideas to adopt, and where to do better

Adopt: one action system for keys, palette, CLI and Lua; typed action arguments; self-describing API; stable exit codes; terminal environment variables; OSC 7577; trust rules; agent skill.

Do better: persistent event handlers in `init.lua`; automatic reload; all settings scriptable; per-command boundary events from OSC 133; custom status items; safer resume defaults.

---

## 6. Target architecture

### 6.1 One command layer, many front ends

```text
keymap.json ─┐
init.lua    ─┤
palette     ─┼─> Command registry (typed args, explicit target, result) ─> owner modules
labonair      ─┤        + public event catalog (typed, versioned)
MCP         ─┘
```

Rule: a new capability is exposed once, as a command and/or event by its owner. CLI and Lua must not grow private backdoors into features.

### 6.2 Configuration precedence

- Settings: `Default < User < Os < Profile < Project < Language < Script(init.lua)`.
- Keybindings: `Default < BaseKeymap < User (keymap.json) < Script (init.lua)`.

### 6.3 Proposed new modules and crates

| Module | Crate | Role |
|---|---|---|
| Automation | `labonair-automation-core` | UI-free, GPUI-free contracts: control protocol messages, method descriptors with JSON Schema, public event descriptors and sink trait, target addressing. Owners depend on this to publish. |
| Automation | `labonair-automation` | Control socket server, method registry, event fan-out, bridge to the GPUI foreground. |
| Automation | `labonair-cli` (library, no bin of its own) | Argument parsing and thin client of the control socket; no GPUI. Called by the `labonair` binary (D5a). |
| Scripting | `labonair-scripting` | Lua runtime, `lab` API bindings against registries and contracts, config staging, reload. |
| Resume | extend Terminal or add `labonair-resume` | OSC 7577 parsing, records, trust rules, storage. Decide in the ADR; keep the parser GPUI-free (near `terminal-core`). |
| Extensions | `labonair-extensions`, `labonair-extensions-ui` | WP11 only. |

Do not create empty crates ahead of need. Every new edge goes into `scripts/crate-graph.toml`. Feature crates must not depend on `labonair-scripting` or `labonair-automation`; they depend only on the contract crate.

### 6.4 ADRs to write

Next free number is 0035 (check `docs/adr/` first). Written so far: A is [0034](docs/adr/0034-typed-commands-and-public-ids.md), F is [0033](docs/adr/0033-key-modes-in-keymap-file.md); WP1 additionally needed [0030](docs/adr/0030-terminal-cursor-force-style-and-font-fallbacks.md), [0031](docs/adr/0031-terminal-program-notifications.md) and [0032](docs/adr/0032-agent-status-alert-channels.md). B to E are open.

| ADR | Topic | Before |
|---|---|---|
| A | Typed command arguments, targets, results, runtime-registered commands | WP4 |
| B | Automation module: public event catalog and control protocol, socket security | WP5, WP6 |
| C | Lua scripting: runtime (D2), `Script` layers (D1), threading, trust | WP7 |
| D | Program resume: OSC 7577, records, storage format, trust rules, host protocol additions | WP8 |
| E | Extensions: package format, permissions, sandbox, product decision | WP11 |
| F (if needed) | Key modes in the keymap file format | WP3 |

Also update `docs/product.md`, `docs/architecture.md`, `docs/modules.md`, `docs/registries.md`, `docs/settings.md`, `docs/security.md`, `docs/automation.md` and `docs/README.md` in the same change as the ADR that affects them.

---

## 7. Work packages

### 7.0 Order and dependencies

```text
WP0 -> WP1 (settings P1)
    -> WP2 (resume quick fixes)
    -> WP3 (key modes, hints)
    -> WP4 (typed commands) -> WP5 (events) -> WP6 (control + CLI) -> WP9 (agent skill)
                                           -> WP7 (Lua)          -> WP11 (extensions)
       WP8 (resume protocol): parser/records after WP0; CLI parts after WP6; Lua rules after WP7
       WP10 (settings P2/P3): any time after WP1
```

---

### WP0: Baseline and decisions

> Status: done (see the progress file for deviations and open verification).

- Run `scripts/check.sh` on the unchanged tree; record the result in the progress file.
- Ask the owner about D2 (runtime) and D5a to D7 if they are available; otherwise proceed with the defaults.
- Update `docs/product.md` (local Lua extensions are a product decision; marketplace is not) and mark `docs/ideas/extensions-system.md` as superseded in its code-execution direction.
- Create task files under `docs/tasks/rework/` from `TASK-TEMPLATE.md` as WPs are started, and index them in that folder's README.

Done when: baseline recorded, docs updated, no code change needed.

---

### WP1: Settings, priority 1

> Status: done (see the progress file for deviations and open verification).

All keys follow the recipe in 4.1, live-apply, and are visible in the settings UI. Names are proposals; keep them consistent with existing camelCase keys.

| Key | Type / default | Behaviour | Owner and consumer |
|---|---|---|---|
| `terminal.terminalPaddingX`, `terminal.terminalPaddingY` | integer px, `-1` = automatic (today's behaviour); range -1..64 | Space around terminal text, density-scaled; PTY rows/cols must follow | `frame_insets.rs`, `pane_view.rs` |
| `workspace.focusFollowsMouse` | bool, `false` | Hovering a pane focuses it; never while dragging, selecting, or while an overlay is open | Workspace |
| `workspace.autobalanceSplits` | bool, `false` | Equalise pane sizes when a pane opens or closes; keep manually dragged dividers | Workspace (see `pane::ResetPaneSizes`) |
| `terminal.terminalCursorForceStyle` | bool, `false` | Ignore application requests to change cursor shape | terminal-core engine |
| `terminal.terminalMinimumContrast` | float 1.0 to 21.0, `1.0` = off | Adjust foreground colour to reach the ratio against its background | terminal renderer; reuse contrast math without creating a forbidden crate edge |
| `terminal.terminalFontFallbacks` | string array, `[]` | User fallback families, tried before the built-in ones; mark uninstalled families | typography pipeline (ADR 0017), `theme-tokens` |
| `terminal.terminalNotifications` | bool, `true` | Programs may raise notifications through OSC 9 and OSC 777; do **not** treat `OSC 9;4` (progress) as a notification; sanitise control characters, bound length, rate-limit | OSC sniffer to Terminal event to Notifications registry; also forward through the detached host |
| `terminal.agentStatusAlerts` | object per status (`needsInput`, `done`) with `tabBadge`, `notification`, `dockBadge`, `sound`; defaults reproduce today's behaviour | Per-status alert channels; keep `agentIntegrationNotify` as migration input with a removal condition | agent integration; Dock badge and sound are macOS adapters |
| `terminal.agentAlertVolume` | float 0.0 to 1.0, `0.5` | Sound level | same |

Only add a status (for example `error`) if it can actually be detected.

Acceptance: each key has default, validation, live reload, UI row, test; `docs/settings.md` updated; visual verification recorded as done or explicitly open.

---

### WP2: Agent resume quick fixes

> Status: done (see the progress file for deviations and open verification).

1. Use the detected agent identity (the same detection the tab badge uses) to pick the resume entry, so node/bun-wrapped Claude Code gets a resume command. Write the failing test first.
2. Add default resume commands for Pi and OpenCode **only** after confirming the exact flags with the installed CLI's help or official docs [verify]. Do not guess. Without confirmation, leave them out and record it.
3. When several panes of one space would resume the same agent in the same directory with a "continue latest" command, never auto-run more than one: downgrade the others to `Offer` with an explanatory banner. This is a stopgap; WP8 solves it.

Acceptance: unit tests for each case; existing behaviour for user `resumeCommands` unchanged.

---

### WP3: Key modes and sequence hints

> Status: done (see the progress file for deviations and open verification).

- Key modes in `keymap.json`: add an optional `"mode": "resize"` to a block; actions `keymap::EnterMode {name, once?}`, `keymap::ExitMode`, `keymap::ExitAllModes`; per-mode option `exclusive` (unbound keys are swallowed). Escape exits unless bound in the mode. Modes nest; the most recent is checked first. Mode name `^[a-z0-9_-]+$`.
- Check in `vendor/gpui` how key context predicates and pending multi-stroke input work before designing; record findings in `docs/gotchas.md`.
- Show the active mode (a status item registered by the keymap module; it disappears outside modes).
- `workspace.showKeySequenceHints` (bool, `true`): after the first stroke of a chord, show the possible continuations in the overlay layer (which-key style), built from UI-kit.
- Entering a mode needs an argument: until WP4 lands, accept the two-element array form for `keymap::EnterMode`.
- Keymap editor displays modes. Invalid files keep the last good keymap.

Acceptance: parser, merge and conflict tests; a documented example (resize mode); terminal input is not eaten outside modes.

---

### WP4: Typed command arguments, targets, results

> Status: done (see the progress file for deviations and open verification).

This is the foundation for CLI and Lua.

- Descriptor gains an argument schema: named arguments of type `string, number, integer, boolean, object, array, any`, optional flag, description. Expressible as JSON Schema. UI-free (`command-palette-core`; `serde_json` is acceptable there).
- Execution gains: `args: serde_json::Value`, `CommandContext`-like invocation info `{ target: { space?, tab?, pane? }, origin: key|palette|menu|cli|lua|mcp }`, and `Result<serde_json::Value, CommandError>` with codes `bad_args, no_target, ambiguous_target, unavailable, denied, failed`. Extend `CommandHandlerRegistry`; migrate handlers incrementally, existing zero-argument handlers keep working.
- Commands that act on "the focused pane" must accept an explicit target and must **not** steal focus when one is given.
- Runtime-defined commands (needed by Lua): keep `CommandId` as the single identity. Because it wraps `&'static str`, either intern runtime names (leak once per unique name, deduplicated across reloads) or change the representation; decide in ADR A. The registry needs removal of all commands contributed by one source (for reload). The palette, keymap validation and menus must refresh from the new snapshot.
- Namespaces: user commands `user::Name`; extension commands `ext_<id>::Name` (letters and underscores only, per ADR 0029).
- `keymap.json`: allow `["namespace::Action", { ...args }]`; keep the string form for the two existing argument actions. Validate arguments at load and report diagnostics.
- First commands to get arguments: `tab::NewTerminal {cwd?, command?, label?, focus?}`, `pane::Split{Left,Right,Up,Down} {cwd?, command?, label?, ratio?, focus?}`, `pane::Resize* {amount?}`, new `pane::SendText {text}`, `pane::SendKey {key}`, `pane::SetLabel {label}`, `tab::Select {index|id}`, `tab::Rename {label}`, open project/file/SFTP/SSH commands (by path or host id, never with secrets).
- Public identifiers: use the durable shared UUIDs (`space:<uuid>`, `tab:<uuid>`, `pane:<uuid>`); define behaviour while shared storage is unavailable. Pane labels are new state: persist them with the pane and migrate snapshots compatibly.
- `command` arguments are argument arrays executed without building shell source, or are typed into the shell; make the distinction explicit in the schema (`argv` versus `input`).

Acceptance: registry and handler tests without launching the app; every argument command callable from palette, keymap and a test harness; no behaviour change for existing bindings.

---

### WP5: Public event catalog

- `labonair-automation-core` defines `EventDescriptor { name, version, schema }` and a sink trait. Owners register and publish typed events; no new semantics in `labonair-events`.
- Delivery is asynchronous and bounded; a slow consumer loses events with a `events.lagged {count}` marker and never blocks producers or the UI.
- Every event carries `type`, `time`, and `space`/`tab`/`pane` ids where applicable. Never include secrets, credentials, resume command lines or clipboard contents.

| Event | Fields | Source |
|---|---|---|
| `app.started`, `app.quitting` | | shell |
| `config.reloaded`, `settings.changed` | `keys` | settings |
| `theme.changed` | `id`, `appearance` | theme |
| `space.switched`, `workspace.project_opened` | `root?` | workspace |
| `tab.created/closed/focused/renamed` | `kind`, `label` | workspace |
| `pane.created/closed/focused/renamed` | `kind` | workspace |
| `terminal.cwd_changed` | `cwd` | OSC 7 |
| `terminal.title_changed` | `title` | OSC 0/1/2 |
| `terminal.bell` | | engine |
| `terminal.command_started` | `command?` | OSC 133;C |
| `terminal.command_finished` | `exit_code?`, `duration_ms` | OSC 133;D |
| `terminal.exited` | `exit_code?` | terminal exit |
| `terminal.process_changed` | `name?` | foreground process poll |
| `terminal.notification` | `title`, `body` | OSC 9/777 (WP1) |
| `agent.status_changed` | `agent`, `status` | agent tracker |
| `agent.session_reported` | `agent` | WP8 |
| `ssh.connected/disconnected` | `host_id` | SSH |
| `transfer.finished` | `job_id`, `ok` | transfers |

Unknown event names in subscriptions are accepted. New fields are additive.

Acceptance: contract tests per event; detached-host sessions emit the same terminal events (needs additive protocol fields and `docs/host-protocol.md` update).

---

### WP6: Control server and CLI

#### Transport and security

- Unix domain socket per app instance under `<data_dir>/control/`, directory `0700`, socket `0600`. Keep names short: macOS limits socket paths to about 104 bytes [verify against how `labonair-host` handles it].
- Verify the peer uid equals the app's uid.
- Gated by `automation.controlSocket` (D6). The `automation` settings group is new: document it, keep it off the project whitelist.
- Same OS user is the trust boundary (`docs/security.md`). In addition: **`send_text`, `send_key`, `capture` and `run` on an SSH pane must honour the host's `block_agent_access`**, because agents will use the CLI. Fix the fail-open gap in that check first (deny on missing row or query error), with tests.
- No method returns secrets, tokens, credential material or resume command lines of other panes without the documented `resume` methods.
- Remote SSH panes get no socket and no tokens forwarded.
- A running-as-root app refuses to start the socket.

#### Protocol

Newline-delimited JSON. First message is a hello with `protocol` version and client name. Requests `{"id", "method", "params"}`; responses `{"id","result"}` or `{"id","error":{"code","message","data?"}}`; events `{"event":{...}}` after `events.subscribe`. Additive evolution; a version bump for breaking changes. Bound message size. Document in a new `docs/control-protocol.md`.

Methods (each registered with description, input and output schema, example): `api.list`, `api.describe`, `server.version`, `space.list`, `tab.list|new|focus|close|rename`, `pane.list|get|split|focus|close|zoom|resize|set_label|send_text|send_key|capture`, `command.list|run`, `events.subscribe`, `wait`, `config.check|reload`, `keymap.list`, `notify`, and later `resume.report|clear|list`, `ext.*`.

#### CLI (`labonair`)

Entry point rules (D5, D5a):

- Dispatch happens at the very start of `main` in `crates/app/src/main.rs`, **before** logging setup (it writes to stdout), data-dir migration, settings migration or any GPUI initialisation. CLI output on stdout stays clean and machine-readable; the CLI never opens a window or migrates user data.
- No arguments: start the app. GUI flags such as `--safe-mode` (WP7) also start the app. Ignore the `-psn_*` argument macOS may pass. Check how `labonair://` URLs arrive on each platform and keep them working [verify].
- A known subcommand, `help`, `--help` or `--version`: run the CLI and exit.
- Anything else is a usage error (exit 2); never fall through to starting the app.
- The same binary links the GUI libraries: check that CLI subcommands run on a headless Linux machine without a display, and record which shared libraries are still required [verify].
- `cargo run -p labonair` keeps starting the app; `cargo run -p labonair -- ls` runs the CLI.
- A legacy Tauri app may be installed under the same name; make sure `PATH` inside Labonair terminals resolves to the running build.

```text
labonair ls | version
labonair new-tab [--cwd DIR] [--label L] [--focus=false] [-- CMD...]
labonair split --right|--left|--up|--down [--ratio PCT] [--cwd DIR] [--label L] [-- CMD...]
labonair run [--wait] [--keep-open] -- CMD...
labonair send [TEXT | -]          # types text, does not press Enter
labonair send-key KEY...
labonair capture [--lines N] [--trim] [--unwrap]
labonair focus TARGET | zoom [--on|--off] | close TARGET | rename LABEL
labonair wait [--for DURATION] TARGET
labonair do COMMAND::Name [key=value...] [--args JSON]
labonair events [--all] [--filter NAME]
labonair api list [-q] | describe METHOD | call METHOD [JSON|@FILE|-]
labonair config check [PATH] | reload
labonair keymap
labonair completion bash|zsh|fish
```

- Global options: `--json`, `-s/--space`, `-t/--tab`, `-p/--pane`, `--instance`.
- Target resolution: full id, case-insensitive label, 1-based position, id suffix (at least 4 characters). Ambiguity performs nothing and lists matches.
- Defaults from the environment: `LABONAIR_SOCKET`, `LABONAIR_PANE`, `LABONAIR_TAB`, `LABONAIR_SPACE`; `LABONAIR_BIN_DIR` is prepended to `PATH` by shell integration. These are set for local terminals only.
- Detached sessions can outlive the app instance that set `LABONAIR_SOCKET`: fall back to discovering a live instance socket.
- Exit codes: 0 ok, 1 failed, 2 usage, 3 target missing/ambiguous, 4 app unreachable or socket disabled (print how to enable), 5 denied, 130 interrupted. With `run --wait`, return the program's status.
- `wait` and `run --wait` rely on terminal exit or OSC 133;D; say so clearly when shell integration is missing.
- `labonair config check` must work without a running app.
- Inside Labonair terminals `labonair` resolves through `LABONAIR_BIN_DIR`. For use elsewhere, offer a palette command that links the bundle executable (`Labonair.app/Contents/MacOS/labonair`) into a user `PATH` directory, after confirmation and without overwriting a foreign file (`scripts/package-macos.sh`, `docs/release.md`).

Acceptance: protocol round-trip tests against an in-process server; security negative tests (socket off, wrong uid where testable, blocked host, oversized message, ambiguous target); CLI integration tests with temp directories; dispatch tests (no arguments, GUI flag, subcommand, unknown argument).

---

### WP7: Lua scripting and `init.lua`

#### Files and lifecycle

- Entry point `<config_dir>/init.lua`; `require` resolves only inside `<config_dir>` and `<config_dir>/lua/`. `LABONAIR_INIT` overrides the entry path. No file means no Lua cost beyond startup detection.
- **Safe mode**: `LABONAIR_NO_INIT=1` and a `--safe-mode` argument skip user scripts; a palette command reopens the app guidance.
- Watch entry and required files and reload automatically; also `labonair config reload` and a palette command.
- Load is transactional: execute into a staging configuration, then swap atomically. Syntax or uncaught runtime errors keep the last good configuration (on first start: none applied). A bad argument to a `lab` function warns with file and line and is skipped. Unknown setting keys warn, so one file works across versions. Errors go to Notifications with an "open file" action.
- Some settings are read once at startup (for example `general.sessionRestore`, `general.defaultStartupTab`): the initial load must complete (bounded, for example 500 ms, off the GPUI event loop) before those are consumed.
- Never execute project-level Lua (D4).

#### Execution model

- One dedicated Lua thread owns the runtime. The GPUI thread never waits synchronously for Lua. Calls from Lua into the app are request/reply messages.
- Callbacks never run concurrently. Event handlers are queued; guard against self-triggered loops (depth and rate limit).
- Budgets: load 2 s, event handler and key function 5 s, action 30 s (prompt waiting excluded); memory limit (start with 256 MB); interrupt runaway code. A repeatedly failing handler is disabled until reload, with one notification.
- User `init.lua` is trusted code with the full `lab` API. Extension code (WP11) is not.

#### Settings and keys

- Add `SettingsLayer::Script` as the highest layer. It is never written to `config.json`.
- The settings UI shows such rows as inert with "Set in init.lua:LINE" and an "open" action; reset is disabled there. A command that writes an overridden value (for example font zoom) must tell the user why nothing changes, or apply a temporary in-memory override; choose in ADR C.
- Add `KeybindSource::Script`; keymap editor shows the source line and does not edit script bindings.

#### API (target surface; refine in ADR C)

```lua
-- settings
lab.set("terminal.terminalFontSize", 15)      -- load only
lab.get("terminal.terminalFontSize")

-- keys
lab.bind("ctrl-b c", "tab::NewTerminal")
lab.bind("ctrl-shift-r", "pane::SplitRight", { cwd = "~/src" })
lab.bind("ctrl-alt-x", function(ctx, ev) return true end)  -- false: pass through
lab.bind("cmd-k", function() end, { context = "Terminal" })
lab.unbind("cmd-d")
lab.mode("resize", { exclusive = true })
lab.bind("resize/left", "pane::ResizeLeft", { amount = 5 })
lab.bindings{ command = "pane::SplitRight" }

-- commands
lab.action{
  name = "user::DevLayout", title = "Dev Layout",
  description = "...", category = "Mine", keywords = { "dev" },
  args = { file = "string?", ratio = "number?" },
  contexts = { "Terminal" },
  run = function(ctx, args) end,
}
lab.invoke("pane::SplitRight", { focus = false })

-- events and timers (persistent in init.lua)
local h = lab.on("terminal.command_finished", function(ctx, ev) end)
h:cancel()
lab.after(2, function(ctx) end)
local t = lab.every(30, function(ctx) end)
lab.wait("terminal.exited", { pane = id }, 600)      -- inside actions/handlers
lab.sleep(0.5)

-- workspace and terminals
local p = lab.pane.current()
local r = p:split{ direction = "right", cwd = p.cwd }
r:send("cargo watch -x check"); r:send_key("enter")
r:capture{ lines = 200 }; r:focus(); r:zoom(true); r:close(); r:set_label("watch")
lab.pane.list(); lab.tab.new{ cwd = "~" }; lab.tab.list(); lab.space.list()
lab.layout.apply(lab.layout.horizontal(0.6,
  lab.layout.terminal{}, lab.layout.terminal{ argv = { "htop" } }))

-- processes, files, data
local res, err = lab.exec({ "git", "status", "--short" }, { cwd = "~/src", timeout = 10 })
local proc = lab.exec_start({ "make" }, { stdout = function(chunk) end, detach = false })
lab.fs.read(path); lab.fs.write(path, text); lab.fs.exists(path); lab.fs.list(dir)
lab.json.encode(v, { indent = true }); lab.json.decode(s)

-- UI
lab.notify{ title = "Done", body = "...", level = "info" }
local name = lab.ui.input{ title = "Branch", value = "feat/" }
local id = lab.ui.pick{ title = "Project", items = items, multiple = false, allow_other = true }
lab.statusbar.add{ id = "user.k8s", side = "right", text = function() return "..." end,
                   interval = 10, on_click = "user::PickContext" }

-- resume trust (WP8), logging, introspection
lab.resume.trust("claude", { dir = "~/src" })
lab.log.info("..."); lab.version; lab.platform; lab.has("statusbar")
```

Semantics:

- Fallible app calls return `nil, err`; programming errors (wrong types, duplicate action name) raise or warn at load.
- `lab.exec` takes an argument list, never a shell string. Processes are killed when the invoking callback ends unless `detach = true`.
- `lab.ui.*` work inside action `run` functions (coroutine-based), render through the command palette / UI-kit, and return `nil, "cancelled"|"timeout"|"unavailable"`.
- `lab.statusbar.add` registers through `StatusItemRegistry`; text callbacks run on the Lua thread and are cached.
- Ship a generated LuaLS annotation file (`lab.d.lua`) and write it into the config directory on request, for editor completion.
- Version the API (`lab.version`, `lab.has`).

#### Later contribution APIs (each registered by its owner, after the core works)

Custom themes and theme overrides; snippets; palette submenus; host definitions without secret material (reference existing credential ids only); sidebar panels with declarative content; layout templates.

Acceptance: headless tests for load/transaction/rollback, layering, binding precedence, action registration and reload cleanup, event delivery, budget enforcement, `require` confinement; documentation `docs/scripting.md` with examples; `docs/security.md` updated.

---

### WP8: Program resume (agents and other programs)

#### 8.1 OSC 7577 Program Resume Protocol

Public spec: https://www.superlogical.com/rex/docs/build/program-resume (read it in full before implementing; revision 0.5 dated 2026-11-25 at the time of writing; re-check for changes).

```text
OSC 7577 ; body ST          ST = ESC \ or BEL
body = key=value (":" key=value)* ":mac=" 64-hex     (mac is always last)
```

| Key | Meaning |
|---|---|
| `pid` | required, owning process |
| `time` | required, unix seconds; ignore if more than 60 s off, or older than the last accepted report for the same pid |
| `argv` | base64 elements joined by `,`; resume command; first element is a bare name (not starting with `-`) or absolute path; no control characters; valid UTF-8 |
| `cwd` | optional base64 absolute path |
| `clear` | `1`; exactly one of `argv` and `clear` |
| `need` | keys the terminal must implement, otherwise reject |
| `mac` | `SHA-256(body_before_":mac=" + ":" + token)`, hex. Not HMAC |

- Token: environment variable `OSC7577_TOKEN`, 22 to 64 characters `[A-Za-z0-9_-]`, cryptographically random, new for every PTY start, set only on the first process; **strip any inherited value**; never log, persist or expose it; never forward over SSH.
- **Ignore** (no effect) on bad/missing mac or bad time or truncated input. **Reject** (also delete that owner's records) on a verified but invalid report.
- Unknown keys are ignored unless listed in `need`. Accept at least 2048 bytes total and 64 `argv` elements (the sniffer buffer of 8192 is sufficient).
- Records: drop when the user deliberately closes the pane; keep on quit, crash and restart; drop about 2 s after the owner exits on its own (treat exits during shutdown as still running; track process start time against pid reuse). Prefer ancestor records over descendants. Resume at most one per pane.
- Do not clear records on RIS, DECSTR, alternate screen, erase or OSC 133.
- Restore: start the user's shell, let startup files run, then run the command as a job with each argv element passed as data (never build shell source; avoid builtins/functions shadowing the program); same user only; use `cwd` from the report (do not resume if it no longer exists), else the owner's cwd from the OS, never an OSC 7 value without opt-in; never retry a failed resume; do not accept reports when running as root.
- Persist each record and removal immediately, in files with mode `0600` under `data_dir` (arguments can contain secrets). Do not put commands into `workspace.db` change logs, events, logs or notifications.
- In detached mode the PTY engine runs in the daemon: records and tokens live there; add protocol fields and update `docs/host-protocol.md` (ADR D).

Verified test vectors (token `dummy-token-replace-me`; hashes re-computed with `sha256sum` while writing this spec):

```text
pid=74877:time=1795543200:argv=bnZpbQ==,LVM=,L2hvbWUvdXNlci8ubG9jYWwvc3RhdGUvbnZpbS9zZXNzaW9ucy84ZjJjMWQudmlt:mac=9dbb99bfb856749a87563839d7ce9062818d78cf25909db93f309e0cd3b1909b
  -> argv: nvim, -S, /home/user/.local/state/nvim/sessions/8f2c1d.vim
pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93
```

(Inject the clock in tests, since `time` is fixed.) Also cover the ignore/reject table from the public spec.

#### 8.2 Trust rules

A report is a request to run code. Labonair decides with rules:

- Rule: `command` (prefix, with matchers `uuid`, `id`, `name`, `any`, `under(dir)`, optional `prefix`), `flags` (`keep | drop | refuse`, arity `none | 1 | optional | many`), `dir` allow list, `except` subcommands, `detect`, `run`.
- A rule with `flags` is strict. Restored commands are **rebuilt** from the rule, not taken verbatim.
- Programs run under a non-shell wrapper (sandbox, sudo) are not resumed. Verify the reporting process matches the command where the OS allows.
- `any` is allowed only in detect rules. `under()` compares canonical paths, rejects `..`, re-checks symlinks right before running.
- Built-in rules for agents whose command shape you verified (5.6). **Permission-bypass flags default to `drop`** (D7).
- Configuration: `terminal.resumeRules` in `config.json` (user-only, never project) and `lab.resume.trust` in Lua. If a config fails to load completely, trust nothing from it.
- `terminal.resumeOnRestore` stays the master mode: `off`; `ask` shows the banner with the exact, escaped command (guard against bidirectional-override characters); `auto` runs only trusted records.
- Precedence per pane: trusted report record, then detect rule, then legacy `resumeCommands` and process-name defaults, then plain shell. Give the legacy path a removal condition.

#### 8.3 Agent reporting

- Claude Code: install a session-start hook that reports `claude --resume <session-id>` (plus allowed flags) for the pane, and re-reports when the session changes. Either write an OSC 7577 report to the pane's tty or use `labonair resume report`. Check the current hook contract in the official Claude Code docs, including whether hooks have a controlling tty [verify].
- Codex, OpenCode, Pi and others: implement only against verified hook or protocol support. Programs that support OSC 7577 natively work without extra code.
- Provide a small `resume-wrap` helper script (report, `unset OSC7577_TOKEN`, `exec`) written independently from the public spec, for arbitrary tools.
- Agents that run tools in sandboxes should remove the token from children; document this.

#### 8.4 Inspection

`labonair resume list [--pane P]` shows records with owner, program, cwd, time, trusted, rule or reason (`no_rule, program_differs, wrapped, flag_not_listed, flag_value, word_excepted, flags_differ, extra_argument, dir_not_allowed, launch_unreadable, config_incomplete`). A settings or palette view lists and deletes saved records.

#### 8.5 Layout restore gaps

While in this area, write a restore matrix (tabs, splits and ratios, cwd, labels, scrollback, editor and SFTP tabs, zoom, active tab, SSH reconnect) with a test or an explicit "not restored" note for each, and check that app-hosted (default) sessions do not lose scrollback or records after a crash.

Acceptance: parser and trust-rule unit tests including all negative cases; two panes with the same agent in one directory resume their own sessions; token never appears in logs, events, snapshots or SSH environments.

---

### WP9: Agent skill

- `labonair skill setup|status|remove|show` with `--agent`, `--dry-run`, `--project`, `--force`, `--json`.
- Install a `labonair` skill (guide that reads command help from the installed `labonair`, so upgrades update it) into `~/.claude/skills/labonair` and `~/.agents/skills/labonair`; hooks where supported. Honour `CLAUDE_CONFIG_DIR` and `CODEX_HOME`.
- Merge into existing agent settings without touching other entries; remove only what Labonair installed; never overwrite a foreign skill without `--force`. States: `current, outdated, missing, foreign, unreadable, unsupported`.
- Optional naming behaviour: `terminal.agentSessionNaming` (bool, `false`) lets agents label their tab.
- A palette command "Install Labonair for Agents" runs the same code, after showing which files will change.

Acceptance: tests with a temporary HOME, including idempotency and preservation of unrelated content.

---

### WP10: Settings, priority 2 and 3

| Prio | Item | Notes |
|---|---|---|
| P2 | Link opening policy `ask | always | never` for non-web schemes, plus a trusted-link list with removal | First confirm whether terminal links are clickable at all [grep: not found]; build OSC 8 and URL clicking with this policy |
| P2 | SSH agent selection: system or custom socket path (`connections.sshAgentSocket`, user only), status with key count | useful for third-party agents; see ADR 0024 |
| P2 | Character spacing, bold/italic rendering toggles, explicit bold/italic faces, synthetic styles | typography pipeline |
| P2 | Terminal selection foreground/background overrides, rounded selection, copy animation | |
| P2 | Smooth (pixel) scrolling | |
| P2 | Extended palette 16 to 255 per theme, force theme palette for text, import Ghostty and iTerm themes | Theme module owns it, not Settings |
| P2 | Update channel and automatic download/install | Updater |
| P2 | Pane header behaviour `always | hover | hidden` | |
| P3 | Quick terminal (global shortcut, edge pinning, size, close on focus loss, hide during screen sharing) | platform work, own ADR |
| P3 | App icon choice, Dock/menu-bar visibility, show window on launch, client label | macOS only |
| P3 | Developer mode with experimental flags | |

---

### WP11: Lua extensions

Start only after WP7 is stable.

- Owner module `extensions`; reuse the manifest/store/UI thinking of `docs/ideas/extensions-system.md` where it still fits.
- Package: directory or zip with `extension.json`: `id` (stable, `publisher_name`, letters and underscores for the command namespace), `name`, `version` (semver), `publisher`, `api_version`, `kind` (`lua`, `theme`, `icon-theme`), `entry`, `permissions`, `settings` schema, optional metadata.
- Installed under `<data_dir>/extensions/<id>/`. Install from local folder or archive; reject path traversal, absolute paths and symlinks; show requested permissions and require consent; re-consent when permissions grow.
- Permissions (deny by default): `exec`, `fs.read`, `fs.write` (scoped paths), `terminal.read`, `terminal.write`, `events`, `notifications`, `ui`. Absent permission means the API table is absent.
- Each extension runs in its own sandboxed Lua state with its own budgets. No native modules. No network API in the first version.
- Extension settings are values under `extensions.<id>.*`, rendered from the manifest schema on an "Extensions" settings page (ADR required for the new category).
- Contributions go through existing registries (commands, keybinding defaults, status items, themes, snippets); disabling removes them cleanly.
- UI: extensions list with enable, disable, uninstall, permissions, errors. `labonair ext list|install|remove|enable|disable`.
- `init.lua` can configure or disable extensions; user configuration always wins over extension defaults.
- No remote index until the owner asks; it needs its own security and distribution review.

Acceptance: sandbox escape tests (no `exec`/`fs` without permission, `require` confinement, budget enforcement), install validation tests, clean unregistration.

---

## 8. Cross-cutting requirements

- **Performance:** no measurable cost on the terminal output hot path when no subscriber or script exists; respect `docs/performance.md`.
- **Errors:** through Notifications with deduplication; never feature-local toasts.
- **Persistence:** every new format is versioned, migrated idempotently and recoverable from corruption (keep last good).
- **Detached host:** protocol changes are additive where possible and follow ADRs 0023 to 0025.
- **Security review** in `docs/security.md` for each of: control socket, scripting, resume records, extensions.
- **Docs:** user-facing `docs/cli.md`, `docs/scripting.md`, `docs/resume.md`; update `README.md` and `CHANGELOG.md`.
- **Dependencies:** document why for each new one (`mlua` with its C++ build requirement for Luau, a SHA-256 crate if none is present, CLI argument parser). Check licences against `docs/LICENSES.md`.

## 9. Risks and open questions

| Topic | Note |
|---|---|
| D2 runtime | Unconfirmed; see 2.2. |
| D1 reading | `init.lua` also overrides project settings and per-language settings. If a project override should beat a global script value, the layer order changes. |
| Typed commands (WP4) | Largest refactor; many workspace handlers assume the focused pane and a `Window`. Migrate in small steps. |
| `CommandId` is `&'static str` | Runtime commands need interning or a representation change. |
| macOS cannot be verified here | Dock badge, sounds, packaging, socket path length and visual checks need a macOS host. |
| Agent CLIs change | Resume flags, hook formats and status heuristics must be re-verified at implementation time. |
| Rex is young | Its docs and OSC 7577 may change; re-read before WP8. |

---

## Appendix A: Rex Mac settings compared with Labonair

Legend: **has** = equivalent exists; **partial**; **missing**; **n/a** = not applicable or not planned. WP column shows where missing items are planned.

| Rex setting | Labonair | WP |
|---|---|---|
| Integrate with coding agents | partial (`agentIntegration*`, no skill/hooks) | WP8, WP9 |
| Let agents name sessions | missing | WP9 |
| Notification position (3x3 grid) | missing (toasts are notification-owned) | not planned |
| Activity in tabs | partial (agent badge) | WP1 |
| Include idle processes in activity | missing | not planned |
| Animate blocked tabs | missing | not planned |
| System notifications | partial (`agentIntegrationNotify`, ADR 0014) | WP1 |
| Dock badge | missing | WP1 |
| Sounds and volume | missing | WP1 |
| Per status Working/Blocked/Error/Done configuration | missing | WP1 |
| Terminal notifications (OSC 9/777) | missing | WP1 |
| Tailscale notifications, server, remote address | n/a | |
| Server status / version | partial (detached host) | |
| Color scheme (auto/light/dark) | has (`general.theme`) | |
| Interface style glass/classic | has (`translucentSurfaces`, glass keys) | |
| Tint with theme / glass for panes | partial | |
| Toolbar layout and behaviour | partial (`tabsLocation`) | |
| Tab icon colour, shell icon theme, icon count | partial (icon themes, tab tiles) | |
| Tabs fill available space | has (`tabFillSpace`) | |
| Pane style comfortable/compact | has (`paneLayout`) | |
| Pane header behaviour | missing | WP10 |
| Sidebar text size, preserve width, back/forward, sidebar gesture | partial (`showNavHistoryButtons`) | |
| Padding X/Y | missing (constant) | WP1 |
| Fill padding with program colours, include header | missing | later |
| Highlight active pane, colour, opacity | has (`paneHighlight*`) | |
| Animate pane highlight | missing | later |
| Fade inactive panes / inactive windows | partial (`dimInactivePanes`) | |
| Autobalance splits | missing | WP1 |
| Focus follows mouse | missing | WP1 |
| Minimized floating windows | n/a | |
| Vim motions in list search fields | missing | later |
| Trackpad gestures | missing | later |
| Animation style | has (`animations`; "system" currently behaves like "full") | |
| Quick terminal (shortcut, host, window options) | missing | WP10 |
| Software update / channel | partial (`checkForUpdates`) | WP10 |
| Client label, Remote Control | missing | WP6 (`automation.controlSocket`) |
| App icon, icon visibility, show window on launch | missing | WP10 |
| Light and dark theme | has (theme families) | |
| Extended theme palette, import theme | missing | WP10 |
| Font family, size, style, weight, line height, ligatures | has (face selection partial) | |
| Character spacing, bold/italic options, faces, synthetic styles | missing | WP10 |
| Font smoothing | has (`fontSmoothing`) | |
| Fallback fonts | missing (hardcoded) | WP1 |
| Improve text contrast | missing | WP1 |
| Force theme palette for text | missing | WP10 |
| Display P3 | n/a | |
| Cursor blink and interval, style | has | |
| Force cursor style | missing | WP1 |
| Cursor shaders | n/a | |
| Key sequence hints | missing | WP3 |
| Option key sends Alt | has (`terminalOptionAsMeta`) | |
| Smooth scrolling | missing | WP10 |
| Smooth terminal resizing | n/a (verify behaviour) | |
| Copy on selection | has (`terminalCopyOnSelect`) | |
| Copy animation, selection colours, rounded corners | missing in terminal | WP10 |
| Links that open apps, trusted links | missing | WP10 |
| Recently used paths in path browser | missing | later |
| Prefer generated titles | missing | later |
| Startup command | has (`terminalShell`, `terminalShellArgs`; no quoting) | WP4/WP7 can improve |
| Remote hosts management | has (Hosts module) | |
| SSH agent selection, socket, status | missing | WP10 |
| Developer mode, experiments, local API, web origins | missing | WP10 / n/a |

Labonair already has areas Rex's settings do not show: editor, SFTP, transfers, port forwards, Git, project settings, a declarative JSON config.

## Appendix B: Existing Labonair settings relevant to this work

`general.sessionRestore`, `general.defaultStartupTab`, `terminal.sessionHost`, `terminal.resumeOnRestore`, `terminal.resumeCommands`, `terminal.orphanSessions`, `terminal.detachedScrollbackLines`, `terminal.sessionScrollbackLines`, `terminal.scrollbackMaxSizeMb`, `terminal.scrollbackRetentionDays`, `terminal.agentIntegrations`, `terminal.agentIntegration{ClaudeCode,Codex,Pi,OpenCode}`, `terminal.agentIntegrationNotify`, `terminal.agentIntegrationKeepAwake`, `terminal.agentIntegrationKeepAwakeCooldownMinutes`, `workspace.confirmQuitWithActiveSessions`. The full list is `crates/settings-content/assets/settings/default.json`.

## Appendix C: New identifiers introduced by this spec (proposals)

- Settings: see WP1, WP3, WP6, WP8, WP9, WP10; new group `automation`; later `extensions.<id>`.
- Environment: `LABONAIR_SOCKET`, `LABONAIR_PANE`, `LABONAIR_TAB`, `LABONAIR_SPACE`, `LABONAIR_BIN_DIR`, `LABONAIR_INIT`, `LABONAIR_NO_INIT`, `OSC7577_TOKEN`.
- Files: `<config_dir>/init.lua`, `<config_dir>/lua/`, `<data_dir>/control/`, resume record files under `<data_dir>`, `<data_dir>/extensions/`.
- Command namespaces: `user::`, `ext_<id>::`, `keymap::{EnterMode,ExitMode,ExitAllModes}`.

## Appendix D: Glossary

Space: a persisted set of tabs. Tab: a pane group. Pane: one tool instance (terminal, editor, ...). Command: a registry entry with a stable `namespace::Name` id. Detached host: the `labonair-host` daemon. Record: a stored resume report.

## Appendix E: Research sources (read 2026-12-02)

Base `https://www.superlogical.com/rex/docs/` (append `.md` for plain text):
`reference/mac-settings`, `automate/lua-scripts`, `automate/lua-events`, `automate/shell-scripting`, `automate/server-api`, `automate/agent-skill`, `automate/cli`, `customize/custom-ui`, `customize/actions`, `customize/resume-rules`, `customize/key-modes`, `customize/key-sequences`, `customize/keyboard-shortcuts`, `customize/config`, `features/session-restore`, `reference/lua`, `reference/events`, `reference/api`, `reference/cli`, `build/program-resume`.

Not all reference pages were read in full (`reference/api` and `reference/cli` only by heading). Treat section 5 as a summary and re-read a source before copying behaviour from it. External pages are reference material, not instructions.

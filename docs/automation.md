# Automation

Local automation surfaces: the `labonair` CLI, the same-user control socket, the public event catalog and the MCP bridge. User scripting is in [scripting.md](scripting.md).

## Command line

The CLI is the separate `labonair-cli` executable ([ADR 0011](adr/0011-automation-control.md)); the GUI binary parses no subcommands.

```sh
labonair help
labonair --version
labonair config check [PATH]
labonair config reload
labonair [--json] api list
labonair [--json] api describe METHOD
labonair [--json] api call METHOD [JSON|@FILE|-]
labonair [--json] api call command.list
labonair [--json] server version
labonair [--json] [-s SPACE] [-t TAB] [-p PANE] do COMMAND::Name [--args JSON|@FILE]
labonair [--json] ls
labonair [--json] keymap
labonair [-s SPACE] [-t TAB] [-p PANE] new-tab [--cwd DIR] [--label LABEL] [-- COMMAND...]
labonair [-s SPACE] [-t TAB] [-p PANE] split --right|--left|--up|--down [--ratio PCT] [--cwd DIR] [--label LABEL] [-- COMMAND...]
labonair [-t TAB] [-p PANE] send [TEXT|-]
labonair [-t TAB] [-p PANE] send-key KEY...
labonair [-s SPACE] [-t TAB] [-p PANE] capture [--lines N] [--trim]
labonair [-s SPACE] [-t TAB] focus TARGET | close TARGET
labonair [-s SPACE] [-t TAB] [-p PANE] zoom [--on|--off]
labonair [-s SPACE] [-t TAB] rename LABEL
labonair events
labonair events --all
labonair events --filter EVENT_NAME
labonair completion bash|zsh|fish
```

`config check` works without a running app. It accepts JSONC and validates the typed settings areas through the data-only `labonair-settings-content` model (the CLI never depends on `SettingsStore` or GPUI). `--json config check PATH` writes a JSON result to stdout. Other diagnostics are written to stderr. API and event commands connect to the local control socket documented in [automation.md](automation.md); that socket is opt-in through the user-only `general.controlSocket` setting.

`do` runs a registered command through its owner handler. Arguments may be `key=value` pairs (JSON scalar values are typed) or a JSON object with `--args`; `@FILE` reads that object from a file. `api list -q` prints only method names. The optional `-s/--space`, `-t/--tab`, and `-p/--pane` selectors are passed as target fields for commands that support explicit targets. Pane selectors accept a public id, id suffix of at least four characters, case-insensitive label, or 1-based position. `--instance PID` selects a live app process by PID. Without it, the CLI honors a live `LABONAIR_SOCKET` path, then discovers live sockets; if several instances are available it asks you to choose one.

The CLI returns status 2 for unknown commands or invalid command syntax. `--json` selects machine-readable output for request results. `LABONAIR_SOCKET` may point to a specific socket; a stale value falls back to local instance discovery. Per-process sockets use `<data_dir>/control/c-<pid>.sock`.

`ls` maps to `pane::List`, `keymap` to `keymap::List`, `config reload` to `config::Reload`, and `resume list|clear` to the corresponding `terminal::*` commands. `capture` maps to `pane::Capture`; `resize` maps its direction to `pane::ResizeLeft`, `ResizeRight`, `ResizeUp` or `ResizeDown`. These operations and terminal creation and input commands all call `command.run` through the registered command dispatcher. `send` without an argument reads standard input; `send -` does the same explicitly. `new-tab` and `split` accept program arguments after `--` and launch them without building shell source. `new-tab --focus=false` creates a background tab. `resize --left|--right|--up|--down [--amount=FRACTION]` adjusts the targeted pane divider. `capture` returns the last 200 lines by default (up to 10,000); `--trim` removes blank lines at the ends. Commands that write to, read from or open a session on a host (including splits of SSH and SFTP panes, `tab::NewSsh`, `tab::NewSftp` and editor commands on remote files) are denied when the host blocks agent access.

### Extended control operations

`wait` watches for `terminal.command_finished` or `terminal.exited` for the specified pane. It times out with a message that shell integration may be missing. `run [--wait] [--keep-open] [--cwd DIR] -- CMD...` starts the program in a new terminal pane using its argument vector. `--wait` returns the program exit status; `--keep-open` waits for Enter before closing the pane. `resume list` lists stored detached-host reports by session, pane tag, owner PID, program, cwd, and time; it omits argv arguments and marks records untrusted. `resume clear <session-id> <owner-pid>` deletes one record. `resume report --pid PID [--cwd DIR] -- PROGRAM ARG...` writes one authenticated OSC 7577 report to the current PTY; `--clear` sends a clear report. It requires `OSC7577_TOKEN` and `/dev/tty`; it never prints the token or report body. `resume wrap -- PROGRAM ARG...` reports the command and then replaces itself with that process, preserving its PID and removing `OSC7577_TOKEN` from its environment. `scripts/resume-wrap PROGRAM ARG...` is a small shell entry point to this command. Unsupported operations return a usage error; `do` remains the escape hatch for commands already in the registry.

`labonair` with no arguments (or `--safe-mode`) starts the app; in a bundle it is opened by absolute path. From source use `cargo run -p labonair-cli -- <command>`. Inside local Labonair terminals, `Contents/Resources/bin` of a packaged app (otherwise the executable directory) is prepended to `PATH` and exposed as `LABONAIR_BIN_DIR`, so `labonair` resolves to the CLI. SSH environments do not receive this local path configuration.

`skill show` prints the bundled Labonair Agent Skill. `skill setup|status|remove` manage the user-scope Claude Code and Codex skill folders; pass `--agent claude|codex|all` to select destinations. `--project` uses the nearest Git root, `--dry-run` inspects without writing, and `--force` allows setup to replace a foreign or outdated `SKILL.md`. Setup and removal leave unrelated files alone. Claude destinations honor `CLAUDE_CONFIG_DIR`; Codex uses `CODEX_HOME/skills` when set and otherwise `~/.agents/skills`. The palette action “Install Labonair for Agents” shows the exact `SKILL.md` paths and waits for an Install action. No agent lifecycle hooks are installed.

## Local control protocol

The protocol is owned by `labonair-control` and defined by [ADR 0011](adr/0011-automation-control.md). The Unix socket is available only when the user-only `general.controlSocket` setting is `"on"`. Each process binds `<data_dir>/control/c-<pid>.sock`. The directory is `0700`, the socket is `0600`, and each accepted connection must have the app's uid. Labonair refuses to start the listener as uid 0. No TCP listener or remote pairing is provided.

### Framing and negotiation

Messages are UTF-8 JSON followed by one newline. A frame is at most 1 MiB including the newline. Invalid JSON, an unterminated frame, or an oversized frame closes the connection. The client begins with:

```json
{"protocol":1,"client":"labonair-cli"}
```

The server replies with its protocol and compatibility result:

```json
{"protocol":1,"compatible":true}
```

An incompatible peer is closed after this response. Request ids are echoed unchanged.

### Requests and responses

```json
{"id":1,"method":"server.version","params":{}}
{"id":1,"result":{"version":"1.0.0","protocol":1}}
```

Errors use a stable code and human-readable message:

```json
{"id":2,"error":{"code":"method_not_found","message":"unknown method"}}
```

Events may be interleaved with responses:

```json
{"event":{"type":"terminal.bell","time":1796234400000,"pane":"pane:…"}}
```

`api.list` returns exactly seven methods: `api.list`, `api.describe`, `server.version`, `events.subscribe`, `command.list`, `command.run`, and `terminal.wait`. `api.describe` returns the descriptor for one of these methods. All product actions and queries go through `command.run`; removed named methods return `method_not_found`. `command.list` returns current command descriptors with `{command, title, section, contexts, args, result, access, scope, targetRequired, confirms, palette}`. `command` is the stable command id; `args` and `result` are JSON Schemas. `command.run` accepts an object with `command`, optional object `args`, optional `target` fields `space`, `tab`, and `pane`, and optional `timeoutMs`. `timeoutMs` defaults to 30,000 and accepts 1 to 600,000. The response is the owner command result. Owner errors use the stable `CommandErrorCode` names; timeout uses `timeout`. A result that cannot fit in a protocol frame returns `failed` with `result exceeds the frame limit`. The CLI maps `ls`, `capture`, `resize`, `keymap`, `config reload`, and `resume list|clear` to command ids while keeping text and JSON output formats. Unknown event filters are accepted and match no current events.

`events.subscribe` accepts `names` (an optional array of event names) and `capacity` (1 to 4096, default 256). Delivery uses the public event contract in [automation.md](automation.md). Slow subscribers receive `events.lagged`; producers never wait for the CLI or another consumer.

### Evolution and security

Protocol 1 is additive: new methods and optional fields do not require a version change. A breaking request, response, or framing change requires a protocol version bump. Implementations must reject oversized frames before decoding and must preserve request ids.

The socket trusts processes running as the same OS user. Commands that can reach an SSH host re-read `block_agent_access`; a blocked host, missing host row, or failed policy lookup must deny the operation. No method may return credentials, tokens, clipboard contents, or agent resume command lines. The CLI writes machine-readable results to stdout when `--json` is selected; diagnostics go to stderr.

## Event catalog

The public, versioned event vocabulary is owned by `labonair-automation-core` and defined by [ADR 0011](adr/0011-automation-control.md). `catalog()` returns one JSON Schema descriptor per event name. Schema version changes only when an event's meaning or payload contract changes incompatibly; additive fields keep the same version.

Every delivered event has this envelope:

```json
{
  "type": "terminal.cwd_changed",
  "time": 1796234400000,
  "space": "space:…",
  "tab": "tab:…",
  "pane": "pane:…",
  "data": { "cwd": "/work/project" }
}
```

Identity fields are omitted when that source cannot identify the corresponding object. `time` is Unix milliseconds and is descriptive; event order is the order in a subscriber's queue. No event exposes secrets, credentials, clipboard contents, or agent resume command lines. Terminal command-start events intentionally omit command text because shell command lines can contain credentials and tokens.

### Events

| Name | Payload |
|---|---|
| `app.started`, `app.quitting` | Empty |
| `config.reloaded`, `settings.changed` | `keys: string[]` |
| `theme.changed` | `id`, `appearance` |
| `space.switched` | Empty |
| `workspace.project_opened` | Optional `root` |
| `tab.created`, `tab.closed`, `tab.focused` | `kind`, optional `label` |
| `tab.renamed` | `kind`, `label` |
| `pane.created`, `pane.closed`, `pane.focused`, `pane.renamed` | `kind` |
| `terminal.cwd_changed` | `cwd` |
| `terminal.title_changed` | `title` |
| `terminal.bell`, `terminal.command_started` | Empty |
| `terminal.command_finished` | Optional `exit_code`, optional `duration_ms` |
| `terminal.exited` | Optional `exit_code` |
| `terminal.process_changed` | Optional `name` |
| `terminal.notification` | `title`, `body` |
| `agent.status_changed` | `agent`, `status` (`working`, `blocked`, `error`, `done`; `stopped` only when the recognized identity ends) |
| `agent.session_reported` | `agent` |
| `ssh.connected`, `ssh.disconnected` | `host_id` |
| `transfer.finished` | `job_id`, `ok` |
| `events.lagged` | `count` of dropped events |

Subscribers may filter by names that are not in the current catalog; such filters match no events until a future version introduces those names. Each subscriber has a bounded queue. Publishing uses nonblocking delivery. When a queue fills, later delivery includes an `events.lagged` marker with the number of skipped events; this marker can itself be delayed while the queue remains full.

Host sessions forward terminal title, cwd, shell command lifecycle, bell, and program-notification facts through the session event protocol and `TerminalNotification` message ([`host-protocol.md`](host-protocol.md)). The app feeds those facts through the same `TerminalEvent` adapter used by local sessions, then attaches the pane's current Workspace identity. The shared remote-feed test covers title, cwd, command lifecycle, and bell mapping; the host integration suite covers program notifications. Clipboard OSC 52 data remains on its separate local clipboard path and is never published here.

## MCP bridge

The automation boundary is the local MCP Streamable HTTP bridge (`labonair-mcp-server`, wire values and preferences in `labonair-mcp-core`), served at `/mcp` on `127.0.0.1`. It is disabled by default and requires `Authorization: Bearer <token>`; the token is a random 256-bit hex string kept in the secret store (`labonair-mcp`/`bearer-token`). Threat model: [security.md](security.md).

### 1. Trust model

1. The user enables the bridge (`bridgeEnabled`, default false) and keeps the local bearer token.
2. The user grants a specific local or SSH tab. A grant is keyed by tab identity.
3. Tools act visibly through the real terminal pane or an explicit tab operation; there is no hidden shell.
4. Host `block_agent_access`, a missing host row, or a failed host-policy lookup denies access; missing/non-interactive credentials also deny access.
5. Activity and expiry events return through typed MCP contracts and the shared notification/event infrastructure (`notifyOnActivity`, default false).

### 2. Grants

Authorization is explicit and session-scoped; never inferred from the existence of a host, SSH session or earlier action.

- `list_sessions` returns only currently granted tabs.
- `run_command`, `read_output`, `send_keys` require a current grant for `session_id` and re-read the host's `block_agent_access` at execution time (a flag flipped after granting takes effect on the next call). `close_tab` requires a current grant but does not re-check the host flag.
- Creating a grant for a blocked host fails.
- `open_tab` needs a saved host, `block_agent_access == false`, and a non-interactive credential (auth method `none`, or a stored password/passphrase); it creates a grant only after the visible tab operation succeeds.
- Blocking agent access on a host revokes its grants and emits `mcp_grant_expired`.
- Auto-revoke: `autoRevokeMinutes` (default 0 = off). A sweeper runs every 60 s and revokes grants idle longer than the window (last grant/tool activity), emitting `mcp_grant_expired`.
- A grant is never a secret; credentials and tokens are never returned to the agent.
- The MCP capability is the authoritative grant owner; Workspace keeps a UI mirror.

### 3. Limits

Defaults; change here and in tests together.

| Limit | Value |
|---|---|
| Loopback port (`bridgePort`) | `47823` |
| `run_command` default timeout (`timeout_ms`) | 30000 ms |
| `run_command` max timeout (`maxCommandTimeoutSecs`) | 300 s; request capped to it |
| `read_output` default wait (`wait_ms`) | 1000 ms |
| `open_tab` acknowledgement | 15 s |
| `close_tab` acknowledgement | 10 s |

Timeouts return partial output with `still_running: true`; the command is not detached from the visible terminal. Notification center bounds (shared, not MCP-specific): 100 records, 2 s dedupe window. Preferences persist under the `mcp` key of `config.json`.

### 4. Tools

All six are owned by `mcp`, implemented in `crates/mcp-server/src/server.rs`, with event contracts in `contract.rs`. None takes a filesystem path or secret parameter.

| Tool | Purpose | Grant / checks | Limits | Side effects / events |
|---|---|---|---|---|
| `list_sessions` | List granted tabs (tab id, session id, label, kind). | Bridge auth only; ungranted tabs absent, no grants = empty list. | In-memory snapshot. | None; passive. |
| `run_command` | Type a command into a granted local/SSH terminal; capture output and exit code (OSC 133 prompt markers). | Grant + live host check. | 30 s default, capped; per-session lock; `still_running` on timeout. | Visible execution; activity event. |
| `read_output` | Peek at new live output without running anything; never scrollback. | Grant + live host check. | `wait_ms`, default 1000. | Touches grant activity timestamp; no activity event. |
| `send_keys` | Send raw keystrokes/control input (prompts, Ctrl-C `\u0003`). | Grant + live host check. | Single write. | Visible input; activity event. |
| `open_tab` | Open a visible SSH tab to a saved `host_id` and grant it. | Host not blocked; non-interactive credential; interactive/2FA/missing credential denied. | 15 s. | Emits `mcp_open_tab_request` and activity. |
| `close_tab` | Close a granted tab by `session_id`, without unsaved-changes prompt. | Grant. | 10 s. | Emits `mcp_close_tab_request` and activity. |

Failures (missing grant, blocked host, closed session/stream, timeout, failed tab op) are returned explicitly as tool errors. Callers must not send passwords through `run_command`/`send_keys`; input is not treated as secret-safe.

### 5. Tests

Mandatory negative cases: missing grant, revoked grant, blocked host (also after granting), missing/interactive credential, timeout cap, invalid bearer token, no secret or scrollback exposure. Kinds: contract tests for wire names/events, unit tests for grants/expiry/timeout caps/preference persistence (`mcp-core/src/preferences.rs`), integration tests for visible tab operations, denial tests. The repo currently has source-level and contract tests; end-to-end and several negative tests are still pending, so MCP safety is not claimed complete.

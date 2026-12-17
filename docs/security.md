# Security model

This document records current trust boundaries, controls, and known gaps in the repository. It is not a claim that Labonair is a sandbox or has undergone an independent security audit. MCP tool names and limits are documented in [automation.md](automation.md).

## Scope and trust boundaries

Sensitive assets include stored credentials and API keys, private-key material and paths, the MCP bearer token, host and session metadata, local files, terminal input and output, and remote sessions and transfers.

## User scripting

User `init.lua` is trusted code. Luau runs on a dedicated thread with the safe library set, a bounded memory allocation, and VM interruption for execution budgets. `require` is restricted to canonical paths under the user config directory. Project files are never executed. Loads have a two-second interruptible budget, actions 30 seconds, and event/timer callbacks five seconds. Event delivery uses a bounded queue and drops events under pressure. Callback errors are logged without including serialized event payloads, and a callback is disabled after three failures and one deduplicated failure Notification is published with an open-file action. `lab.exec` uses argv-only process launch with a 25-second maximum, bounded output, and cancellation on callback timeout. `lab.fs` permits explicit canonical paths for trusted-user reads, writes, existence checks, and directory listing with size/count limits. `lab.invoke` runs through `labonair_commands::dispatch` as `Actor::Automation`, which validates the target and applies the SSH `block_agent_access` check. Extension code is out of scope. This is containment against runaway scripts, not a security sandbox for hostile user code.

| Component | Trust boundary |
|---|---|
| User | Chooses hosts and actions, and grants or revokes access to individual terminal tabs. |
| Labonair app | Trusted local process that owns UI state and composes capability services. |
| MCP client or agent | Untrusted until authenticated and explicitly granted a tab. |
| MCP bridge | Local Streamable HTTP adapter; bearer token and tab grants gate access. It is not a sandbox. |
| Session host | Local daemon reached through a Unix socket; same-OS-user boundary. |
| SSH/SFTP server | External system reached through the saved-host and transport contracts. |
| Secret stores | Sensitive sources; values should be read only by the authentication path that needs them. |

Security ownership follows the capability boundaries: `labonair-mcp-core` owns MCP contracts and preferences, `labonair-mcp-server` owns the HTTP server and grants, and `labonair-shell` composes terminal and SSH access. `labonair-hosts` owns host policy; `labonair-credentials` owns credential metadata; `labonair-secrets` owns local secret values; SSH and SFTP modules own their transports. See the [capability matrix](modules.md).

Processes running as the same OS user can generally access the app data directory and should be treated as within the trusted local boundary. Local and remote terminal grants carry the authority of the corresponding shell account.

## MCP bridge

The bridge is disabled by default. When enabled, it listens on `127.0.0.1` (default port `47823`) and requires an `Authorization: Bearer …` header on every request. A random 256-bit token is generated on first enable and stored through `labonair-secrets`, outside SQLite. The listener does not expose a remote network endpoint or provide TLS; a local client that obtains the token can use the bridge.

Access is granted per terminal tab. The bridge supports listing granted sessions, sending commands and raw keystrokes, reading new live output, opening a visible SSH tab to a saved host, and closing a granted tab. `run_command` and `send_keys` write to the real visible PTY. A grant does not ask for confirmation before each command. `close_tab` closes the granted tab without an unsaved-changes prompt. `run_command` and `read_output` return terminal output, so a command can expose data readable by that shell. Do not send passwords, API keys, or other secrets through commands or keystrokes.

For SSH tabs, grants and `open_tab` reject hosts with `block_agent_access` enabled. `open_tab` also requires a saved host and non-interactive stored authentication. The host policy is re-read before `run_command`, `read_output`, and `send_keys`; `close_tab` checks the grant but does not re-read the host flag. A missing host row, poisoned database lock, or failed query denies SSH access. Blocking access revokes existing grants. Disabling the bridge stops the listener and clears grants. Automatic revocation is optional and defaults to off (`autoRevokeMinutes = 0`).

**Sensitive activity data:** MCP action events include the command text or raw keystroke data in their `detail` field. The bridge does not provide a secret-safe channel for shell input or output. Consumers must not persist or display these values as though they were redacted.

See [automation.md](automation.md) for tool behavior and limits. The current source includes preference and OSC 133 parser tests, but no MCP server-level tests were found for bearer authentication, grants, host-policy rechecks, or terminal-action integration.

## Program notifications

Any program in a terminal, including one on a remote SSH server or text merely printed by `cat`, can raise a notification through OSC 9 or OSC 777. Treat the text as untrusted. Control and bidirectional-formatting characters are removed, length and rate (3 per session in 10 s) are bounded, titles are prefixed as terminal messages, the only action focuses the originating pane, and the text is not logged. `workspace.notifications.terminalPrograms = false` turns presentation off; the key is user scope, so a project cannot re-enable it. Rate limits are per session, so many sessions can still add up (the registry retains at most 100 entries).

## Automation event consumers

The public event vocabulary and bounded subscriber queues are owned by `labonair-automation-core` ([ADR 0011](adr/0011-automation-control.md)). Event payloads use an allow-listed typed contract; clipboard contents, credentials, secret values, and agent resume command lines are not event fields. Event consumers can be slow or disconnected: producers use nonblocking publication and bounded queues, and dropped events are reported with `events.lagged`. Any future control-socket or Lua consumer must preserve these payload restrictions and cannot turn an event subscription into a method for reading another pane's resume command.

**Command dispatcher ([ADR 0005](adr/0005-commands.md)).** Control socket, CLI and Lua calls run as `Actor::Automation`. The dispatcher loads a fresh `HostAccess` snapshot for every such call and denies it when the snapshot cannot be read, a host row is missing or `block_agent_access` is set, for every SSH host affected by the resolved target and its declared `HostReach`, and every `HostId`/`HostIds` argument; it resolves the target and reach again before the handler and refuses any newly reached host. List commands omit `cwd`, `processTitle` and host ids for blocked or unknown hosts. Target-resolution errors do not reveal hidden terminal process titles or working-directory names. No command accepts or returns passwords, passphrases, tokens or other credentials, and `block_agent_access`, `general.controlSocket` and the MCP settings and grants have no command. `confirmation_required` and `force` protect against accidents only; the trust boundary stays the same OS user (ADR 0011). MCP grants stay in the MCP bridge.

OSC 7577 tokens are generated per local PTY and appear only in its initial process environment. They are never serialized, logged, recorded, or forwarded to SSH. Authenticated session-host reports are stored as owner-only files using atomic replacement; accepted command arguments travel only through the dedicated local host control message, never through `SessionEvent`, `BusEvent`, or the public automation catalog. Resume launch remains deferred under [ADR 0013](adr/0013-program-resume-reports.md); the trust evaluator is not execution authorization.

`resume.list` intentionally returns only program, cwd, owner PID, and time. The lower-level host report request is scoped to one local session; the CLI omits arguments by default. `resume.clear` removes one owner record. `resume report` validates its argument vector with the terminal-core parser and writes only the signed OSC sequence to `/dev/tty`; it does not print the token or report. `resume wrap` uses `exec` to preserve the reported PID and removes `OSC7577_TOKEN` from the target environment. The trust evaluator is conservative and has not been connected to restore, so stored reports are not executable yet.

The agent-skill installer writes only `SKILL.md` beneath Claude Code or Codex skill directories. It refuses target symlinks, preserves foreign content unless `--force` is explicit, and removes only an exact generated file. The palette path displays the file locations and requires an explicit Notifications action before writing.

## Credentials and local data

SSH credential metadata and host records are stored separately from secret values. `labonair-secrets` stores passwords, passphrases, and the MCP token in the app data directory:

- By default, values are written to `secrets.json` as plain JSON. On Unix, files written by the store use mode `0600`.
- Optional at-rest encryption writes `secrets.enc` using AES-256-GCM. The app generates `enc_key.bin` and stores it alongside the data; on Unix the key file also uses mode `0600`. There is no master password or separate user-held encryption key.
- The encrypted file and its app-managed key share the same data directory. This is not an independent key-management boundary and does not protect against a compromised same-user account or a copied data directory containing both files.
- The session host receives only the secrets needed for a connection and keeps them in memory. Its secret entries redact values from debug output.
- AI provider API keys use the OS keychain through the `keyring` crate in `labonair-ai`. That crate's user-facing AI frontend is currently parked.
- Local and hosted terminal scrollback may be persisted as compressed ANSI text under the app data directory. Compression is not encryption, and output is not automatically scrubbed for secrets.

Treat the app data directory and terminal output as sensitive. Never commit secrets or include them in logs, notifications, fixtures, documentation, or screenshots. Synthetic values belong in tests.

## Update integrity

The macOS updater verifies downloaded artifacts against a compiled-in minisign public key before applying them. Missing or invalid keys and signatures fail closed; a failed bundle swap attempts to restore the previous app. The corresponding private signing key and password belong in release CI secrets and must never be committed. macOS code signing and notarization are optional packaging steps, so a release can be unsigned when those credentials are not configured. The updater is macOS-only.

## AI tool guards

The AI backend has path and command guards in [AI tool security](../crates/ai/src/tools/security.rs), but the AI frontend is parked and the backend is not currently wired into the app shell. These checks do not apply to MCP tools.

The path checks reject a set of secret-like names and directories. Resolved-path variants canonicalize paths that exist; if a target cannot be canonicalized, only the literal path is checked. The checks are defense-in-depth, not a filesystem sandbox.

`check_destructive_command` returns warning labels for patterns such as recursive deletion, SQL drops, hard Git resets, force pushes, and `chmod 777`; it does not itself block them. The separate `check_shell_command` uses string heuristics to reject a smaller set of commands, including recursive deletion of the filesystem root, disk-formatting commands, writes to block devices, and commands referencing guarded secret paths. It is not a shell parser and can be bypassed by shell syntax. Mutating AI tools are designed to require user approval if that frontend is restored.

## Session host and remote access

The session host keeps its files in `<data dir>/host/`, a directory created as `0700` and tightened to `0700` if broader; the daemon also refuses a directory owned by another user (`ensure_private_dir` in `crates/terminal-host/src/server.rs`). The Unix-domain socket `host.sock` is `0600` and the daemon checks the peer UID; `host.lock` is `0600`. `host.log` is opened without an explicit mode, so it gets the umask default (typically `0644`) inside that `0700` directory. The same private-directory helper, `labonair_util::fs::create_private_dir_all` ([ADR 0001](adr/0001-modular-product-architecture.md)), creates `scrollback/` (on the first save; scrollback files are `0600`, compressed but not encrypted, see above), `keys/` (generated SSH private keys, `0600`, `crates/credentials/src/lib.rs`) and the Workspace store's `workspace/` directory (`workspace.db` is `0600`; a broader existing directory is repaired only when this user owns it). `workspace/active-tab-*` files are written without a mode and get the umask default. The data directory itself and the files directly in it (`labonair.db`, `window.json`, `onboarding.json`) are not restricted: `paths::data_dir()` creates it with `create_dir_all`. The same holds for the config directory (`paths::config_dir()`, which also holds `command-palette-recent.json`). It does not accept TCP connections or support remote pairing. These controls protect the local IPC boundary between processes running as different OS users; they do not isolate processes running as the same user.

Workspace leases fence stale writes between app instances. They do not provide a confidentiality boundary between those instances or between applications under the same user account. The host can persist terminal scrollback for session recovery, as described above.

SSH host-key prompts and transfer conflict decisions are tied to the owning connection. Current protocol code checks the prompt owner and rejects a mismatched request ID; transfer resolution requires a request ID. A resolved prompt is removed, and disconnecting its owner clears or rejects pending decisions. Remote safety still depends on explicit user trust decisions and correctly scoped host configuration.

## Port forwards and jump routes

- Binding a forward to a non-loopback address (public bind) requires explicit confirmation while `forwardsConfirmPublicBind` is on (default).
- Forward creation is not exposed to AI tools or the MCP bridge; `block_agent_access` hosts are unaffected.
- Prompt answers (passwords, passphrases, host-key trust) and stored hop secrets are never logged and never stored in `ForwardInfo`, forward JSON or the daemon cache. Prompts expire after 300 s.
- The in-process e2e test `crates/ssh-transport/tests/forwards_e2e.rs` redirects `HOME` to a temp directory and never touches the real `~/.ssh`.

## Host-key fingerprints

Trust prompts show the OpenSSH `SHA256:<base64>` fingerprint first and the `MD5:` hex-colon string second.
Only the MD5 string is used for trust and known-hosts comparison; `sha256` is an optional field on prompt payloads.

## Project trust

There is no general Workspace Trust or Restricted Mode today. Project settings are treated as untrusted input in [project settings parser](../crates/settings/src/project.rs), but there is no typed trust gate covering all project-controlled settings, language services, Git, agent tools, and other integrations. Opening a repository does not sandbox its files or tools.

## Security-sensitive changes

Changes to MCP authorization, secret handling, remote authentication, session-host IPC, or project trust should update this document and include both allowed and denied cases at the owning contract boundary. In particular, MCP server authentication and grant-policy integration tests remain an open gap.

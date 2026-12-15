# ADR 0011: Automation events, control socket and CLI

## Status

Accepted

## Context

Automation needs one stable event vocabulary and a same-user control surface that fails closed and never bypasses owner commands.

## Decision

1. `labonair-control` owns the Unix-socket transport, the bounded newline-delimited JSON protocol, method descriptors and client/server framing. Product state stays behind commands: the protocol names only `api.list`, `api.describe`, `server.version`, `events.subscribe`, `command.list`, `command.run` and `terminal.wait`; every other action or query is a command run through `command.run` (ADR 0005). `command.run` takes an optional `timeoutMs` (default 30000, 1 to 600000); on expiry the caller gets `timeout` and the started action continues.
2. `labonair-cli` owns argument parsing and text/JSON presentation. It is the separate `labonair-cli` executable (this ADR); the GUI binary does not parse CLI subcommands.
3. The listener is gated by the user-only setting `general.controlSocket` (`"off"` | `"on"`, default `"off"`), shown on the Sessions & Host page. Project settings cannot enable it.
4. Each process binds `<data_dir>/control/c-<pid>.sock`: directory mode `0700`, socket mode `0600`. Every accepted connection is verified by peer uid; the listener refuses to start as root. A path over the platform limit fails startup; there is no TCP or public fallback.
5. The CLI picks the socket from `LABONAIR_SOCKET` when it connects, else from `--instance PID`, else it probes `control/` and uses the sole live instance (several live instances: the caller must choose a PID). Stale paths are ignored; a path that accepts a connection is never unlinked.
6. Protocol 1: a hello, then request/response/event JSON lines. A frame is at most 1 MiB; malformed or oversized input is rejected; request ids are preserved; evolution is additive. Wire details live in `../automation.md`.
7. The socket trusts processes of the same OS user ([security.md](../security.md)). Every call enters the command dispatcher as `Actor::Automation`. The dispatcher resolves the target, then requires every SSH host behind it and every host argument to be known and not `block_agent_access`; a read error, a missing host row or a blocked value is `denied` (ADR 0005). `terminal.wait` applies the same check. MCP SSH checks use the same fail-closed lookup.

8. `labonair-automation-core` is the UI-free owner of the public event contract: versioned descriptors, JSON-compatible payload validation, a common envelope (`type`, timestamp, optional Space/Tab/Pane ids) and a bounded asynchronous subscriber fanout.
9. Owner adapters publish only the catalog's typed vocabulary. Unknown subscription names are kept as filters and match no events.
10. Producers never wait for consumers. Each subscriber has a bounded queue; overflow is counted and reported as `events.lagged { count }` before later events.
11. The catalog forbids secrets, credentials, resume command lines and clipboard payloads. Terminal command text appears only where a schema declares it, as untrusted display data.
12. Host-side terminal facts reach the catalog as typed event records mapped to the public names by the app-side adapter.

13. `labonair-cli` has a binary target `labonair-cli` that links no UI crate. With no arguments (or only `--safe-mode`) it starts the app; otherwise it runs the control commands.
14. The GUI executable parses no CLI subcommands and does not depend on `labonair-cli`.
15. The CLI finds the app from its own location: the enclosing `*.app` bundle, started by absolute bundle path with `/usr/bin/open` (never by display name, because the legacy Tauri app shares it), or, unbundled, the `labonair` executable in the same directory.
16. The bundle contains `Contents/MacOS/labonair-cli` and the link `Contents/Resources/bin/labonair -> ../../MacOS/labonair-cli`. Local terminals put `Contents/Resources/bin` on `PATH` and set `LABONAIR_BIN_DIR` when it exists.
17. **PATH install.** `labonair-cli` plans and creates a symlink to the bundled `labonair-cli` (the sibling of the running app executable) in an existing directory on `PATH` that is owned by the current user and writable. It exists only when the app runs from the packaged bundle, and never edits shell startup files or `PATH`.
18. The CLI contributes one palette command (`cli::InstallLabonairInPath`). The shell shows a retained Notifications entry naming source and link; its Install action is the confirmation, dismissing changes nothing. On activation the plan is revalidated and the symlink is created atomically. An existing destination is never replaced; a link already pointing at the executable is reported as installed.

## Consequences

- Several app processes can expose independent sockets in one data directory.
- CLI subcommands run without a window or data migration.
- Socket mode, peer identity, root refusal, frame limits, disabled behavior, unknown or ambiguous targets and blocked SSH hosts need negative tests.
- Peer-credential APIs and socket path limits differ per platform and must be validated on each.
- Consumers depend on this contract, never on `labonair-events` or feature-private event enums.
- The composition root wires owner adapters and invents no feature semantics.
- Payload schemas are compatibility contracts: adding fields is compatible; renaming or changing meaning needs a descriptor version change.
- CLI start-up does not pay for GUI initialization.
- Use `cargo run -p labonair-cli -- <subcommand>`, not `cargo run -p labonair`.
- Privileged installation into system directories is not supported.

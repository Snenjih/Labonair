# 0043 — Program resume protocol and ownership

## Status

Superseded by 0044 for implementation scope; retained as the target security design.

## Context

Labonair has legacy resume suggestions inferred from process names and window titles. That can guess commands the user did not request and cannot reliably distinguish a resumable program state from an arbitrary foreground process. The official OSC 7577 Program Resume Protocol revision 0.5 provides an authenticated, shell-emitted report format. Its current specification was re-read on 2026-12-02 at [Program Resume Protocol](https://www.superlogical.com/rex/docs/build/program-resume).

The protocol carries arguments and a cwd, which are sensitive and must not enter workspace snapshots, terminal recordings, logs, SSH environments, or public event payloads. Both app-hosted and detached local PTYs need identical token ownership and parsing behavior. The user must remain in control of which programs may be resumed.

## Decision

- `labonair-terminal-core` owns the GPUI-free OSC 7577 parser, protocol validation, SHA-256 token authentication, and typed report values. The parser verifies the exact-byte MAC and timestamp before decoding other fields, enforces the protocol's required fields, limits, and exclusive `argv`/`clear` forms, and distinguishes ignorable unauthenticated/truncated reports from authenticated malformed reports that invalidate the session's reports.
- Each local PTY owner generates a fresh unpredictable token before starting the first shell process, injects it only into that PTY's environment, and retains it only for that PTY lifetime. SSH sessions do not receive a local token. The token is never serialized, logged, recorded, or sent to clients.
- `labonair-terminal-host` owns report lifecycle for detached local PTYs and stores reports in private per-session files under the application data directory. Files use owner-only permissions and atomic replacement. Workspace persistence stores only stable pane/session references and user choices, never report arguments or tokens. Session exit, owner mismatch, PID reuse, and authenticated malformed input invalidate the report as specified by the protocol.
- For app-hosted PTYs, the terminal session owner applies the same parser and private record lifecycle. The two hosting modes expose the same typed report contract to Workspace.
- Resume launch requires an explicit user trust rule and confirmation of the escaped argv/cwd. The launch uses an argument vector directly, validates the executable and cwd at use time, and never invokes a shell with a reconstructed command string. User rules are the authority; reports alone never trigger execution.
- Existing process-name/title inference is retired from automatic restore. Legacy settings remain readable for migration but do not grant trust or execute commands. `terminal.resumeOnRestore` gates offering trusted reports.
- The CLI may inspect and clear records through the existing control contract, but output is explicit and report contents are omitted by default. Tokens are never part of the CLI or control protocol.
- Agent-specific reporting hooks are deferred until their official contracts can be verified; no project-provided scripts or unverified integrations are introduced.

## Consequences

- Resume reports are authenticated but still untrusted input. Trust rules and user confirmation remain mandatory.
- Private report storage requires owner-only permissions, symlink-safe path handling, atomic updates, and cleanup when the PTY owner exits or is replaced.
- The terminal and host protocol gain typed report fields/events; existing clients remain compatible through additive optional fields and messages.
- macOS PTY lifecycle and native confirmation UI require verification on macOS; headless Linux checks cannot establish those behaviors.
- The implementation targets OSC 7577 revision 0.5 as verified on 2026-12-02. A protocol change requires reviewing this ADR and its test vectors.

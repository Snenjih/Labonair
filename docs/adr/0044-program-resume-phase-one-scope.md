# 0044 — Program resume phase-one scope

## Status

Accepted

## Context

ADR 0043 defines the intended end state for OSC 7577 program resume, including
durable report ownership for app-hosted PTYs and a trusted restore launch path.
The current implementation establishes the parser, per-PTY token ownership,
detached-host storage, typed trust settings, and detached-host inspection. Two
runtime boundaries remain absent:

- App-hosted sessions are the default, but they do not write workspace
  snapshots. A crash therefore leaves no stable pane/session identity to
  associate with an app-hosted report on the next launch. Correct persistence
  needs an app-host lifecycle, private record index, and owner-exit/PID-reuse
  cleanup path.
- Workspace restore currently starts an interactive shell and accepts startup
  input as shell text. It has no post-start data-only argv launch contract or
  native confirmation surface for escaped sensitive arguments. Reconstructing
  report argv as shell source would violate ADR 0043's security requirement.

The current official Claude Code hooks reference also states that command hooks
have no controlling terminal and cannot open `/dev/tty`; its `terminalSequence`
output is limited to OSC 0/1/2/9/99/777. The existing CLI report path therefore
cannot be used directly from a Claude `SessionStart` hook.

## Decision

- Supersede ADR 0043's app-hosted durable-record and restore-launch commitments
  for this implementation phase. Keep its OSC 7577 parser rules, per-local-PTY
  token boundary, detached-host record storage, public-event exclusions, and
  legacy suggestion restrictions in force.
- Detached-host records remain inspectable and clearable while their pane's
  session is active. Listing all persisted records after a host session stops,
  native record management, and app-hosted durable record lifecycle are deferred
  until the owner/index model is defined.
- The typed trust evaluator remains a pure decision function. It must not be
  treated as launch authorization until restore has a data-only argv execution
  contract, owner identity validation, and an escaped confirmation UI.
- `labonair resume wrap` is the supported generic reporter wrapper: it reports
  argv/cwd, replaces itself with the target process so PID identity is stable,
  and removes `OSC7577_TOKEN` before the target starts.
- Agent hooks that cannot emit OSC 7577 directly remain deferred until a
  token-safe local report API is defined. Do not write unverified agent
  configuration or project scripts.

## Consequences

- The shipped implementation does not execute stored reports during restore.
  Legacy process-name resume suggestions remain confirmation-only.
- App-hosted terminal processes and their reports do not survive an app crash;
  app-hosted workspace snapshots and scrollback are not persisted by the
  default `sessionHost = "app"` mode.
- WP8's protocol, trust evaluator, wrapper, detached CLI inspection, and restore
  matrix can be delivered independently. The secure restore workflow remains
  deferred until the runtime contracts above exist.
- ADR 0043 remains the target security design for a future phase, except where
  this record explicitly defers implementation.

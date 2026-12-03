# ADR 0047: User Script Host Bridge

## Status

Accepted; remaining UI, dynamic status, function-binding, and layout APIs superseded by ADR 0048

## Context

ADR 0038 establishes the isolated Luau worker and says application calls must
cross typed request/reply messages. The current runtime implements settings,
string bindings, actions, catalog events, and timers, but it does not yet expose
the app-call portion of the power-user specification. In particular,
`lab.invoke`, terminal/workspace handles, process and filesystem helpers, UI
prompts, and function-valued bindings are not implemented. Script actions are
queued to the worker and return before their callback result is known.

Calling GPUI or feature state directly from the Luau thread would violate the
workspace's ownership and foreground-thread rules. The owner is unavailable, so
the proposed D2–D8 defaults and the specification's typed API surface apply.

## Decision

- Add a bounded, typed host-call channel owned by `labonair-scripting`. A host
  call has a request id, operation, JSON-compatible arguments, callback origin,
  and a one-shot reply. The worker may wait for a reply only on its own thread;
  the GPUI foreground never blocks waiting for Lua.
- The app composition layer routes each request to the owning capability
  contract. The scripting crate has no dependency on Workspace, Terminal,
  Settings UI, or `labonair-shell`; requests carry stable public IDs and data,
  never entity handles or GPUI objects.
- `lab.invoke` resolves a registered command and invokes it with typed
  arguments, explicit target, and `lua` origin. Existing owner validation,
  authorization, and result/error codes remain authoritative. A target supplied
  by a script must not change focus unless the invoked command explicitly asks
  for it.
- Workspace and terminal operations route through owner adapters using
  explicit space/tab/pane identifiers. SSH host access policy is rechecked by
  the owner before terminal input, output capture, or process execution.
- Trusted user `init.lua` gains the explicit `lab.exec` and `lab.fs` APIs from
  the specification. `lab.exec` accepts argv only, never shell source, and
  enforces runtime and output limits; `lab.fs` performs bounded operations on
  explicit paths and does not expose raw file handles, native modules, or
  unrestricted standard libraries. This supersedes ADR 0038's blanket default
  omission of process and filesystem APIs for user scripts. Extension scripts
  remain out of scope and must not reuse this trust model.
- `lab.ui.input` and `lab.ui.pick` requests are handled by existing UI owners
  and UI-kit controls. The Luau worker can await a reply but never constructs
  UI or touches a window.
- Host calls are bounded by the active callback's existing time budget. A
  pending request is atomically cancelled before dispatch when its callback
  times out. Once an owner operation has started, that owner must keep it
  bounded and must implement cancellation for long-running work such as child
  processes or UI prompts. Request queues, payloads, result sizes, process
  duration, and captured output have explicit limits enforced by host adapters.
- Function-valued key bindings execute on the worker with a bounded callback
  and return the documented pass-through decision to the keymap owner through
  a request/reply contract. The foreground event handler remains nonblocking.
- Repeated callback failures disable that callback and publish one deduplicated
  Notifications item with the script path and an open-file action.

## Consequences

- The bridge and each host operation need focused tests for queue saturation,
  timeout/cancellation, target validation, permission checks, and result
  propagation. Each owner exposes only its minimal typed adapter.
- User scripts remain trusted code. The explicit `lab.exec` and `lab.fs`
  methods increase what trusted configuration can do; their argv, path, time,
  and output constraints are part of the public security contract.
- No script can bypass the command registry or SSH `block_agent_access`
  checks, and no secret-bearing resume argv or token is returned to scripts.
- Native prompt presentation and key-event pass-through require headless logic
  tests plus later native UI verification.

# ADR 0048: Defer Lua UI and Dynamic Contribution APIs

## Status

Accepted

## Context

ADR 0047 established a bounded host bridge for user scripting. The current
bridge now routes registered commands, bounded process execution, filesystem
operations, pane handles, tab handles, Space listing, and notifications through
their owners. The remaining proposed APIs are UI prompts, function-valued
key bindings, dynamic status items, and layout construction.

The existing keymap dispatcher makes its propagation decision during the
synchronous GPUI event callback in crates/keymap-ui/src/modes.rs. It cannot
wait for a Lua result without blocking the foreground, and it has no deferred
pass-through contract. UI prompts likewise have no script request id,
cancellation, or modal-owner reply contract. The status-item registry requires
static string ids and the status bar builds its item set once; it has no
dynamic registration leases or reload cleanup. Layout and Space operations
also need an explicit owner contract for stable handles and transactional
construction.

Adding these APIs directly to the script worker would bypass the owners and
leave foreground events, reload cleanup, or prompt cancellation ambiguous.

## Decision

- Defer lab.ui.input and lab.ui.pick until the overlay owner exposes a
  cancellable request/reply contract that can be used from a Lua callback
  without blocking GPUI.
- Defer function-valued key bindings until keymap dispatch can asynchronously
  await worker results and preserve the specified pass-through decision
  without blocking the foreground event callback.
- Defer lab.statusbar.add until the status-item owner supports dynamic ids,
  registration leases, and atomic removal on script reload.
- Defer layout construction and Space mutation methods until Workspace defines
  stable public handles and transactional owner operations for those actions.
- Keep the implemented lab.invoke, lab.exec, lab.fs, pane and tab handles,
  Space listing, and lab.notify APIs available through ADR 0047. This decision
  does not alter their contracts or SSH policy checks.
- These deferred APIs remain unavailable and are not advertised by
  lab.has. Revisit each one when its owning contract is available and add
  focused tests before exposing it to scripts.

## Consequences

- ADR 0047 remains the contract for implemented host operations; this ADR
  supersedes its decision to implement the listed UI, function-binding,
  dynamic-status, and layout APIs in the current scripting phase.
- WP7's core scripting runtime and implemented bridge are complete within this
  scoped deferral. Native UI verification remains a separate platform gate.
- No product module state, GPUI entity, prompt handle, or status item is
  transferred to the Lua worker.

## Status

`Deferred`

## Owner

- Module: Scripting
- Composition entry point: app startup and shell owner adapters

## Goal

Add a transactional, user-only `init.lua` runtime that exposes staged settings, key bindings, actions, event handlers, and timers without blocking the GPUI foreground thread.

## Scope

- In scope: `labonair-scripting`, Luau runtime thread, confined `require`, script settings/keymap layers, safe mode, transactional reload, budgets, documentation and tests.
- Out of scope: project scripts, extension loading (WP11), and contribution APIs for themes/snippets/panels.

## Contracts and security

ADR 0038 is binding. The Lua state stays on one dedicated thread. App calls cross typed request/reply messages. Failed reloads preserve the last good state. Script code is never read from project directories.

## Acceptance criteria

- [x] Headless tests cover load, rollback, confined `require`, typed settings conversion, and Script settings/keybinding layer precedence.
- [x] Long-running script load is interruptible and memory bounded.
- [x] Lua evaluation runs on a dedicated worker; startup waits for its bounded initial load before GPUI initialization.
- [x] `docs/scripting.md` documents the implemented startup API and runtime limits; `docs/security.md` describes the user-script trust boundary.
- [x] `scripts/check.sh` and `git diff --check` passed after the scripting callback and keymap source-line work.
- [x] String command binding declarations are merged as a runtime-only keymap layer above user bindings and use the registered command dispatch path.
- [x] User-config hot reload watches entry and Lua/Luau files; failed evaluation preserves the last good settings and keymap layers; invalid individual setting values are skipped, and removing the entry clears them.
- [x] Load failures are routed through Notifications with an action that opens the reported file in the workspace.
- [x] `lab.get` reads staged settings, `lab.unbind` removes an effective binding, and `lab.version/platform/has`, JSON helpers, and logging are available.
- [x] Safe-mode startup and transactional rollback and invalid-setting skips have focused headless tests.
- [x] Malformed key binding declarations and unknown commands are skipped with source-line warnings when Luau exposes the call line.
- [x] Settings rows show `Set in init.lua:LINE`, are read-only with reset disabled, and open the configured script entry file.
- [x] Script actions register through the runtime command owner and reload atomically; worker tests cover callback invocation and rollback. Public catalog event handlers and cancellable one-shot/repeating timers run serially on the worker with bounded queueing and execution budgets. Script bindings display source lines and cannot be edited in the keymap UI.
- [x] The worker-to-app request/reply path is bounded; the GPUI foreground does not wait for Lua, and callbacks receive timeout/cancellation; command, process, filesystem, pane, tab, and Space-list owner requests use the same bounded queue.
- [x] `lab.invoke` calls registered owner commands with typed args and Lua origin; command results and errors return to the callback through the existing control dispatcher.
- [x] `lab.exec` accepts argv arrays only, applies a maximum 25-second runtime and 1 MiB stdout/stderr caps, and cancels its child when the invoking callback times out.
- [x] `lab.fs` provides explicit-path read/write/exists/list operations with canonical path resolution, 1 MiB read/write limits, and a 1,000-entry listing limit.
- [x] Pane list/current handles expose stable public ids and non-secret metadata; pane input/capture/focus/close/zoom and tab list/new/focus/close/rename route through owner commands, with SSH access policy rechecked by Workspace. Space listing uses the Workspace owner.
- [x] Pane and tab handles and Space list rows use explicit public identifiers and owner adapters; terminal input/output methods preserve SSH access policy and never expose resume secrets.
- [x] `lab.exec` accepts argv only, has bounded runtime/output, and terminates its process group on timeout or callback cancellation; no detached mode is exposed.
- [x] `lab.fs` has canonical path resolution and bounded reads/writes/listing.
- [deferred by ADR 0048] `lab.ui.input` and `lab.ui.pick` await a cancellable overlay-owner request/reply contract.
- [deferred by ADR 0048] Function-valued key bindings need nonblocking pass-through semantics from the keymap dispatcher.
- [deferred by ADR 0048] Dynamic script status items need registration leases and reload cleanup in the status-item owner.
- [deferred by ADR 0048] Layout construction and Space mutation need stable public handles and transactional Workspace owner operations.
- [x] Repeated callback failures disable that handler and report one deduplicated Notifications entry with an open-file action.
- [x] Focused headless tests cover host request routing, timeout/cancellation, command result propagation, canonical path validation, process argument boundaries, and callback cleanup.

The worker is retained in GPUI app-global state after the startup load and is lazily created if the entry file appears later. Script command bindings dispatch through the ordinary command registry. Pane splitting and layout construction, UI prompts, function-valued bindings, and dynamic status items are deferred by ADR 0048. [ADR 0047](../../adr/0047-user-script-host-bridge.md) defines the typed host bridge; [ADR 0048](../../adr/0048-defer-lua-ui-and-contribution-apis.md) records the remaining owner prerequisites. Native UI behavior remains unverified on this headless host.


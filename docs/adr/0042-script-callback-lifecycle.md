# ADR 0042: Script Callback Lifecycle

## Status

Accepted

## Context

`init.lua` currently evaluates transactionally and publishes only serializable settings and key binding declarations. The user API also needs script-defined palette actions, subscriptions to the public automation event catalog, and timers. Lua closures must remain owned by the dedicated worker thread; transferring a closure or `Lua` handle to GPUI would violate worker isolation. Reload must replace all callbacks atomically with the rest of the script contribution.

## Decision

- A successful load commits one worker-owned Luau state and its serializable action/event/timer metadata together. A failed load preserves the previous state and callbacks.
- The worker assigns opaque callback ids. The app and command registry see only ids and validated metadata; every invocation is sent to the worker queue and executes serially on its dedicated thread.
- Actions are exposed through the existing typed command registry. Public automation events are copied as bounded JSON values into a bounded worker queue; overflow drops the newest event and records a warning. Timer callbacks are scheduled by the worker loop. Handles cancel only their own callback.
- Load work retains the two-second budget. Event and timer callbacks have a five-second interruptible budget; action callbacks have a 30-second budget. Repeated callback failure disables that callback until reload.
- Reload clears prior callback registrations only after a new load succeeds. Shutdown stops the worker and its timers.

## Consequences

- GPUI never waits for Lua, and no Lua object crosses a thread boundary.
- Event delivery is best-effort under overload; scripts cannot block feature publishers.
- Callback metadata and execution state are committed as one generation. Existing settings and keymap contributions retain their rollback behavior.
- Action UI, events, and timer behavior need focused worker, integration, and reload tests.

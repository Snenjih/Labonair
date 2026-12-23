# ADR 0012: Luau user scripting runtime

## Status

Accepted

## Context

User `init.lua` registers settings, bindings, actions, event handlers and timers and calls into the app. Script execution must stay off GPUI's foreground thread, reload transactionally, stay in the user's config directory and run under execution and memory budgets. Project-level scripts are never executed.

## Decision

1. `labonair-scripting` owns script discovery, reload lifecycle, the isolated runtime, staged contributions and callback scheduling (callbacks: this ADR). It does not depend on GPUI, `labonair-shell`, Workspace, Terminal or Settings UI. Its GPUI half, `labonair-scripting-ui`, owns the startup load, the `user::` command sync, automation-event delivery, host-call serving and transactional reload; it reaches Settings, Keymap and Notifications only through the `ScriptSink` contract the composition root supplies, and depends on no shell or feature crate.
2. Luau is embedded through `mlua` with only the required safe libraries. The Lua state lives on one dedicated thread; the app is reached only through typed request/reply messages, never by calling GPUI from Lua.
3. `init.lua` is trusted user code. `require` is confined to the user's config directory and its `lua/` child. There are no native modules, no debug library and no raw file handles.
4. Limits: 256 MiB Lua memory (`LUA_MEMORY_LIMIT`) and interruptible budgets of 2 s per load, 5 s per event or key callback and 30 s per action, excluding explicit app prompts.
5. A reload is built in a staging state and published only after successful evaluation and validation; a failed reload keeps the last good contribution set.
6. Script values use `SettingsLayer::Script` (above `Language`) and `KeybindSource::Script`; they are runtime-only and never written by the settings or keymap editors.
7. `LABONAIR_INIT` selects an alternate entry file. `LABONAIR_NO_INIT=1` and `--safe-mode` skip scripts.
8. **Host bridge.** A bounded, typed host-call channel carries a request id, operation, JSON arguments and a one-shot reply. Only the Lua thread waits for replies. `labonair-scripting-ui` routes each request to the owning capability through the command registry (`dispatch` with `Actor::Automation`); requests carry public ids and data, never entity handles. A pending request is cancelled when its callback times out; started owner operations stay bounded and cancellable.
9. `lab.invoke` is `dispatch` with `Actor::Automation`, typed arguments and an explicit target (ADR 0005). Argument validation, target resolution and the SSH access policy are the dispatcher's; a target does not move focus unless the command asks. Calls run concurrently, and the callback budget drops the task without cancelling started owner work. A command that asks for confirmation answers `confirmation_required` unless the script passes `force = true`.
10. `lab.exec` takes argv only (never shell source) with runtime and output limits; `lab.fs` does bounded operations on explicit paths. Limits are listed in `../scripting.md`.
11. Repeated callback failure disables the callback and publishes one deduplicated Notifications item with an open-file action.
12. Not available, and not advertised by `lab.has`: `lab.ui.input`/`lab.ui.pick`, function-valued key bindings, `lab.statusbar.add`, and layout or Space mutation. Each needs an owner contract that does not block the foreground (cancellable prompt replies, deferred key pass-through, status-item leases, transactional layout handles) before it is exposed.

13. A successful load commits one worker-owned Luau state together with its serializable action, event and timer metadata. A failed load keeps the previous state and callbacks.
14. The worker assigns opaque callback ids. The app and command registry see only ids and validated metadata; every invocation goes through the worker queue and runs serially on its thread.
15. Actions are exposed through the typed command registry as `user::` commands. Public automation events are copied as bounded JSON into a bounded worker queue; on overflow the newest event is dropped and a warning recorded. Timers are scheduled by the worker loop; a timer handle cancels only its own callback.
16. Budgets: 2 s per load, 5 s per event or timer callback, 30 s per action, all interruptible. Repeated failure disables that callback until reload.
17. Reload clears the old registrations only after the new load succeeds. Shutdown stops the worker and its timers.

## Consequences

- Each product owner still executes its own actions and settings; scripting owns only lifecycle and contributions.
- Luau is not Lua 5.x-compatible in every detail.
- No script bypasses the command registry or SSH `block_agent_access`, and none receives tokens or resume argv.
- `lab.exec` and `lab.fs` widen what trusted configuration can do; their limits are part of the security contract.
- This is not an extension sandbox. Third-party extensions need their own manifest, permission, threat-model and unload design in a new ADR; the `init.lua` worker must not be reused for them.
- GPUI never waits for Lua and no Lua object crosses a thread boundary.
- Event delivery is best effort under overload; scripts cannot block feature publishers.

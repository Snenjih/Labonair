# ADR 0038: Dedicated Luau runtime for user scripting

## Status

Accepted; process and filesystem API restrictions superseded by [ADR 0047](0047-user-script-host-bridge.md).

## Context

The requested `init.lua` layer needs to register settings, bindings, actions, event handlers, and timers while keeping script execution off GPUI's foreground thread. The code must reload transactionally, stay confined to the user's config directory, and apply execution and memory budgets. Project-level scripts are never executed.

## Decision

- Add one owning `labonair-scripting` capability crate. It owns script discovery, reload lifecycle, the isolated runtime, staged script contributions, and callback scheduling. Shell and feature owners integrate through typed contracts; scripting does not depend on `labonair-shell`.
- Embed Luau through `mlua` with only the required safe Luau libraries. Keep the Lua state on one dedicated runtime thread; send typed request/reply messages to application owners rather than calling GPUI from Lua.
- Treat user `init.lua` as trusted user code, but confine `require` to the user's config directory and its `lua/` child. Do not expose filesystem, process, package, native-module, or debug access by default.
- Enforce a 256 MiB Lua memory ceiling and interruptible time budgets: 2 seconds per load, 5 seconds per event/key callback, and 30 seconds per action, excluding explicit app prompts. A timed-out or repeatedly failing handler is disabled until reload and reported once.
- Build each reload in a staging state and publish its settings, bindings, actions, event handlers, and timers only after successful evaluation and validation. A failed reload keeps the last successful contribution set.
- Add `SettingsLayer::Script` above `Language` and `KeybindSource::Script`; script values are runtime-only and never written by the settings or keymap editors.
- `LABONAIR_INIT` selects an alternate entry file. `LABONAIR_NO_INIT=1` and `--safe-mode` skip scripts. No entry file means the scripting runtime is not started.

## Consequences

- The feature crate owns lifecycle and public script contributions; each product owner still owns execution of its own actions and settings.
- Luau is not Lua 5.x-compatible in every detail; document the supported language/runtime version.
- The runtime must provide a hard memory cap and interrupt mechanism before callbacks are enabled; wall-clock checks alone are insufficient for infinite loops.
- This decision covers user scripting only. Restricted extension capabilities require a separate security decision in WP11.


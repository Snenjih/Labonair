# 0033: Key modes in the keymap file format

## Status

Accepted

## Context

`keymap.json` has context-scoped blocks and multi-stroke chords, but no modal input (for example a "resize" mode in which single keys act until Escape). GPUI context predicates cannot express it: precedence is by context depth, so a mode flag on the window root would lose to deeper contexts and to context-less bindings, and GPUI cannot swallow unbound keys (see `docs/gotchas.md`).

## Decision

File format (additive; files without these keys behave as before):

- A block may carry `"mode": "<name>"` (`^[a-z0-9_-]+$`). Its bindings are active only while that mode is active; `context` still applies. Layers merge by `(mode, context, keystrokes)`, so `null` unbinds within a mode.
- A mode block may carry `"exclusive": true|false` (default `false`). The last block in layer order that sets it decides for the whole mode. `exclusive` without `mode` is invalid.
- Actions `keymap::EnterMode`, `keymap::ExitMode`, `keymap::ExitAllModes`. `EnterMode` takes the two-element form `["keymap::EnterMode", "resize"]`; until typed command arguments (WP4) exist, the second element may also be `{"name": "resize", "once": true}`, for this action only. The string form stays valid after WP4.
- A structurally invalid file or an invalid mode name rejects the whole document; the last good keymap stays active.

Semantics:

- Modes form a stack per window; the most recently entered is checked first. Re-entering an active mode moves it to the top. Entering a mode no block defines is ignored.
- For each key: the top mode's matching binding (or chord prefix) wins. Otherwise Escape without modifiers leaves the top mode. Otherwise an `exclusive` mode swallows the key. Otherwise the next mode is asked, then the normal keymap.
- `once` leaves the mode when one of its bindings fires.
- A chord already pending in the normal keymap is finished there first.

Ownership: the keymap capability owns the format (`labonair-keymap`) and the runtime, status item and chord hints (`labonair-keymap-ui`). Resolution runs in a keystroke interceptor against private `gpui::Keymap`s; mode bindings are never installed into the global keymap. The shell only converts bindings to GPUI actions and places the registered views. `labonair-keymap-ui` gains the edge to `labonair-panel` for the status item.

## Consequences

- Outside modes the interceptor does nothing, so input is unchanged.
- Native menu accelerators handled by the OS before GPUI are not intercepted.
- Mode actions are keymap actions, not palette commands.
- The keymap editor lists modes read-only; they are edited in `keymap.json`.

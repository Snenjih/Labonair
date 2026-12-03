# ADR 0039: Asynchronous user settings reload

## Status

Accepted

## Context

The local control protocol exposes `config.reload` so automation clients can request an immediate settings and keymap refresh. `SettingsStore::reload_user_layer` currently performs file I/O and parsing synchronously. Calling it from a GPUI handler would block the foreground thread, while doing the work on a worker thread cannot safely mutate the GPUI global.

## Decision

- The Settings owner provides an asynchronous user-layer reload operation.
- File reading and parsing run on GPUI's background executor using the existing `load_user_layer` path.
- The parsed value is applied on the GPUI thread only if the settings path still matches the path captured when reload began.
- Callers can await completion and receive an unavailable/shutdown result without blocking GPUI.
- The control handler then reloads the keymap and reports completion to the client.

## Consequences

- User settings reload and keymap reload remain owned by their existing capabilities.
- A control request waits for the background parse and owner update, not for synchronous foreground I/O.
- Existing synchronous store reload remains available for setup and unit tests; interactive callers should use the async operation.

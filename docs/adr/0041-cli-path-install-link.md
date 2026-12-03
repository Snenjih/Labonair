# ADR 0041: Confirmed CLI PATH Install Link

## Status

Accepted

## Context

The bundled macOS app contains the same `labonair` executable used by the headless CLI. Users need an optional way to invoke it from other terminals. The operation writes into a user-owned directory on the current `PATH`, so the app must show the exact source and destination and wait for an explicit user action. Existing destination files must never be replaced.

## Decision

- The `labonair-cli` capability owns PATH-link planning and creation as filesystem operations with typed outcomes. It accepts only the executable inside `Labonair.app/Contents/MacOS/` and only selects an existing directory on `PATH` owned by the current user and writable by that owner.
- The CLI owner contributes one palette command. The shell opens a retained Notifications entry naming the exact source and link path. Its **Install** action is the confirmation; dismissing the notification makes no change.
- On activation, the CLI owner revalidates the app executable and destination directory, then creates a symlink atomically. Any existing destination, including a symlink to another executable, is preserved and reported as an error. A link already pointing to the bundled executable is reported as already installed.
- This command is available only when the running executable is inside the packaged macOS app bundle. It does not edit shell startup files or add a new directory to `PATH`.

## Consequences

- The palette contribution and link operation are independently testable without launching the native window; the prompt and notification action use existing shell and Notifications contracts.
- The user must configure a user-owned directory on `PATH` before invoking this command if no suitable directory is present.
- Native macOS bundle layout and the visible confirmation require verification on a macOS host.

# ADR 0037: Validate settings through the data-only settings model

## Status

Accepted

## Context

The headless `labonair config check` command must validate both JSONC syntax and typed settings areas without initializing the GUI, loading `SettingsStore`, or migrating user data. ADR 0036 assigns CLI parsing and presentation to `labonair-cli`, while `labonair-settings-content` is the canonical data-only settings model.

## Decision

Allow `labonair-cli` to depend on `labonair-settings-content` for typed validation. The CLI reads the requested file, checks JSONC syntax, and uses the data model's fault-tolerant parser to report invalid areas. It does not depend on `labonair-settings`, `SettingsStore`, GPUI, or filesystem migration APIs. The dependency is one-way and keeps settings content independent of the CLI.

## Consequences

- `config check` works without a running app or display and has no settings migration or persistence side effects.
- The crate graph permits the CLI-to-settings-content edge.
- A future strict validator should be added to the settings-content contract if it needs field-level diagnostics or rejection of unknown keys.

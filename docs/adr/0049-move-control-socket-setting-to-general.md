# ADR 0049: Move the Control Socket Setting to General

## Status

Accepted

## Context

The local control socket is an app-level startup and lifecycle preference. It
currently lives in its own Automation Settings category and in the persisted
`automation.controlSocket` group, even though it is the only setting in that
category. Keeping a dedicated category and settings owner for one app-level
value adds a second taxonomy and splits lifecycle preferences across owners.

ADR 0036 defines the setting as user-only and off by default. Existing user
configuration may still contain `automation.controlSocket`.

## Decision

- Move the typed value and its concrete settings accessor into General.
- Persist the canonical key as `general.controlSocket` and show it on the
  General page.
- Remove the Automation category and content group.
- When loading user settings, migrate `automation.controlSocket` in place to
  `general.controlSocket` if the canonical key is absent. If both are
  present, the canonical General value wins and the legacy key is removed.
- Keep the setting user-only; project settings cannot set it.

## Consequences

- `general.controlSocket` is the canonical settings path and existing configs
  continue to work through the parser migration.
- ADR 0036 remains authoritative for the local socket protocol and security
  behavior; this ADR supersedes only its settings path and category placement.

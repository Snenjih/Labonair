# ADR 0014: Persisted data stays compatible

## Status

Accepted

## Context

Users keep settings, keymaps, hosts, themes and workspaces across updates. An update that cannot read them destroys that data.

## Decision

1. Every persisted format (SQLite databases, JSON settings, keymap, themes, command-learning and editor-session files) is either versioned or changed additively only.
2. A change that existing data cannot satisfy ships a migration in the owning crate. Migrations are ordered steps from version N to N+1, run in one transaction (databases) or replace the file atomically (JSON), and leave the original intact when they fail.
3. Data written by a newer version than the build knows is rejected without modification.
4. Each released format has a frozen fixture next to its owner, and a test loads it with the current code.
5. Code that serves no released format is deleted. Robustness against unknown or corrupt input stays.
6. The host protocol is not persisted data: only the current protocol version is served, and peers with another version are rejected by the version check.

## Consequences

- Renaming or removing a persisted field requires a migration step and a fixture.
- Unknown keys are preserved or ignored, never fatal.

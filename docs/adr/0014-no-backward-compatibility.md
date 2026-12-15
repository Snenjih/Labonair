# ADR 0014: No backward compatibility before the first release

## Status

Accepted

## Context

The app has no users yet. Migrators, legacy aliases, old importers and old protocol versions protect no one's data and cost code.

## Decision

1. Code that exists only for older versions of settings, keymaps, session snapshots, command ids, the host protocol or the data layout is not written and is removed when found. No shim or migration replaces it.
2. Kept: robustness against unknown or corrupt input, version checks that reject incompatible peers, current defaults, live data paths and the `variants` theme format.
3. This rule ends with the first release that has users; format changes then need a migration decision.

## Consequences

- Local development data in old formats may reset or be rejected.
- Only the current host protocol version is served.

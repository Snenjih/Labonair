# ADR 0035: Public Automation Event Catalog

## Status

Accepted

## Context

The power-user platform needs one stable event vocabulary for future CLI, Lua, and extension consumers. Existing event sources are owned by Workspace, Terminal, SSH, Transfers, Settings, Themes, and the shell. `labonair-events` is only a transport primitive and must not become a feature-semantic event registry. Detached terminal sessions also need to report the same automation events as local sessions without exposing credentials, command resume lines, or clipboard contents.

## Decision

- Add `labonair-automation-core` as the UI-free owner of the public automation event contract. It defines versioned descriptors, JSON-compatible payload validation, a common envelope (`type`, timestamp, optional Space/Tab/Pane ids), and a bounded asynchronous subscriber fanout.
- Event names are stable, versioned by descriptor, and owner adapters publish only the catalog's typed vocabulary. Unknown subscription names are retained as filters and simply match no current events.
- Producers never wait for consumers. Each subscriber has a bounded queue; overflow is counted and surfaced as `events.lagged { count }` before later delivered events.
- The catalog forbids secrets, credentials, resume command lines, and clipboard payloads. Terminal command text may be included only where explicitly declared by the event schema and sanitized as untrusted display data.
- Detached host protocol additions are additive. Host-side terminal facts are forwarded as typed event records and mapped to the same public names by the app-side adapter; unsupported older peers omit those events.
- Proposed decisions D2–D8 are not relevant to this WP. D1 and D5 remain binding; WP6 and WP7 will record their proposed defaults in their own ADRs.

## Consequences

- Automation consumers depend on this contract, never on `labonair-events` or feature-private event enums.
- The composition root wires owner adapters; it does not invent feature semantics.
- Event payload schemas and serialization tests become compatibility contracts. Adding fields is compatible; renaming or changing meanings requires a descriptor version change.
- The UI-free crate adds a workspace edge and must be listed in the crate graph.

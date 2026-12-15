# ADR 0018: Explorer remote roots and path boundaries

## Status

Accepted

## Context

Explorer commands may operate on local paths or on paths in an active SSH session. A lexical path check does not confine remote operations when a path crosses a symlink.

## Decision

1. A remote Explorer root carries its HostId and active SSH session identity. Commands carry the HostId so the dispatcher applies host policy; the Explorer resolves it to the live session before operating.
2. Remote filesystem operations use the injected Explorer host service. The panel does not depend on Workspace or the SFTP transport.
3. Before a remote operation follows an existing path, the owner canonicalizes the root and path on the same session and requires the resolved path to remain beneath the resolved root. Creation validates its existing parent; rename and delete validate their containing directory.

## Consequences

- Remote paths that resolve outside the selected Explorer root return `bad_args`.
- SSH session identity stays inside the Explorer host contract and is not a command argument.

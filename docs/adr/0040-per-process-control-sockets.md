# ADR 0040: Per-process control sockets

## Status

Accepted

## Context

ADR 0036 calls the control socket per-instance, but the fixed `control/c.sock` path permits only one Labonair process per data directory. This also prevents the CLI from discovering a live instance after a detached terminal inherits a stale `LABONAIR_SOCKET` path.

## Decision

- Name each listener `control/c-<pid>.sock`, using the process id as the instance selector. Keep socket mode `0600`, directory mode `0700`, peer-uid checks, root refusal, and the same-user trust boundary from ADR 0036.
- `labonair --instance PID` selects that socket explicitly. Without an explicit socket environment variable or instance selector, the CLI probes socket candidates and uses the sole live instance. If several instances are live, it asks the caller to choose a PID.
- Continue honoring `LABONAIR_SOCKET` first when it connects. If that path is stale or unreachable, discover live sockets as a fallback.
- Ignore stale socket paths when discovery probes them. Do not unlink a path that accepts a live connection.
- The old fixed `c.sock` name is accepted by client discovery during migration; newly started servers never create it.

## Consequences

- Multiple app processes can expose independent local control services in one data directory.
- Detached sessions can recover from a stale inherited socket when exactly one live instance remains, or select an instance explicitly.
- Socket discovery is local filesystem metadata followed by an authenticated same-uid protocol connection. macOS path length and peer identity requirements continue to apply.

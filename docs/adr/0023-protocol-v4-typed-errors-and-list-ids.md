# 0023: Protocol v4: typed session errors and ListSessions request ids

## Status

Accepted

Relates to: [0009](0009-detached-session-host.md), [0010](0010-shared-workspaces-and-multi-client-detached-sessions.md), [0016](0016-multi-hop-jump-routes-and-port-forwards.md) (protocol versioning)

## Context

- `Message::Error { req_id, session, message }` carries no kind. Every client `SessionSink::error` treated any session error as "the daemon no longer knows the session" and marked the pane exited and disconnected. Many daemon errors are not death: resize without the resize lease, `InputRejected`, a full input queue, "client is not attached", "session is still running" (`Ack`). Only "no such session" means the session is gone. (audit B-01, protocol part)
- `HostClient::list_sessions` pushed a waiter into a FIFO and, on timeout, left it there. Every later answer was then delivered to the wrong waiter until the connection dropped. (audit B-05)

## Decision

One additive bump, `PROTO_VERSION = 4`. `MIN_COMPAT` (1) and `CLIENT_MIN_COMPAT` (2) are unchanged.

- `ErrorKind { Unknown (default), Gone, Rejected }`. `Message::Error` gains `#[serde(default)] kind`, omitted on the wire when `Unknown`. The daemon sets `Gone` for "no such session" and `Rejected` for every other refusal; internal panics are `Unknown`.
- `Message::ListSessions` stays a tagged struct variant `ListSessions { req_id: Option<u64> }` with `default` + `skip_serializing_if = none`; `Message::Sessions` gains the same optional `req_id` (echo). Messages are internally tagged (`"type"`), so a v<=3 unit-variant decoder ignores the extra field and a v4 decoder reads an id-less frame as `None`. A new variant was not needed (it would have been dropped as `Unknown` by old daemons and forced version checks). A unit test decodes the v4 frames with a v3-shaped enum.
- Client: waiters are keyed by request id. A response with an id completes that waiter; without id (v<4 daemon) the oldest waiter is completed. A timed-out or failed call removes its own waiter.
- Client-side compatibility: when the daemon announced `proto_version < 4`, `ErrorKind::Unknown` is mapped to `Gone`, which preserves the old behaviour against old daemons. Local client errors (detached, queue full) are `Rejected`.
- `SessionSink::error` takes the kind. `Gone` keeps the death behaviour; other kinds are only logged until the notification wiring lands.

## Compatibility

| Client | Daemon | Result |
|---|---|---|
| v4 | v4 | typed errors, id-matched lists |
| v4 | v1..v3 | `Error` has no kind -> treated as `Gone` (old behaviour); list has no echo -> FIFO |
| v1..v3 | v4 | sends no `req_id` and gets none; ignores `kind`; `Rejected` errors look like any old error to it (unchanged UI behaviour) |

Residual: against a v<4 daemon a list answer that arrives after its caller timed out is still delivered to the next waiter (no ids to tell them apart). Fixed only by the removal below.

## Consequences

- Rejected requests no longer kill the pane. The shared hosted-pane sink (`crates/terminal/src/hosted_pane.rs`) queues each distinct message once; the terminal view drains it into the Notifications registry. Status is unchanged.
- Wire format stays additive; no daemon restart is forced by the bump.

## Removal condition

The `Unknown -> Gone` fallback and the FIFO (`req_id: None`) branch in `crates/terminal-host/src/client.rs` are deleted when `CLIENT_MIN_COMPAT` is raised to 4.

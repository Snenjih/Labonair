# 0031: Terminal program notifications and their forwarding through the detached host

## Status

Accepted

Relates to: [0009](0009-detached-session-host.md), [0010](0010-shared-workspaces-and-multi-client-detached-sessions.md), [0014](0014-native-os-notifications.md), [0023](0023-protocol-v4-typed-errors-and-list-ids.md), [0024](0024-per-session-scrollback-and-per-connection-auth-sock.md), [0025](0025-async-host-control-contract.md)

## Context

Programs (local or remote) raise notifications with `OSC 9 ; message` and `OSC 777 ; notify ; title ; body`. Hosted sessions stream raw bytes to every attached view, so each view would raise the same notification, and a view that fell behind loses the bytes (it gets a snapshot, which never repeats a notification). `SessionEvent` has no catch-all variant, so adding a kind to it would break older peers.

## Decision

- `labonair-terminal-core` parses both sequences into `TerminalEvent::Notification(TerminalNotification { title, body })`. It sanitises control and bidirectional-formatting characters, bounds the length and rate-limits per emulator. An `OSC 9` payload whose first `;` field is all ASCII digits is a ConEmu-style subcommand (`9;4` progress, `9;9` cwd, ...) and is ignored.
- Protocol, additive, no `PROTO_VERSION` bump: a new message `Message::TerminalNotification { session, title, body }` (daemon to client) and a new `HelloAck.terminal_notifications: bool` (`serde(default)`).
- With several attachments, only the holder of the resize lease notifies. A new daemon sends the message to that attachment only; the client then ignores notifications parsed from the hosted byte stream.
- With a daemon that does not announce the capability, the client uses the notifications parsed from live output, and only while its view holds the lease.
- Snapshots, resyncs and restored scrollback never raise notifications. Notifications of a session with no attached client are dropped, not queued.
- Presentation and the `terminal.terminalNotifications` switch stay in the app (Workspace to Notifications registry). The daemon forwards regardless of the setting.

## Compatibility

| Client | Daemon | Result |
|---|---|---|
| new | old | no capability: lease holder parses the byte stream |
| old | new | the unknown message decodes to `Message::Unknown` and is ignored; the unknown `HelloAck` field is ignored |

If the lease holder is an older client, newer views attached to the same session stay silent.

## Consequences

- A lease holder that fell behind still receives the notification, because control frames are not dropped.
- WP5 can publish `terminal.notification { title, body }` from the same typed event.

## Removal condition

The byte-stream fallback goes when daemons without the capability are no longer supported.

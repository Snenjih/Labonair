# Automation event catalog

The public, versioned event vocabulary is owned by `labonair-automation-core` and defined by [ADR 0035](adr/0035-public-automation-event-catalog.md). `catalog()` returns one JSON Schema descriptor per event name. Schema version changes only when an event's meaning or payload contract changes incompatibly; additive fields keep the same version.

Every delivered event has this envelope:

```json
{
  "type": "terminal.cwd_changed",
  "time": 1796234400000,
  "space": "space:…",
  "tab": "tab:…",
  "pane": "pane:…",
  "data": { "cwd": "/work/project" }
}
```

Identity fields are omitted when that source cannot identify the corresponding object. `time` is Unix milliseconds and is descriptive; event order is the order in a subscriber's queue. No event exposes secrets, credentials, clipboard contents, or agent resume command lines. Terminal command-start events intentionally omit command text because shell command lines can contain credentials and tokens.

## Events

| Name | Payload |
|---|---|
| `app.started`, `app.quitting` | Empty |
| `config.reloaded`, `settings.changed` | `keys: string[]` |
| `theme.changed` | `id`, `appearance` |
| `space.switched` | Empty |
| `workspace.project_opened` | Optional `root` |
| `tab.created`, `tab.closed`, `tab.focused` | `kind`, optional `label` |
| `tab.renamed` | `kind`, `label` |
| `pane.created`, `pane.closed`, `pane.focused`, `pane.renamed` | `kind` |
| `terminal.cwd_changed` | `cwd` |
| `terminal.title_changed` | `title` |
| `terminal.bell`, `terminal.command_started` | Empty |
| `terminal.command_finished` | Optional `exit_code`, optional `duration_ms` |
| `terminal.exited` | Optional `exit_code` |
| `terminal.process_changed` | Optional `name` |
| `terminal.notification` | `title`, `body` |
| `agent.status_changed` | `agent`, `status` |
| `agent.session_reported` | `agent` |
| `ssh.connected`, `ssh.disconnected` | `host_id` |
| `transfer.finished` | `job_id`, `ok` |
| `events.lagged` | `count` of dropped events |

Subscribers may filter by names that are not in the current catalog; such filters match no events until a future version introduces those names. Each subscriber has a bounded queue. Publishing uses nonblocking delivery. When a queue fills, later delivery includes an `events.lagged` marker with the number of skipped events; this marker can itself be delayed while the queue remains full.

Detached sessions already forward terminal title, cwd, shell command lifecycle, bell, and program-notification facts through the session event protocol and `TerminalNotification` message ([`host-protocol.md`](host-protocol.md)). The app feeds those facts through the same `TerminalEvent` adapter used by local sessions, then attaches the pane's current Workspace identity. The shared remote-feed test covers title, cwd, command lifecycle, and bell mapping; the host integration suite covers program notifications. Clipboard OSC 52 data remains on its separate local clipboard path and is never published here.

# Local control protocol

The protocol is owned by `labonair-control` and defined by [ADR 0036](adr/0036-local-automation-control-socket-and-cli.md). The Unix socket is available only when the user-only `automation.controlSocket` setting is `"on"`. Each process binds `<data_dir>/control/c-<pid>.sock`; the CLI also recognizes legacy `c.sock` during migration. The directory is `0700`, the socket is `0600`, and each accepted connection must have the app's uid. Labonair refuses to start the listener as uid 0. No TCP listener or remote pairing is provided.

## Framing and negotiation

Messages are UTF-8 JSON followed by one newline. A frame is at most 1 MiB including the newline. Invalid JSON, an unterminated frame, or an oversized frame closes the connection. The client begins with:

```json
{"protocol":1,"client":"labonair-cli"}
```

The server replies with its protocol and compatibility result:

```json
{"protocol":1,"compatible":true}
```

An incompatible peer is closed after this response. Request ids are echoed unchanged.

## Requests and responses

```json
{"id":1,"method":"server.version","params":{}}
{"id":1,"result":{"version":"1.0.0","protocol":1}}
```

Errors use a stable code and human-readable message:

```json
{"id":2,"error":{"code":"method_not_found","message":"unknown method"}}
```

Events may be interleaved with responses:

```json
{"event":{"type":"terminal.bell","time":1796234400000,"pane":"pane:…"}}
```

Each method returned by `api.list` has a name, description, input schema, output schema, and example. `api.describe` returns the same descriptor for one method. The registered methods are `api.list`, `api.describe`, `server.version`, `events.subscribe`, `space.list`, `tab.list`, `tab.new`, `tab.focus`, `tab.close`, `tab.rename`, `pane.list`, `pane.get`, `pane.split`, `pane.capture`, `pane.focus`, `pane.close`, `pane.zoom`, `pane.resize`, `pane.set_label`, `pane.send_text`, `pane.send_key`, `command.list`, `command.run`, `wait`, `config.check`, `config.reload`, `notify`, and `keymap.list`. `command.list` returns the registered command vocabulary and argument schemas. `command.run` accepts a command name, object arguments, and optional `{space, tab, pane}` target fields; it executes through the normal owner handler and returns that handler's result. Pane methods resolve explicit targets; close returns a close request because the owner may ask for confirmation. Terminal reads and writes re-check the SSH host policy and deny blocked or unavailable hosts. `config.check` reports validation findings from the loaded settings snapshot; use the headless CLI `config check` to check a file from disk. `config.reload` rereads user settings asynchronously and reloads key bindings. `notify` sends bounded title/body text through the Notifications owner. `keymap.list` returns effective bindings with their source layer and tracks keymap reloads. Unknown methods return `method_not_found`. Unknown event filters are accepted and match no current events.

`events.subscribe` accepts `names` (an optional array of event names) and `capacity` (1 to 4096, default 256). Delivery uses the public event contract in [automation-events.md](automation-events.md). Slow subscribers receive `events.lagged`; producers never wait for the CLI or another consumer.

## Evolution and security

Protocol 1 is additive: new methods and optional fields do not require a version change. A breaking request, response, or framing change requires a protocol version bump. Implementations must reject oversized frames before decoding and must preserve request ids.

The socket trusts processes running as the same OS user. Any future SSH pane methods must re-read `block_agent_access`; a blocked host, missing host row, or failed policy lookup must deny the operation. No method may return credentials, tokens, clipboard contents, or agent resume command lines. The CLI writes machine-readable results to stdout when `--json` is selected; diagnostics go to stderr.

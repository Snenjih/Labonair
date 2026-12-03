# User scripting

User scripting is implemented through [ADR 0038](adr/0038-luau-user-scripting-runtime.md). At app startup, `<config_dir>/init.lua` (or `LABONAIR_INIT`) is evaluated by Luau via `mlua` on a dedicated thread. One state is limited to 256 MiB, and script loading is interrupted after two seconds. `--safe-mode` and `LABONAIR_NO_INIT=1` skip scripts.

The runtime accepts staged settings and key binding declarations, plus script-owned palette actions, public automation event handlers, and timers. It watches
the entry file plus Lua/Luau files under the user config directory and reloads
on the background executor. A successful reload replaces the prior Script
settings and keymap layers together; a syntax or runtime error keeps the
previous layers. Invalid individual setting calls are warned and skipped.
Removing the entry file clears those layers. Load errors are retained in
Notifications with an **Open file** action.
Script setting rows show their `init.lua` line in Settings, cannot be edited
or reset there, and provide an action to open the entry file.

```lua
lab.set("terminal.terminalFontSize", 15)
lab.get("terminal.terminalFontSize") -- reads this load's staged value; nil if unset
lab.bind("ctrl-b c", "tab::NewTerminal")
lab.unbind("ctrl-d") -- removes a shipped or user binding at this key
local result, err = lab.invoke("tab::NewTerminal", { cwd = "~/src" })
local pane = lab.pane.current()
if pane then
  local output, capture_err = pane:capture({ lines = 80 })
  pane:send("cargo check\n")
end
local tabs = lab.tab.list()
local new_tab, tab_err = lab.tab.new({ cwd = "/path/to/project" })
local spaces, space_err = lab.space.list()
lab.notify({ title = "Done", body = "Task finished", level = "info" })
lab.action{
  name = "user::Report", title = "Report", category = "Mine",
  args = { message = "string?" }, keywords = { "report" },
  run = function(ctx, args) lab.log.info(args.message or "done") end,
}
local h = lab.on("terminal.bell", function(ctx, event)
  lab.log.info("terminal bell in " .. (event.pane or "unknown pane"))
end)
h:cancel()
lab.after(2, function(ctx) lab.log.info("two seconds elapsed") end)
local timer = lab.every(30, function(ctx) lab.log.info("periodic task") end)
timer:cancel()
local status = lab.exec({ "git", "status", "--short" }, { cwd = "/path/to/project", timeout = 5 })
local config = lab.fs.read("/path/to/file.txt")
lab.json.encode({ answer = 42 }, { indent = true })
lab.json.decode('{"answer":42}')
lab.log.info("loaded user configuration")
```

`lab.version`, `lab.platform`, and `lab.has(name)` report the script API
version, current platform, and implemented capability flags (`settings`, `keymap`, `require`, `actions`, `events`, `timers`, `invoke`, `exec`, `fs`, `pane`, `tab`, `space`, and `notify`). Logging methods
are `lab.log.info`, `lab.log.warn`, and `lab.log.error`.

Modules may be loaded from `<config_dir>/lua/` or `<config_dir>/` with
`require("module.name")`. Resolution rejects paths outside the canonical config
directory. Project-level scripts are never loaded. A failed evaluation leaves
the previous contribution snapshot in place.

`lab.exec(argv, options)` starts a program without an implicit shell. `argv`
must be an array of 1–256 strings; `options` accepts only `cwd` and `timeout`
(0.1–25 seconds, default 10). The owner captures at most 1 MiB each from
stdout and stderr and kills the child on timeout or callback cancellation.
It returns `{ success, code, stdout, stderr, output_truncated }` or
`nil, error`.

`lab.fs.read`, `write`, `exists`, and `list` accept explicit paths resolved to
canonical paths. Reads and writes are limited to 1 MiB, directory listings to
1,000 entries, and paths to 4,096 bytes. These APIs are for trusted user
configuration and do not provide a sandbox against the user who owns the app.

`lab.pane.list()` returns pane handles with stable public ids and non-secret
metadata; `lab.pane.current()` returns the focused pane. Pane methods `send`,
`send_key`, `capture`, `focus`, `close`, and `zoom` dispatch through Workspace
and recheck SSH access policy at the owner. `lab.tab.list()` returns tab
handles with `focus`, `close`, and `rename`; `lab.tab.new(options)` dispatches
through the tab command owner. `lab.space.list()` returns stable Space ids and
metadata. All these calls are bounded host requests available inside script
callbacks.

Script settings are applied through the runtime-only highest-precedence settings
layer. `lab.get` reads only values staged by the current load, and `lab.unbind`
adds an explicit null-command binding to the Script layer. String command
bindings go through the ordinary command registry; malformed declarations and
unknown commands are skipped with a warning that includes the source line when
available. Script bindings show their `init.lua` line in the keymap editor and cannot be edited there. Actions are registered as `user::` commands and reloaded as one runtime contribution. Event callbacks subscribe only to names in the public catalog at [automation-events.md](automation-events.md); delivery uses a bounded queue. Callbacks run serially on the Lua worker with five-second event/timer and 30-second action budgets, and are disabled after three failures. Safe mode (`--safe-mode` or `LABONAIR_NO_INIT=1`) skips loading and watching; the **Open init.lua** palette command remains available to find and edit the entry file. Repeated callback failures disable that handler and publish one deduplicated Notifications entry with an action to open the script file. UI prompts, function-valued key bindings, dynamic status items, and layout construction are deferred with owner prerequisites under [ADR 0048](adr/0048-defer-lua-ui-and-contribution-apis.md).

`lab.invoke(name, args, target)` is the first host-call operation. It runs a
registered command through the same owner dispatcher used by the local control
API, returns the command result or `nil, error`, and accepts optional explicit
`space`, `tab`, and `pane` ids in `target`. The request and response are bounded
and the Lua worker is the only thread that waits; SSH owner policy still
applies. `lab.exec` and `lab.fs` are available with the limits above. UI
prompts, function-valued key bindings, dynamic status items, and layout construction
are deferred under [ADR 0048](adr/0048-defer-lua-ui-and-contribution-apis.md).

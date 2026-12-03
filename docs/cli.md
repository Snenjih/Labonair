# `labonair` command line

The app binary handles both the native window and headless CLI. CLI dispatch runs before logging, data-directory migration, settings migration, or GPUI initialization.

```sh
labonair help
labonair --version
labonair config check [PATH]
labonair config reload
labonair [--json] api list
labonair [--json] api describe METHOD
labonair [--json] api call METHOD [JSON|@FILE|-]
labonair [--json] api call command.list
labonair [--json] server version
labonair [--json] [-s SPACE] [-t TAB] [-p PANE] do COMMAND::Name [--args JSON|@FILE]
labonair [--json] ls
labonair [--json] keymap
labonair [-s SPACE] [-t TAB] [-p PANE] new-tab [--cwd DIR] [--label LABEL] [-- COMMAND...]
labonair [-s SPACE] [-t TAB] [-p PANE] split --right|--left|--up|--down [--ratio PCT] [--cwd DIR] [--label LABEL] [-- COMMAND...]
labonair [-t TAB] [-p PANE] send [TEXT|-]
labonair [-t TAB] [-p PANE] send-key KEY...
labonair [-s SPACE] [-t TAB] [-p PANE] capture [--lines N] [--trim]
labonair [-s SPACE] [-t TAB] focus TARGET | close TARGET
labonair [-s SPACE] [-t TAB] [-p PANE] zoom [--on|--off]
labonair [-s SPACE] [-t TAB] rename LABEL
labonair events
labonair events --all
labonair events --filter EVENT_NAME
labonair completion bash|zsh|fish
```

`config check` works without a running app. It accepts JSONC and validates the typed settings areas. `--json config check PATH` writes a JSON result to stdout. Other diagnostics are written to stderr. API and event commands connect to the local control socket documented in [control-protocol.md](control-protocol.md); that socket is opt-in through the user-only `automation.controlSocket` setting.

`do` runs a registered command through its owner handler. Arguments may be `key=value` pairs (JSON scalar values are typed) or a JSON object with `--args`; `@FILE` reads that object from a file. `api list -q` prints only method names. The optional `-s/--space`, `-t/--tab`, and `-p/--pane` selectors are passed as target fields for commands that support explicit targets. Pane selectors accept a public id, id suffix of at least four characters, case-insensitive label, or 1-based position. `--instance PID` selects a live app process by PID. Without it, the CLI honors a live `LABONAIR_SOCKET` path, then discovers live sockets; if several instances are available it asks you to choose one.

The CLI returns status 2 for unknown commands or invalid command syntax. `--json` selects machine-readable output for request results. `LABONAIR_SOCKET` may point to a specific socket; a stale value falls back to local instance discovery. Per-process sockets use `<data_dir>/control/c-<pid>.sock`.

`ls` lists panes, `keymap` lists effective key bindings, and terminal creation and input commands call `command.run` through the registered command dispatcher. `send` without an argument reads standard input; `send -` does the same explicitly. `new-tab` and `split` accept program arguments after `--` and launch them without building shell source. `new-tab --focus=false` creates a background tab. `resize --left|--right|--up|--down [--amount=FRACTION]` adjusts the targeted pane divider. `capture` returns the last 200 lines by default (up to 10,000); `--trim` removes blank lines at the ends. SSH pane reads and input are denied when the host blocks agent access.

## Extended control operations

`wait` watches for `terminal.command_finished` or `terminal.exited` for the specified pane. It times out with a message that shell integration may be missing. `run [--wait] [--keep-open] [--cwd DIR] -- CMD...` starts the program in a new terminal pane using its argument vector. `--wait` returns the program exit status; `--keep-open` waits for Enter before closing the pane. `resume list` lists stored detached-host reports by session, pane tag, owner PID, program, cwd, and time; it omits argv arguments and marks records untrusted. `resume clear <session-id> <owner-pid>` deletes one record. `resume report --pid PID [--cwd DIR] -- PROGRAM ARG...` writes one authenticated OSC 7577 report to the current PTY; `--clear` sends a clear report. It requires `OSC7577_TOKEN` and `/dev/tty`; it never prints the token or report body. `resume wrap -- PROGRAM ARG...` reports the command and then replaces itself with that process, preserving its PID and removing `OSC7577_TOKEN` from its environment. `scripts/resume-wrap PROGRAM ARG...` is a small shell entry point to this command. Unsupported operations return a usage error; `do` remains the escape hatch for commands already in the registry.

Inside local Labonair terminals, the executable directory is prepended to `PATH` and exposed as `LABONAIR_BIN_DIR`. This makes the running native build available as `labonair`, including when the executable is inside a packaged macOS app. SSH environments do not receive this local path configuration.

`skill show` prints the bundled Labonair Agent Skill. `skill setup|status|remove` manage the user-scope Claude Code and Codex skill folders; pass `--agent claude|codex|all` to select destinations. `--project` uses the nearest Git root, `--dry-run` inspects without writing, and `--force` allows setup to replace a foreign or outdated `SKILL.md`. Setup and removal leave unrelated files alone. Claude destinations honor `CLAUDE_CONFIG_DIR`; Codex uses `CODEX_HOME/skills` when set and otherwise `~/.agents/skills`. The palette action “Install Labonair for Agents” shows the exact `SKILL.md` paths and waits for an Install action. No agent lifecycle hooks are installed.

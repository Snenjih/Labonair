# 0034: Typed command arguments, explicit targets, results and public ids

## Status

Accepted

Relates to: [0018](0018-open-command-and-submenu-contracts.md), [0029](0029-command-id-naming-and-legacy-aliases.md), [0033](0033-key-modes-in-keymap-file.md)

## Context

Command handlers take no arguments, return nothing and act on whatever is focused. A CLI, Lua and MCP need one command layer with typed input, an explicit target and a result, and Lua and extensions need to add commands while the app runs.

## Decision

**Contract** (`labonair-command-palette-core`, UI-free, gains `serde_json`):

- A `CommandDescriptor` carries an `ArgSchema`: named arguments of type `string, number, integer, boolean, object, array, any`, optional flag and description, exportable as JSON Schema. Arguments are always an object; unknown names are rejected; `null` means absent for optional arguments.
- Program text is explicit in the schema. `argv` (non-empty string array) is executed without building shell source; `input` (string) is typed into the shell. They are mutually exclusive, and no command takes an ambiguous `command` argument.
- An invocation carries `CommandInvocation { target: { space?, tab?, pane? }, origin: key|palette|menu|cli|lua|mcp }` and yields `Result<serde_json::Value, CommandError>` with codes `bad_args, no_target, ambiguous_target, unavailable, denied, failed`.

**Execution** (`labonair-command-palette-runtime`):

- `CommandHandlerRegistry` holds zero-argument and typed handlers. Zero-argument handlers are unchanged; they reject arguments and explicit targets (`unavailable`) instead of ignoring them.
- A typed handler receiving an explicit target acts on exactly that item and does not move focus (unless an argument asks for it).
- Front ends report errors through the Notifications registry (key, palette, menu) or return them (CLI, Lua, MCP). Native menu clicks and key bindings share GPUI actions; the shell tells them apart by whether a keystroke is being dispatched.

**Runtime commands:**

- `CommandId` stays the single identity and stays `Copy` over `&'static str`. `CommandId::intern` leaks each unique runtime name once and reuses it across reloads. Memory grows only with the number of distinct names.
- Runtime names live in `user::Name` or `ext_<id>::Name` (`<id>`: lowercase letters and underscores; ADR 0029 shape).
- Commands are registered per source into the `RuntimeCommands` GPUI global and removed per source before a reload. Consumers observe the global: keymap installation and validation, the open keymap editor, and the next palette snapshot.

**keymap.json:** a binding may be `["namespace::Action", { ...args }]`. The string forms of `terminal::SendText`, `terminal::SendKeystroke` and `keymap::EnterMode` (including its object form) are unchanged. Arguments are validated at load, including missing required ones; an error keeps the last good keymap. An unknown action in a runtime namespace is only a warning, because its provider may register later; its binding is skipped and its arguments are validated once registered.

**Public ids and targets** (implemented with the first targeted commands):

- Targets use the durable shared UUIDs in the form `space:<uuid>`, `tab:<uuid>`, `pane:<uuid>`. A pane target may also be a pane label; the owner resolves it.
- Unknown ids give `no_target`; a label matching several panes gives `ambiguous_target`. Without a target the command acts on the focused item.
- While shared storage is unavailable, tabs and panes still have UUIDs, minted locally in the same form and persisted with the local snapshot where one exists; they are guaranteed only for the process lifetime. There are no shared Spaces then, so a `space:` target gives `unavailable`.
- Pane labels are pane state owned by `labonair-workspace`. They are persisted with the pane (local snapshot and shared pane record) as an optional field that defaults to none, so older snapshots read unchanged. Labels need not be unique.

## Consequences

- One path for key, palette, menu and later CLI/Lua/MCP; no feature-private backdoors.
- Handlers migrate one at a time.
- A plain-string binding to a command with required arguments is now a keymap error.
- The keymap editor shows bound arguments; editing arguments happens in `keymap.json` (recording a new chord in the editor writes the action without arguments).

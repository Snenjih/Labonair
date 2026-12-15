# Specs

Work orders for agents that do not know the conversation behind them. A spec is deleted when its status is `erfüllt` (git history is the archive). Specs are not normative: the ADRs and `docs/` win; a spec that is implemented moves its facts into them.

| Spec | State | Content |
|---|---|---|
| [universal-commands](universal-commands.md) | freigegeben | Contract, data model, dispatcher, crate split (UC-0 to UC-5) |
| [universal-commands-surfaces](universal-commands-surfaces.md) | freigegeben | Workspace, terminal, editor, control socket, CLI, Lua (UC-10 to UC-19) |
| [universal-commands-owners](universal-commands-owners.md) | freigegeben | Remaining owners, palette, keymap, menu, UI clicks, cleanup (UC-20 to UC-39) |

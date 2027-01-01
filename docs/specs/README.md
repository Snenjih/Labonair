# Specs

Work orders for agents that do not know the conversation behind them. A spec is deleted when its status is `erfüllt` (git history is the archive). Specs are not normative: the ADRs and `docs/` win; a spec that is implemented moves its facts into them.

| Spec | State | Content |
|---|---|---|
| [universal-commands](universal-commands.md) | freigegeben | Contract, data model, dispatcher, crate split (UC-0 to UC-5) |
| [universal-commands-surfaces](universal-commands-surfaces.md) | freigegeben | Workspace, terminal, editor, control socket, CLI, Lua (UC-10 to UC-19) |
| [universal-commands-owners](universal-commands-owners.md) | freigegeben | Remaining owners, palette, keymap, menu, UI clicks, cleanup (UC-20 to UC-39) |
| [remote-servers](remote-servers.md) | freigegeben | Remote server, origin, one server API, single binary (RS-0 to RS-10) |
| [extensions-platform](extensions-platform.md) | Entwurf | Paketformat, Host, Extensions-Tab, Themes/Keymap/Snippets (EXT-0 bis EXT-7) |
| [extensions-code](extensions-code.md) | Entwurf | Lua-Code-Extensions, Permission-Layer, init.lua-Migration (EXC-1 bis EXC-8) |
| [extensions-languages](extensions-languages.md) | Entwurf | Sprachen, Grammatiken, Language Server, Dropdown, LSP-Lücken (LNG-0 bis LNG-10) |
| [extensions-registry](extensions-registry.md) | Entwurf | Marketplace, signierter Index, Cache, Installation (REG-0 bis REG-6) |

Reihenfolge der Extensions-Specs und ADR-Nummern (0028 Plattform, 0029 Registry; 0026 und 0027 reserviert `remote-servers`): siehe Kopf von `extensions-platform.md`.

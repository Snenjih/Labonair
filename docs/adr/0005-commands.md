# ADR 0005: One command core: ids, typed arguments, targets and dispatch

## Status

Accepted

## Context

Click, key, palette, menu, CLI, control socket and Lua must trigger the same actions through one path, and owners must add commands and pickers without editing the core. Handlers must not resolve "the focus" themselves, and the SSH access policy must not depend on per-command name lists.

## Decision

1. **`CommandId` is an open value.** It wraps the persisted action name (`CommandId(&'static str)`, `CommandId::new("ns::Action")`); the name is the identity and the type stays `Copy`. Owner crates define ids in a `command_ids` module next to their commands; the registry enforces uniqueness. When a UI owner invokes another owner's command, it depends on the owning module's public contract crate for the id.
2. **A command is an action that makes sense outside its view:** stable serializable arguments, callable by key or script. View-local state (selection, expansion, hover, dialog internals), typing, PTY bytes and scrolling are not commands.
3. **Two crates, one direction.** `labonair-commands-core` (UI-free types: `CommandId`, `Access`, `Scope`, `Actor`, `CommandTarget`, `ResolvedTarget`, `HostReach`, `HostAccess`, `ArgSchema`, `ResultSchema`, `CommandDescriptor`, `CommandError`) and `labonair-commands` (GPUI: the `Commands` registry and the dispatcher). `labonair-command-palette-core` keeps palette presentation types, including `CommandSubmenu`, submenu rows, `PaletteWorkspace`, and `KeybindDisplay`, plus the public palette entrypoint id used by other UI owners. Owner crates depend on `commands-core` for descriptors and depend on `commands` where their UI dispatches registered commands. Cross-owner UI dependencies target the owning module's public contract; callers use the shared dispatcher and never reach the owner's state or methods. `keymap`, `control`, `cli` and `scripting` depend only on `commands-core`. `commands` depends on neither `notifications` nor `workspace`.
4. **The core is neutral.** It knows no consumer: no `Origin::Mcp`, no `user_only`, `exposed` or `mcp` fields. Each consumer decides which commands it offers and how it grants them.

**Descriptor and registry.**

5. **`Commands` is one registry that owns descriptor and handler together.** `register(descriptor, handler)` and `register_toggle(descriptor, state, flip)` (a flip handler plus the ON/OFF reader) are the only ways in, so a descriptor without a handler is not representable. A handler is `Fn(Call, &mut App) -> Task<CommandResult>`. Descriptor definitions may live in UI-free owner crates; the crate that owns the handler registers them, and the composition root calls one `register` function per owner. `labonair-settings` registers no commands: each feature owner registers the toggles of its own settings (`view::Toggle…` in Workspace, `editor::Toggle…` in Editor UI, `terminal::Toggle…` and the font-size commands in Terminal) over `BoolSetting` accessors, and `labonair-settings-ui` owns `settings::*` and `config::*`.
6. **Classification is mandatory.** Every descriptor declares `Access` (`Read`, `Change`, `Destructive`, `Execute`) and `Scope` (`App`, `Window`, `Space`, `Tab`, `Pane`, `Terminal`, `Editor`), a `ResultSchema`, and optionally `target_required`, `confirms` and a `HostReach` for sibling effects. `HostReach::SpaceContents` authorizes every host behind every pane in the named Space. The provisional values in `CommandDescriptor::new` do not count as declarations; `Commands` rejects registration unless both access and scope are explicitly set. Where two classes fit, the higher access and the narrower scope apply. Queries are commands with `Access::Read` and a result schema; the control protocol keeps only `api.list`, `api.describe`, `server.version`, `events.subscribe`, `command.list`, `command.run` and `terminal.wait` as named methods.
7. **Scope rules.** `App` and `Window` accept no explicit target (`unavailable`); `Window` needs a window. A UI dispatch captures its active source window before the task starts, and `Call.window` carries that window; automation uses the shell's main window. `Space`, `Tab` and `Pane` resolve the explicit target, else the active or focused item. `Terminal` and `Editor` additionally require a pane of that kind (`unavailable` otherwise).

**Ids.**

8. A command id is `namespace::PascalCase` (`^[a-z_]+::[A-Z][A-Za-z0-9]*$`). The namespace is the owning module (`editor`, `git`, `terminal`, `settings`, `keymap`, ...); the palette page-opening entrypoint uses the palette owner's `palette` namespace. Tests enforce both rules for every registered descriptor. `debug::*` commands exist only under `cfg(debug_assertions)`; the Component Gallery row additionally needs the `gallery` feature.

**Arguments and results.**

9. A `CommandDescriptor` carries an `ArgSchema` of named arguments (`string, number, integer, boolean, object, array, any`, optional flag, description, semantics `Plain`, `Argv`, `Input`, `HostId`, `HostIds`), exportable as JSON Schema. String arguments may carry an enum; the schema publishes it and validation rejects values outside it with `bad_args`. Arguments are an object or `null`; unknown names are rejected with `bad_args`; `null` means absent for optional arguments. The result has a JSON Schema too, including optional object properties and nullable values when access policy redacts fields; a command without data returns `null`, a creating command returns an object with the ids.
10. Program text is explicit: `argv` (non-empty string array) runs without shell source; `input` (string) is typed into the shell. They are mutually exclusive; no command takes an ambiguous `command` argument.
11. Commands never accept or return passwords, passphrases, tokens or credentials. Security switches (`block_agent_access`, `general.controlSocket`) have no command. There is no generic `settings::Set`.

**Callers and dispatch.**

12. **`Actor` has two values.** `Actor::User` (click, key, palette, menu, the Settings window) and `Actor::Automation` (control socket, CLI, Lua, later consumers). `dispatch(cx, id, args, actor, target)` returns a `Task<CommandResult>`; `dispatch_user(cx, id, args)` captures the active source window, detaches the task and reports errors through a shell-installed sink (`cancelled` stays silent). The task ends when the action is done or has failed, not when a started program ends (events and `terminal.wait` cover that). The dispatcher has no timeout; callers drop the task (control protocol `timeoutMs`, Lua callback budgets) and a dropped task cancels nothing.
13. **Pipeline.** (1) look up the id and validate arguments against the `ArgSchema` and the scope's target rules; (2) continue in a dispatcher-owned GPUI task; (3) for `Automation`, load the `HostAccess` snapshot on a background thread, fail-closed; (4) resolve the primary target and the descriptor's `HostReach` through the `TargetResolver` to a `ResolvedTarget` (public ids plus every SSH host affected by the action); (5) for `Automation`, require every resolved host and every `HostId`/`HostIds` argument to be allowed; (6) resolve again with the same `HostReach` and require the hosts to be a subset of the checked ones, else `unavailable`; (7) call the handler with `Call { args, actor, target, explicit_target, window, force, hosts }` and await its task; (8) return the result.
14. **Invariants.**
    - **I1.** A handler never starts inside an entity update of its caller; the dispatcher runs steps 2 to 7 in its own task.
    - **I2.** The core holds no per-consumer policy.
    - **I3.** Handlers take no `&mut Window`; one that needs a window uses `call.window` with `cx.update_window`. Without a window, a `Window`-scope command is `unavailable`.
    - **I4.** Started owner work does not depend on the returned task; the task only waits for the result.
    - **I5.** The primary target comes from `call.target`, never from "active"; `call.explicit_target` tells whether the caller named one. A command that affects sibling items declares that reach in `HostReach`, and the dispatcher authorizes every affected host. Focus moves only if an argument asks for it.
    - **I6.** The SSH block is checked for every `Automation` call, fail-closed: a read error, a missing host row or a blocked host gives `denied`.
15. **Confirmation belongs to the command.** A command with `confirms` gains an optional boolean `force`. When state requires a question, `User` sees the owner's `confirm_dialog` (ADR 0016) in the source window; a Settings-originated request is presented in the Settings window while the owner task keeps the decision receiver and the view only returns the user's choice. A refusal ends the task with `cancelled`; `Automation` without `force` gets `confirmation_required` and may repeat with `force: true`. Without a reason to ask, `force` is ignored. `confirmation_required` guards against accidents, not against scripts: the trust boundary stays the same OS user (ADR 0011, ADR 0012).
16. **Missing arguments.** The command stays one command. With the argument it runs; without it, `User` gets the picker and `Automation` gets `bad_args`.
17. **Error codes:** `bad_args, no_target, ambiguous_target, unavailable, denied, failed, confirmation_required, cancelled`. A named entity that does not exist is `no_target`; an invalid value is `bad_args`; a command that cannot run here (no repository, wrong pane kind, no window) is `unavailable`.
18. **Guard.** Mutating methods of an owner are `pub(crate)`; other crates reach them through commands. Inside one crate this stays a review rule, not a test.

**Execution.**

19. There is no second handler table beside `Commands`: palette rows, menu items and keymap bindings run a command id plus arguments. A submenu row carries `SubmenuAction::Run { id, args, target }` or `Drill { submenu, carry }`; `target` is empty unless the row addresses a specific entity. `PaletteEvent::Run` carries the selected command id, arguments and target to `dispatch_user_to`. A preview row carries a `PreviewRequest`; focus and reset events pass that request to the `PreviewHandlerRegistry`, keyed by `(owner, kind)`.
20. `HostAccess` is a snapshot of known and blocked hosts. `labonair-hosts` supplies the rows; the shell implements `HostAccessSource` and installs `CommandServices` (main window, host source, error sink); `labonair-workspace` implements `TargetResolver`. List commands (`space::List`, `tab::List`, `pane::List`) omit `cwd`, `processTitle` and host ids for blocked or unknown hosts.

**Runtime commands.**

21. Commands defined while the app runs are named `user::Name` or `ext_<id>::Name`; each distinct runtime name is interned once so `CommandId` stays `Copy`. They are registered per source with an atomic `replace_runtime` and removed with `remove_source`. `Commands` has a revision counter; the palette, keymap, keymap editor and `command.list` observe the `Commands` global and read it live. A `user::` action returns `{"queued": true}` immediately.

**keymap.json.**

22. A binding may be `["namespace::Action", { ...args }]`, validated at load; an error keeps the last good keymap. An unknown action in a runtime namespace is a warning and its binding is skipped until the command registers. The string forms of `terminal::SendText`, `terminal::SendKeystroke` and `keymap::EnterMode` stay valid. A plain-string binding to a command with required arguments is a keymap error.

**Targets.**

23. Targets are `space:<uuid>`, `tab:<uuid>`, `pane:<uuid>`; a pane target may also be a pane label, resolved by the workspace. Unknown ids give `no_target`; a label matching several panes gives `ambiguous_target`. Pane labels are workspace state and need not be unique.

**Palette.**

24. **The palette is presentation.** `labonair-command-palette` splits into `model`, `rows`, `fuzzy`, `recent`, `settings_read` and `view`; rows are cached per input change. Toggle state comes only from `Commands::toggle_state`, which each owner feeds through `register_toggle`. Submenus are open and self-describing: `SubmenuDescriptor` carries its page, title, section, aliases, search terms, icon, placeholder, empty hint, count noun and optional `preview_reset`; its root row is derived from that descriptor. `SubmenuItem` may override section and icon and carry a `PreviewRequest`. Leaving a page emits `PreviewReset` with the descriptor's reset request. The overlay uses the ui-kit `modal_overlay`, `ListItem`, `list_header`, `list_separator` and `empty_state`.

## Consequences

- Adding a command or picker touches only the owning crate (descriptor, handler, ids).
- One path for click, key, palette, menu, CLI, socket and Lua; no per-name SSH list; no re-entrancy workarounds in handlers.
- Owner handlers are asynchronous and window-free, and test with fake resolver and host access.
- Handlers may run after the caller's update returns, so a caller never sees the effect synchronously.
- A timeout never cancels the action it timed out on.
- Newly added ids fail the registry test unless they follow the id rule and carry a classification.

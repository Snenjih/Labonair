# Workspace Model

Related: [`modules.md`](modules.md).

## Workspace types

Labonair has two equally valid entry modes:

1. **Project workspace** — tied to a local folder, remote folder, repository, or other durable work context.
2. **Standalone workspace** — a temporary context for a terminal, editor, SSH, SFTP, or other single action.

Both use the same tabs, panes, commands, notifications, docks, and statusbar; the difference is identity and persistence, not a separate UI architecture, and the shell keeps no second standalone implementation. A workspace is an application context, not a requirement that every action be project-based: it carries optional identity and shared navigation state while each tool module owns its own state inside it. No tool requires a project workspace unless its operation genuinely needs a project root.

A workspace contains: optional project or remote identity; tabs; recursive split panes; active tool instances; layout state; scoped settings overrides where supported; session persistence metadata.

## Identity and state

`labonair-workspace::context` models this as `WorkspaceIdentity` (`Standalone`/`Project`) plus `WorkspaceState` (`Empty`/`Active`); `WorkspaceContext` applies identity changes in pure form. `Workspace` owns the identity and tab state and starts `Standalone`; it coordinates project-settings synchronization and UI invalidation. Shell interaction uses registered commands and typed events rather than a separate workspace-state snapshot. Identity changes only through the typed `WorkspaceTransition`. Session snapshots persist the identity; a missing identity resolves to `Standalone`.

| Trigger | Transition | Identity effect | Layout/tool effect |
|---|---|---|---|
| User selects a folder in `Open Project…` | `OpenProject { root }` | Set the project root | Preserve tabs, panes, shell zones |
| Session restores a persisted project | `OpenProject { root }` | Restore the root before tab replay | Recreate saved tools and layout |
| User invokes `Return to Standalone` | `ReturnToStandalone` | Clear project scope | Preserve tabs, panes, shell zones |
| Terminal reports a new CWD | none | Identity unchanged | Update terminal metadata only |

The native project picker changes identity through the workspace API; a project is never inferred from a terminal's cwd.

## Split sizes

A split axis stores one fraction per member. A divider the user moves (drag, or keyboard resize) is *pinned* until its axis is reset (`pane::ResetPaneSizes`, or double-click on a divider of that axis). With `workspace.autobalanceSplits` off, opening a pane next to a sibling on the same axis evens that axis (which drops its pins) and closing one keeps the survivors' ratios. With it on, a pane opening or closing evens every axis of the tab, except that each pinned divider keeps its position within its axis and the panes between two pins (or a pin and the edge) share that span evenly. A pin goes away when nothing is left on one side of it; two pins around a closed pane merge halfway. If evening out around a new pane would push a pane below the minimum size, the plain (unbalanced) result is used. Rearranging panes within one tab does not balance.

Pins are runtime state; session and shared-workspace snapshots store only the fractions and their format is unchanged. Limitation: after a restore (or a shared-workspace rebuild) every divider of an unevenly sized axis counts as pinned, and an evenly sized axis has no pins, so a divider deliberately dragged to an even position is forgotten.

## Entry and lifetime rules

- Opening a project or remote folder creates a project workspace with a stable identity and eligible session persistence.
- Opening a terminal, editor, SSH connection, SFTP browser, or one-off transfer without a project creates a standalone workspace containing only that tool context.
- A standalone workspace is temporary by default. It is never silently turned into a project or written into project settings; persistence is explicit and belongs to the workspace module.
- Project identity is the authoritative root for shell-owned project surfaces such as Explorer and Git. A standalone workspace may use the active terminal cwd as a convenience root for Explorer/Git, but that never activates project settings, converts the workspace into a project, or changes the root of an explicitly selected project.
- Host selection and management stay with Hosts. A selected host may create a standalone remote workspace or attach to an existing one through the SSH/SFTP contracts; Workspace only places and focuses the resulting tool instance.
- Workspace-to-shell navigation uses `WorkspaceEvent` (opening Hosts, presenting the native project picker). Workspace stores no shell callback and does not decide whether the destination is a palette page, panel, or window.
- While the session server is stopped, crashed or failed to start and no tab is open, the workspace zone shows one empty state, "Labonair Server Is Stopped", with *Start Again* and *Open Diagnostics…* (Settings › Sessions & Host). No Spaces or tabs are listed, and creating a terminal or SSH tab raises the "Background session host unavailable" notification instead. The "Session server unavailable" notification is raised only when tabs are open (mid-session loss), so one surface answers each situation ([ADR 0007](adr/0007-server-authoritative-workspace.md) decision 6).
- Closing the window asks for confirmation about its sessions only when `general.serverLifetime` is `tiedToApp`, a session is alive and `confirmQuitWithActiveSessions` is on; with `detached` quitting never ends a session.
- An empty workspace is valid and stays a blank surface; the shell never creates a fallback terminal to fill space. Workspace actions stay reachable through their keyboard bindings and command entry points.

## Tool instances

Tabs and panels reference tool instances through stable IDs and typed capabilities. Workspace orchestrates placement and focus; the owning tool module controls state and operations. Workspace never inspects feature-private state to decide how a tool works: it receives typed capabilities and lifecycle events and delegates commands to the owner. Layout and focus are its only cross-tool responsibilities.

## Remote contexts

An SSH connection may provide a workspace root and terminal sessions; an SFTP connection a remote filesystem context. Shared concepts share identifiers, while transport-specific behavior stays with SSH or SFTP. Local and remote tools follow the same workspace flow when their capabilities are equivalent; differences are expressed by typed contracts, not shell-wide conditionals or duplicated workspace views.

## Shared Spaces across app instances

The session server (`labonair-host`) stores Spaces, ordered tabs, pane trees, and session references in its own `workspace.db` and is the only writer ([ADR 0007](adr/0007-server-authoritative-workspace.md)); the app is a client (`ServerWorkspace`, [host-protocol.md](host-protocol.md)). Space and tab identities are durable UUIDs; each app window has a random instance ID. Inside a tab, panes and splits are identified by the integer ids of the stored pane tree (the tab payload is the pane group itself: title, pin state, tree; ids are unique within the tab and the server mints new ones as `max + 1`). Pane ids of a running window are a per-process counter, so a window keeps a per-tab map between the two (`PaneIdMap`, `labonair_layout::tree_sync`), built when the tab is restored and extended as panes appear. A stored tree has no focused pane: focus is per window. GPUI entities and presentation state stay local to each process.

- Startup connects to the server (starting it if needed) and claims the most recently used unclaimed Space. If every Space is leased, the server creates an empty Space carrying the most recently used Space's project identity. The Spaces picker is the explicit join path for a Space another instance uses. If the server cannot be reached the Workspace comes up without tabs and the "Session server unavailable" notification offers `Retry`; there is no local fallback.
- A lease is bound to the window's connection: it is held while the connection is open and released when it closes (clean quit sends the last commit first), so there is no renewal, expiry or reaping in the app. Every commit carries the expected Space revision; a stale commit is rejected, the window reloads the Space and commits what is left.
- Changes go through the server only, in two ways.
  - **Tab actions** (new local terminal tab, new SFTP tab, and for tabs the server stores close, move by drag, rename of a terminal tab, pin/unpin) are queued per window as typed intents (`tab_intents.rs`) and change nothing locally: the window sends one intent at a time, resolved into `WorkspaceChange`s against the newest snapshot, waits for the push of its commit, and then reconciles its open tabs with that push like for any other client (a closed tab is closed, a renamed or pinned tab is updated in place, a moved tab is reordered; no view is rebuilt). A new terminal tab first creates its session in the server, then queues `AddTab` with that session in the payload; the push opens the tab, adopts the session this window just created (no second attach) and activates the tab (`pending_activation`). A new SFTP tab queues `AddTab` with its host; the push opens the browser's connection and activates the tab. A stale revision (`WorkspaceConflict`) reloads the Space and sends the same intent once more; a second failure shows a notification and drops it.
  - **Pane actions** on such a tab (split of a local terminal or editor pane, close pane, move or swap within the tab, divider resize and reset) are queued the same way as `TreeIntent`s that name panes by their stored ids; the server applies them with the layout operations and the push changes the tab in place (the new pane gets focus when its push arrives; a split's shell is started first and adopted by the push). A divider drag is shown locally while the pointer moves and its final sizes are sent when it is released. A pane action is taken this way only when every pane of the tab is stored (a pane only this window has would be lost); the remaining pane actions (splits of SSH and SFTP panes, which open a connection with prompts, splits made by automation commands, moves between tabs, detaching a pane) change the open tab directly. Tabs that exist only in this window (transient kinds, tabs not yet committed) and every action while the server is unreachable change the open tabs directly.
  - **Leaf state** of a stored leaf (an editor's file and cursor, a terminal's directory) goes out as `SetLeafState` when the leaf changed in this window since it was last seen (never merely because the stored copy differs, so two windows showing one leaf do not overwrite each other), after a 300 ms debounce, one intent per leaf (a newer one replaces one still waiting).
  - **Everything else** (SSH and editor tabs, tabs opened by commands, the direct pane actions above, pane labels, Space name and identity) still changes the open tabs first: the window captures its open tabs after the change (short debounce), sends the difference as typed changes (`AddTab`, `RemoveTab`, `MoveTab`, `UpdateTab`, `RenameSpace`, `SetIdentity`; a leaf the server has is captured with the server's state, since leaf states travel as intents) and the push of that commit equals what it sent, so it changes nothing. Editor tabs stay direct because their callers use the editor right after opening it (jump to line, preview, diff); SSH tabs because the connection prompts before a tab exists; automation commands because they return pane ids at once.
  - A tab another client added or closed is opened or closed here and a remote order or Space name wins unless it is the window's own echo. A tab another client changed is followed in place: the pushed tree is compared with the one the tab last followed by pane id, so panes of unchanged leaves keep their views (editor buffers, terminal emulators, scroll, selection), only new leaves get views, removed leaves lose theirs, and sizes, axes, order and labels are taken from the tree; a leaf whose file, session or host changed gets a new view. A pane that exists only in this window and was not stored yet is dropped with a notification. There is no polling. The active tab per Space is a local file (`workspace/active-tab-<space>`). Pinned state is part of the stored tab.
- The Space catalog is pushed (`WorkspaceSpacesChanged`) to every window on any change: create, delete, rename, tab changes, participants joining, leaving or disconnecting. The Spaces popover and the Tabs sidebar list the saved tabs of every Space: tabs of a Space this window has not joined are read from the server without joining it (`WorkspaceReadSpace`, no lease) in the background, cached per Space revision and re-read when the revision changes. Activating such a tab joins its Space and selects the tab. Closing a Space this window has not joined deletes it on the server (`WorkspaceDeleteSpace`); a Space another window holds is refused and the window shows the error, so close it from the window that holds it or have that window leave first.
- Scrollback files are removed by the app only when the server reports no stored tab of any Space referencing the key and no live host session owns it (`WorkspaceScrollbackRefs`).
- Tab order and pane structure synchronize across participants. Active tab, focus, window geometry, terminal size, selection, search, and scroll stay local. Shared Editor tabs do not synchronize unsaved buffers or cursors.
- `general.sessionRestore` (default `true`; an explicit `false` in a user file is kept) controls restoration after the final live lease and does not disable sharing while instances are open. When disabled, releasing the final lease clears the shared Workspace records, and so does a startup claim that finds no live lease (`purge_workspace_state` in `crates/workspace-storage/src/lib.rs`, called by the server on release and claim); Host sessions follow [ADR 0008](adr/0008-session-lifecycle-and-restore.md) (a session lives as long as its pane): when the host process itself dies or is restarted, it recreates its local terminal sessions from `sessions.json` (same pane key, last directory and size, a fresh shell) only when the claimed `restore` value is `true`, and panes attach to their recreated session by that key. `Shutdown` and Kill Session never restore. The value is sent with the startup claim (`Workspace::connect_session_server`), so toggling it applies on the next start (see [settings.md](settings.md)).

## Public ids and pane labels

Commands name items as `space:<uuid>`, `tab:<uuid>` and `pane:<uuid>` ([ADR 0005](adr/0005-commands.md)); a pane's UUID is minted by the window on first use and lasts for that process (the stored identity of a pane is its tree id); a pane target may also be a label. Labels are optional pane state of `labonair-workspace`, replace the pane's title, need not be unique and are stored as the optional `label` of a persisted pane leaf (shared record and v3 snapshot; older data reads unchanged). Without the session server, `space:` targets are `unavailable` and tab/pane ids last for the process lifetime (the local snapshot is no longer written). With it, only the Space open in the window can be targeted.

## Quit confirmation

With `general.serverLifetime` = `tiedToApp`, a live session and `workspace.confirmQuitWithActiveSessions` on, closing the window or `Quit Labonair` opens an overlay dialog with `Quit anyway` / `Cancel`. The decision is `session_lifecycle::quit_needs_confirmation`; no timers.

While a remote edit holds changes the server has not accepted, the same dialog names the files and opens for window close, `Quit Labonair` and `Terminal: Quit and Stop All Sessions`, whatever the settings.

## Pane model ([ADR 0002](adr/0002-panes-and-shell-chrome.md))

A workspace tab is a pane group: a `WorkspaceLayout` whose leaves are `PaneId`s of any `PaneKind` (Terminal, Editor, Sftp, GitGraph, Diff, Onboarding; a tab carries the same enum). The model is pure data, split into four GPUI-free modules:

- `pane_kind` — `PaneKind` (icon, label, singleton/split policy), `PaneMeta`, `PaneMetaStore`. Singleton kinds (git graph, diffs, onboarding) cannot split but can move; opening one again focuses the existing pane (`find_singleton_tab`).
- `pane_ops` — strict split, close (survivors keep ratios), move to a `DropZone`, swap, detach, `insert_subtree`, `normalize` (splice same-axis nesting, promote one-member axes, repair flexes, flex floor), `validate`. Inserting beside a same-axis sibling equalises that axis; `normalize` alone never discards a manual resize.
- `tiling` — pixel geometry: `solve` partitions a container into pane rectangles and gap strips (resize handles sit in the gap); `smart_split` splits along the target's longer side (tie: stacked) and refuses with `SplitRejection::NoRoom` when any pane would fall below 240x120 px (an already-too-small, non-shrinking pane never blocks); `neighbor`/`cycle_focus`; `drop_zone` (outer 25 % edge bands vs. centre); `AxisGeometry::boundary_fraction` for resize.
- `pane_group_naming` — tab label (`"<active> +N"` or custom title), kind icon vs. generic panes icon, hover-list data.

**Live integration.** `Workspace` keeps one `WorkspaceLayout` per tab (a non-terminal tab is a single pane whose id is the tab id) and a `PaneMetaStore`; tab, pane, and axis ids come from one counter (`pane::next_id`). Per-pane resources (views, sessions, editor bindings, dirty state) are keyed by pane id, so moving a pane moves its resources with it. Modules:

- `pane_items/{terminal,editor,sftp,singleton}` — one adapter per kind (`pane_spec`, `pane_body`, `focus_pane`, `spawn_pane_clone`, teardown). Clone semantics: terminal = new shell in the same cwd (SSH pane = new connection to the same host; no channel multiplexing, so password hosts ask again; failures go to the notification center, never a silent local fallback); editor = a second *view group* of the same editor-owned document (`EditorView::add_group`: shared buffer, history, dirty state; independent selection, scroll, folds; the group that is the editor's focused one hosts the interactive text area, others a read-only mirror until clicked); preview/SFTP = new instance at the same location.
- `pane_view` — renders the tree with flex (siblings share `extent - gaps`, identical to `tiling::solve`), gap-aware resize handles, `pane_frame` + `pane_bar` on every pane (fill and header entries come from `pane_registry`), zoom overlay, `DraggedPane` payload (the title pill is the drag source; `PaneDragChip` ghost shared with tab drags). Each pane has key context `Pane`.
- `pane_actions` — split (`Right`/`Down` fall back to the other axis when out of room, `Left`/`Up` do not), close (last pane closes the tab; a dirty editor asks only when it is the last view of its document; focus goes to the spatial neighbour), focus by direction/cycle, zoom, move (swap), `sync_tab_kind` (tab kind follows its first pane).
- `pane_menu` — Tab context menu entries Split Right, Split Down (disabled with reason for singletons), Move Pane to New Tab, Close Other Panes (keeps a pane that is the last view of a dirty document, and says so), backed by `pane::SplitRight`, `SplitDown`, `MoveToNewTab`, `CloseOthers` commands registered by the workspace provider.
- `zoom` — runtime-only per-tab zoom. Zoom keeps the tree laid out and replaces the zoomed pane's slot with an empty frame; the pane is painted once as an overlay so siblings never resize. The body is inset by the frame corner's sagitta in the comfortable layout so square content stays inside the rounded frame.
- `tab_hover`, `pane_dnd`, `pane_drop`, `session_io` — below.

**Drag and drop.** `pane_dnd` is pure: zone hit-testing on solved rectangles (`tiling::pane_drop_target`; a gap hits nothing, the pane bar counts as centre), highlight rectangle (`tiling::drop_preview`), guard (`drop_allowed`: same Space only, no tab onto itself, a pinned tab is never merged away) and plans computed on clones so a rejection changes nothing:

| Payload | Target | Result |
|---|---|---|
| pane | pane zone, same tab, edge | `move_pane` semantics: re-inserted next to target, `NoRoom` checked |
| pane | pane zone or bar, same tab, centre | the two panes swap |
| pane | tab block of another tab | detached (source tab closes only if it had one pane), smart split of that tab's focused pane |
| pane | empty strip / sidebar area | detached into a new tab at the end of its Space (`plan_detach`); a lone pane is a no-op |
| tab | pane zone, edge | whole pane group merged as nested axis (`insert_subtree`), source tab removed |
| tab | pane zone or bar, centre | same, along the target's longer axis, other axis as fallback |
| tab | tab block | reorder (`TabStore::reorder`; pinned and Space guards unchanged) |

Feedback: every hover dry-runs the plan on throwaway ids (`DropHover::verdict`, `tab_join`), repeating only when pane or zone changes: a fitting drop highlights in the primary colour, one below the 240x120 px minimum in the warning colour with "No room", a no-op gets no highlight. Resting a drag 500 ms on another tab block of the same Space opens it (`tab_drag_spring`; the active tab, the drag's own tab, and other Spaces never spring). Hover-list rows are `DraggedPane` sources.

`pane_drop` owns hover state (`PaneDnd`), registers typed `on_drag_move`/`on_drop` handlers (`DraggedPane` and `DraggedTab` on the pane area, `DraggedPane` on tab blocks and the strip), paints the zone overlay, and applies a plan: layouts of both tabs, `SshTab.tab_id` of moved panes, `sync_tab_kind`/`sync_tab_dirty` for both tabs (a lone non-terminal pane also sets title and path), zoom of both cleared, then the target tab is selected and the moved pane focused. An emptied source tab is removed without retiring any pane. A rejected move is reported through the notification center. Handlers carry no occluding hitbox and the overlay is input-transparent, so `ExternalPaths`/`DraggedPaths` drops still reach terminals and editors. Esc during a drag is handled in the capture phase on the workspace root (`cancel_drag_on_escape`; GPUI 0.2.2 only cancels on mouse-up). Tab strips scroll while a drag is near an end (`edge_scroll`, pointer-driven, no timer). A zoomed tab accepts no drops.

**Hover list (`tab_hover`).** `HoverIntent` is a generation counter: each enter/leave bumps it; a delayed open (350 ms, 80 ms when another list is open) or close (220 ms grace) acts only if its generation is current. One shared `PresenceSlot` renders a `popover_with_exit` of `ListItem` rows (`pane_group_naming::pane_list`); a click runs `activate_pane`. `hover_list_allowed` suppresses it while a context menu, popover, rename, dialog, or drag is active. Tabs with two or more panes show it instead of the tooltip.

**Session v3.** `session_v3` defines the snapshot: a tab is `{title, tree}`, a leaf is `{kind, state}` with state as opaque JSON decoded per kind (`PaneState`: terminal, editor, SFTP; transient kinds are not persisted). `restore_tree` mints fresh runtime pane ids (and returns the map from the stored ids; `restore_tree_with` reuses ids a tab already follows), drops unknown/invalid leaves and anything the caller's `keep` check rejects (missing file or host), and collapses the tree around them. Editor panes of one file in one tab restore as one document with several view groups; every editor pane carries its editor-owned recovery payload so a dirty background editor survives window close. SSH panes reconnect eagerly, one connection per pane behind its own loading screen. User file contents are never discarded by layout recovery.

## Session restore and program resume

This document describes what Labonair restores from workspace state and what
the OSC 7577 Program Resume implementation currently supports. Layout restore
recreates panes; it does not imply that a foreground process is restarted.

### Layout restore matrix

| State | Result | Evidence / limit |
|---|---|---|
| Tabs and spaces | Restored when session restore is enabled; invalid or empty tabs are dropped. | `session_v3::capture_then_restore_preserves_shape_and_skips_transient_panes` |
| Split tree and ratios | Restored from the serialized tree. If a pane is dropped, remaining flex weights are renormalized; malformed weights become an even split. | `session_v3::capture_then_restore_preserves_shape_and_skips_transient_panes`; `session_v3::restore_drops_bad_leaves_and_collapses_the_tree` |
| Active tab, space, and pane | Restored when the referenced item survives validation; otherwise a surviving item is selected. | `SerializedTree::capture` stores the active pane |
| Working directory | Saved for local terminals and used when creating their replacement shell. Missing/unusable directories are handled by the terminal spawn path and may fall back to the shell default. | `session_v3` terminal state round trip; native shell startup is not visually verified here |
| Pane labels | Restored for surviving panes. | `session_v3::pane_labels_round_trip_and_old_leaves_load_without_one` |
| Terminal scrollback | Persisted by the host under the pane tag and replayed into a fresh shell when the session is recreated ([ADR 0008](adr/0008-session-lifecycle-and-restore.md)). SSH scrollback is not saved. | `session_io::snapshot_tab`; `terminal-host::ServerSession::persist_scrollback` |
| Editor tabs | Existing files are restored; editor-owned snapshot data carries view state and unsaved-buffer recovery. Missing files are dropped. | `session_io` restores editor-owned state |
| SFTP tabs | Restored only when the referenced host still exists; reconnect behavior is handled by the SFTP owner. | `restore_tree` caller host validation |
| Pane zoom | Not restored. Zoom state is runtime-only and starts cleared after restart. | [Pane model](#pane-model-adr-0002); `workspace::zoom::toggle_zooms_moves_and_ends` covers runtime behavior |
| SSH terminal panes | Reconnect eagerly when the saved host still exists; missing hosts are dropped. A live hosted SSH session is reattached by its stable SSH session tag. Password prompts may recur. | `session_v3::single_ssh_terminal_keeps_its_host`; `session_io::restore_hosted_ssh_pane`; connection establishment is not visually verified here |
| Foreground process | The PTY child is owned by the host and survives an app crash; the pane attaches it again. After a host restart the shell is fresh; a known agent program (`terminal.resumeCommands` overrides the built-in table) is resumed by typing its resume command once ([ADR 0008](adr/0008-session-lifecycle-and-restore.md)). Reports are never executed. | `workspace::resume::decide`; no crash-survival test |
| OSC 7577 report records | Host reports are stored privately and can be listed/cleared while their pane's host session is active. The host cleans records when a pane is deliberately removed; they do not survive a host restart. | `terminal-host::resume_storage`; host integration test `osc7577_report_is_private_persisted_listable_and_clearable` |

### Program resume status

OSC 7577 revision 0.5 reports are authenticated in `labonair-terminal-core`; the rules are in [ADR 0013](adr/0013-program-resume-reports.md). Each local PTY gets its own fresh token, never sent over SSH or through the host protocol. Reports are sensitive requests, not execution authorization: the trust evaluator (`terminal.resumeRules`, user-only) is a pure decision function that restore does not consume, so no report launches a program.

`labonair resume report` emits an authenticated report from the current local PTY. `labonair resume wrap -- PROGRAM ARG...` reports the program, replaces the wrapper with it to preserve the PID, and strips `OSC7577_TOKEN` before the program starts; `scripts/resume-wrap PROGRAM ARG...` is a shell entry point. `labonair resume list` (argv omitted) and `labonair resume clear` address reports attached to live host sessions.

Claude Code command hooks have no controlling terminal and cannot open `/dev/tty`; the `terminalSequence` hook output is restricted to OSC 0/1/2/9/99/777, not OSC 7577. A SessionStart hook therefore cannot use `resume report`; `resume wrap` works for any program.

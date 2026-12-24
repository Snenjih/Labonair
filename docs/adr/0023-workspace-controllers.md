# ADR 0023: Workspace composes owned controllers

## Status

Accepted

## Context

`Workspace` (`crates/workspace/src/workspace.rs`) had grown to over 6000 lines and more than 110 fields: docks, Spaces, SSH attach, SFTP events, remote edits and editor views were all fields and methods of one type, so every change touched one file and every method could reach all state.

## Decision

1. **One responsibility, one controller.** `Workspace` is the composition and render root of the window. A responsibility that owns state and behavior of its own is a controller struct in its own module; `Workspace` holds it in one field and keeps no copy of its state.
2. **Controllers are plain structs owned by `Workspace`.** Operations that need the window (notify, spawn, emit) take `&mut Context<Workspace>`; they read other `Workspace` state only through arguments, never through a stored back-pointer.
3. **Callers address the controller.** Call sites use `workspace.docks.…`; `Workspace` has no forwarding method for an operation a controller owns.
4. **Cross-controller reactions** go through the typed `WorkspaceEvent`s or an explicit argument, not through shared fields.
5. **Docks controller.** `docks::Docks` owns the three `Dock`s, the `PanelRegistry`, the primary edge, the Tabs sidebar panel handle, the open/close reveal state and the debounced layout persistence (`layout`).
6. **StatusItems controller.** `status_items_state::StatusItems` owns the status-bar item registry and its persisted placements (`hidden`, `reload_placements`, `set_placement`, `show`); `set_panel_toggle_visible` is the single write path for panel-toggle visibility. Both bump `StatusBarLayoutTick` after the write lands.
7. **SpacesUi controller.** `spaces_state::SpacesUi` owns the interaction state shared by the Spaces popover and the Tabs sidebar: the picker and actions-menu surfaces and their focus handles, collapsed spaces, the inline rename target, the new-space search field, the Recent Projects MRU (`record_recent`, `filtered_recent`) and the Space removal awaiting confirmation. The Space catalog stays in `SpaceStore`.
8. **SharedState controller.** `shared_state::SharedState` holds this window's reconciliation state with the session server's Workspace API (held-Space base, `SharedSync`, per-tab pane sync, saved-tab reads, the `Phase` of the window (starting, ready, releasing), the pending bootstrap/join state and the `transition_pending` flag), the pane intents awaiting the server's push (`pane_focus_after_push`, `awaited_pane_splits`, `resize_pending`) and the background-host session lists of the restore pass (`RestoreAlive`: not fetched, fetching, fetched). Behavior stays in `shared_workspace`.
9. **Closing controller.** `closing::Closing` owns the closes waiting for the close dialog (`queue`, `prompt`, `resolve`, `cancel_all`), the open quit confirmation and the recently closed tabs offered for reopening. Behavior that closes panes and tabs stays in `close_commands` and `tab_commands`.
10. **AgentAttention controller.** `agent_attention::AgentAttention` owns the keep-awake assertion and its cooldown deadline, the Dock badge, the pane each agent notification targets and the periodic agent sync task. The caller passes what it read from settings and panes (`sync_keep_awake(cooldown, agent_working)`).
11. **StickyRoots.** `active_location::StickyRoots` remembers the last Explorer target and local cwd for focused panes that report neither; only `active_location` reads and writes it.
12. **ResumeQueue.** `host_sessions::ResumeQueue` holds the panes whose lost session resumes on the next render and whether a server reconnect was already requested; `next_step(server_down)` returns the typed `ResumeStep` the caller acts on.
13. **PaneUi.** `pane_ui::PaneUi` holds the window-local, runtime-only interaction state of the pane area: zoom, the fresh-pane fade-in, drag-over, hover pointer, measured pane bounds, enter/move/leave motion and the stacked-icon recency.
14. **TabStripState.** `tab_strip::TabStripState` owns the strip's scroll handles and drop marker, the tab context menu, the new-tab dropdown with its submenu, the tab being renamed and the pane-group hover list.
15. **Service handle groups.** `remote_services::RemoteServices` holds the injected SSH and SFTP service handles; `editor_services::EditorServices` holds the Editor-capability handles injected into every `EditorView` (Git bridge, language-service runtime, language servers) and the per-Space diagnostics projection; `window_corner::WindowFrame` holds the lent window chrome and this frame's corner inset. They own handles and per-window state only; behavior reads them through `self.<group>`.
16. **SshUi.** `ssh_ui::SshUi` holds the SSH-facing entities (connect prompt, port forwards), whether the connect prompt was shown at the last render and the connection-event bridge.
17. **ProjectDiffState.** `project_diff_state::ProjectDiffState` holds the lazily created Diff view, the repository and host it shows and the "Select for Compare" mark; `git_diff_commands` is its behavior module.
18. **Command ownership.** Workspace registers the commands that orchestrate its own panes, tabs, docks and editors (`git_diff_commands`, `tab_commands`, `pane_commands`, ...). Owner crates (`labonair-git`, `labonair-sftp-ui`, `labonair-panel-scm`) cannot depend on `labonair-workspace` (`scripts/crate-graph.toml`), so they contribute descriptors and typed hosts where the handler needs only a narrow contract: `SftpCommandHost` is that contract for SFTP, `sftp_commands` only adapts it. The Git diff handlers open and focus the singleton Diff tab, set pane anchors, open files and docks; a host trait for them would mirror `Workspace`, so they stay here with the descriptors owned by `labonair-git`. The mapping from Git state to a `ProjectDiffRequest` (`labonair_panel_scm::project_diff::request`) belongs to `labonair-panel-scm`; the handlers stay here.
19. **Behavior modules.** Behavior that coordinates several controllers and Workspace's panes and tabs stays in `impl Workspace` blocks, one module per responsibility, so no controller needs a handle on `Workspace`. Behavior modules own no state: for example the `editors` map is read by many modules by tab id, so it stays a `Workspace` field. Controllers (rules 5-16 and 17) and behavior modules are two distinct patterns. The modules:
   - `sftp_remote`: SFTP events, remote-file opening and the editor tabs on remote-edit copies.
   - `ssh_attach`: SSH connection events, connecting a host, attaching and reconnecting SSH terminal panes.
   - `editor_views`: opening files and document links, building and watching `EditorView`s, editor Git review actions, unsaved markers.
   - `construct`: `Workspace::new` as named steps (store observers, sync tasks, SSH surfaces, name inputs, editor runtime, startup restore).
   - `render`: window content, docks, empty and server-stopped surfaces, overlay layer, escape handling of prompts.
   - `space_transitions`: retargeting the active Space, switching and creating Spaces, the folder-picker requests.
   - `search_control`: which surface the search overlay drives, and the buffer, scrollback and project search operations forwarded to it.
   - `terminal_sessions`: opening terminal tabs, spawning and adopting sessions, terminal views, respawning panes, snippets.
   - `shared_workspace`: reconciling the open tabs with the session server (capture, commit, apply pushes, Space transitions); `shared_workspace/plan` holds the pure planning (`plan_changes`, `reconcile`, `SentState`) and `shared_workspace/shared_workspace_move` the queued cross-Space moves.
   - `active_location`: the active pane's location, cwd and anchor, and the filesystem, Git and Explorer roots derived from them.
20. **Remaining `Workspace` fields.** What stays a direct field is shared by many behavior modules or is the root's own: the stores and entities every module reads (`tabs`, `spaces`, `server_workspace`, `theme`, `hosts`, `host_view`, `remote_edits`, `project_search`, `project_trust`), injected service handles (`git`, `git_graph_service`, `tokio`, `transfers`, `registry`, `daemon_services`, `automation_events`, `background`, `context`), the per-tab maps read by tab id from many modules (`layouts`, `panes`, `editors`, `pane_registry`, `attaching_sessions`), the lazily created views (`git_graph`, `onboarding`), and the render root's own state (`focus_handle`, `rename_input` with its subscriptions, `pending_open`, `pending_host_confirmation`, `preview_url_cache`, `_meta_sync`, `last_project_settings_rejection_signature`).
21. **Visibility.** Methods of a behavior module are private unless another module calls them; `pub(crate)` marks the module's contract with the rest of the crate.
22. `workspace.rs` stays under the repo-wide file size limit enforced by `scripts/lint-repo.py`; new behavior goes into the owning controller or behavior module.

## Consequences

- A change to docks no longer touches `workspace.rs`; the file shrinks with each controller.
- Controller methods that spawn tasks are typed to `Context<Workspace>`, so a controller cannot be used without a `Workspace`; this is accepted until a second host exists.

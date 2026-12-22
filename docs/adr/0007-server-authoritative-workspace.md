# ADR 0007: Server-authoritative workspace and Space lifecycle

## Status

Accepted

## Context

Spaces, tabs and pane layout must survive an app crash and be shared by several app processes. Keeping layout in each app process and synchronizing it through a database poll cannot do that, and two session models (in-process and hosted) double the work.

## Decision

1. **The server is the source of truth and always runs.** `labonair-host` (the "Labonair server", [ADR 0006](0006-session-host.md)) owns Spaces, tabs, the pane split tree, ordering, titles, revisions and their persistence in its own `workspace.db`, plus all terminal, SSH, SFTP, transfer and forward state. The app is a client: it renders the server's state and sends intents. There is no in-process session host and no app-side layout authority.
2. **Two kinds of pane leaves.** *Server leaves* (terminal, SSH terminal, SFTP browser, transfers, forwards) have their live state in the server. *Client leaves* (editor, preview, git diff, settings, hosts, other app UI) are stored as opaque `{kind, state}` payloads the server never interprets. Local file and Git access stays in the app; anything over SSH/SFTP goes through the server.
3. **Intents, not state sync.** A client sends a typed intent or change; the server applies it, increments the revision and pushes the result to every client holding that Space. Clients do not write layout themselves. Per-client view state (active tab, focus, scroll, window geometry, terminal size, selection) stays in the client.
4. **Leases are bound to connections.** A client holds a Space while its connection is open; the server releases the lease when the connection closes. Each claim receives a store-generated, increasing generation, and every mutation must present it (`LeaseLost` otherwise). Several instances may hold one Space after an explicit join. There is no revision poll.
5. **`general.serverLifetime`** (`tiedToApp` | `detached`) decides only how long the server lives: with `tiedToApp` it stops when its last client quits, with `detached` it keeps running. It does not change who holds sessions.
6. **Autostart and the stopped state.** The app starts the server when it opens. While the server is not running and no tab is open, the app shows no Spaces or tabs and cannot open any; one empty state, "Labonair Server Is Stopped", offers *Start Again* and *Open Diagnostics*. The server stays outside GPUI.
7. **Shared layout core.** The pane tree and its operations live in the GPUI-free crate `labonair-layout`, used by the server and the app.
8. **Durable ids, local entities.** Space, tab and pane identities in shared state are durable UUID-backed ids (inside a tab, the integer ids of the stored tree); each app window has a random instance id. GPUI entities stay local to a process.
9. **No unsaved-buffer sync.** Unsaved editor buffers are app-local and are lost if the app dies.

10. **Remove Space deletes it for everyone.** Removing a Space deletes it on the server, whoever holds it. Every holder loses its lease. There is no separate "leave" gesture and no "Leave Space" action.
11. **Confirm first.** `space::Close` (Remove Space) asks through one `confirm_dialog` ([ADR 0016](0016-confirmation-dialog.md)) for the user, from the menu, the palette and key bindings alike; the dialog covers the Space's tabs, so unsaved editor changes and running jobs are discarded without per-tab questions. `force` skips the dialog; automation without `force` gets `confirmation_required`. Cancelling leaves the Space untouched.
12. **Tabs.** Tabs of a deleted Space close under [ADR 0008](0008-session-lifecycle-and-restore.md) (their sessions end). Tabs of a surviving Space are not removed; other participants keep them and their sessions.
13. **No Space is permanent.** After leaving, the window claims another Space with the startup rule (most recently used unleased Space, else a fresh empty one with the most recent project identity). The window is never without a Space.
14. **Removing a Space this window has not joined** deletes it the same way, including a Space other windows hold.
15. **Store contract** (`labonair-workspace-storage`, run by the server in one `Immediate` transaction): `delete_space` needs a live lease of the caller, deletes the Space whoever holds it and fails with `SpaceNotFound` for an unknown Space. `leave_and_delete_if_empty` is fenced by the exact lease (`LeaseLost` for a stale one) and returns `LeaveOutcome::{Left, Deleted}`. Deletion cascades to the Space's tabs, scrollback references, leases and change log. There are no tombstones: the Space disappears from the catalog, and the `space_delete_epoch` counter in `meta` is bumped by every deletion so a poll sees it. Ids are random UUIDs and never reused. The host pushes the catalog to the holders before it drops their lease entries, so a window that held the Space learns that it is gone and can claim another one.
16. **Other windows.** A window whose held Space was deleted sees it vanish from the catalog push, shows a "Space removed" toast, closes that Space's tabs under [ADR 0008](0008-session-lifecycle-and-restore.md) and claims another Space as in decision 13. A Space that disappears from the catalog is removed from the local list and never re-added.
17. **Local ids.** The shared id is the key. A local `SpaceId` is allocated once per shared id for the process lifetime from a monotonic counter and is never reassigned by catalog position or reused. `DEFAULT_SPACE_ID` is only the handle of the placeholder Space seeded at process start; the first claimed shared Space adopts it, and it can be closed. A catalog update never removes a locally created Space that is not yet persisted (`in_catalog == false`).
18. **Move a tab between Spaces atomically.** The host moves a tab in one SQLite transaction: remove it from the caller's leased Space and add the same stored tab, including its scrollback references, to an existing destination Space. The source lease authorizes the operation; the destination may have other participants, who receive the destination change push. Both Spaces advance one revision and receive their own change-log entry. The requesting window then joins the destination. A tab with an unsaved editor buffer cannot move until it is saved.
19. **Space display order.** The host stores a catalog position for every Space, independent of last-used recency. A client holding any Workspace lease may move a Space to a catalog position; the host compacts positions and broadcasts the ordered catalog. Startup Space selection continues to use last-used recency.

## Consequences

- Layout and sessions survive an app crash or quit while the server runs; restore after a server restart is [ADR 0008](0008-session-lifecycle-and-restore.md).
- The host protocol carries workspace intents, snapshots and pushes ([../host-protocol.md](../host-protocol.md)).
- Development needs the server binary built (`scripts/dev.sh`, see `../release.md`).
- A closed Space stays closed.
- Leaving and the follow-up claim are two transactions; a crash between them leaves no lease, and the next start claims as usual.
- A Space another window is viewing can be deleted from under it; that window moves to another Space.
- A tab move cannot leave the tab in both Spaces or in neither Space, even if the app disconnects after the host commits it.
- Space display order is shared by clients and does not change startup recency.

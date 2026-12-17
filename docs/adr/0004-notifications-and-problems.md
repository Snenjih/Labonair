# ADR 0004: Notifications and the problem registry

## Status

Accepted

## Context

User messages need one retained record and one selected transient presentation: in-app toast, OS notification or the blocked-surface screen.

## Decision

1. `labonair-notifications-core` is the single owner of retained notifications. A notification may opt into transient presentation with `toast_for(d)`; the duration only opts in. In-app toasts live `TOAST_DURATION` (15 s), at most `MAX_TOASTS` (3) are visible, and the retained record and its actions stay in the dropdown after the toast expires or is closed. Toast timers never change unread state or retention. Producers without transient opt-in appear only in the dropdown.
2. `labonair-notifications` owns transient presentation policy, the toast renderer and the statusbar dropdown. `workspace.notifications.delivery` selects an in-app toast or one OS notification for each newly published transient notification; System has no in-app fallback. Toasts use one of six user-selected window anchors, with `bottomRight` as default and bottom anchors above the statusbar. The shell composes the notification-owned toast overlay at the app root, using the `palette.radius.lg` token.
3. The dropdown groups errors and warnings under Problems and everything else under Activity, with an expanding search control, an icon-only clear-all action and severity cues.
4. Actions are data-only. An action may carry a typed external-URL target that the notification UI opens; every other action returns its stable action ID to the owning module.
5. After a successful first publish of a branch, Source Control reads the `origin` URL through `labonair-git::GitService::remote_url` and, for a recognized GitHub remote, publishes a success toast with an Open PR action to `/pull/new/<branch>`. Other remotes get the toast without the action.
6. `labonair-transfers-ui` publishes a retained success or failure toast with a `Show transfers` action for a terminal transfer state only while its queue is closed. The queue stays the sole owner of job state, progress, conflicts and recovery.
7. The Explorer keeps the destination of a file-operation notification by notification ID. Its `Open destination` action emits `ExplorerEvent::OpenDestination`; the shell forwards it to Workspace, which opens the Explorer dock.
8. macOS OS delivery uses `UNUserNotificationCenter` from `labonair-notifications` (`os_notify.rs`), so notifications carry the bundle identity and icon. Authorization is requested on first delivery. Unbundled runs skip delivery without an in-app fallback. A click brings the app to front; an opaque `SystemNotificationTarget` string is passed to the handler registered with `set_os_click_handler`, which the shell maps to tab, pane or file navigation. The typed target is held through registry insertion and copied into the OS request only when insertion succeeds; the retained notification record does not store it. Producers never call this adapter directly.
9. Linux and Windows have no native delivery; the System choice is unavailable there.

10. **A problem is registered, not rendered by its raiser.** The GPUI-free crate `labonair-problems` owns a `ProblemRegistry`; every problem kind is a `ProblemSpec` (id, `Severity`, `Disposition`, title, default detail, actions, `has_log`). Raisers call `raise(spec, subject, detail)` and `resolve(spec, subject)` and never build UI or notification text. Owner crates register their specs at startup; the composition root wires registration. `labonair-problems` knows no product module.
11. **Two dispositions.** `Blocking`: the surface cannot continue; the problem attaches to its `Subject` (`Pane`, `Tab` or `App`) and the subject renders the problem screen in place of its content, with no toast. A subject has at most one active blocking problem (higher severity, then newer, wins). `Transient`: the surface still works; the registry turns the problem into one Notification with the spec's actions and a dedupe key. A blocking problem for a tab that is not visible is the tab's attention marker, not a toast.
12. **One screen form.** The UI-kit `state_screen` is the full-surface form (`state_bar` stays for offers and choices): an optional **thumb tile** (small, dimmed, read-only preview of what the surface last showed, bottom-aligned, fixed height), the status block (severity icon, title, detail, raw error in a monospace block), the **actions**, and a collapsed **log accordion**. Prompts that need input (trust, password, passphrase, 2FA, hop prompts) are part of the screen body; their state stays owned by Workspace.
13. **Actions are data.** A spec's actions are owner action ids; the screen renders them and the owner handles them. Retry, Edit host, Show log, Close pane, Resume session, Restart host, Reconnect and Open diagnostics are shared definitions.
14. **Blocking specs.** SSH connect states (connecting, trust, auth, passphrase, error), SSH lost and closed, the host link states of [ADR 0006](0006-session-host.md) (reconnecting, detached, host stopped, session ended, incompatible), SFTP connection unavailable, session server stopped and background session host unavailable. `Subject::App` problems (server stopped) are shown by each surface that depends on the server through a derived problem; the status-bar chip only indicates and opens diagnostics. Editor banners and the resume offer are not problems.
15. **Failures are transient specs.** Failure or degraded-state notifications are registered transient problems, so id, wording, severity and actions live in one table per owner crate; plain success or info messages stay ordinary notifications.
16. **Link screen behaviour.**
   - `Reconnecting` becomes visible only after 400 ms; other phases show at once.
   - The thumb tile is the visible grid of the pane's emulator taken once when the screen appears; if it is blank and the pane has a restore key, it is the tail of the persisted scrollback for that key (at most 40 lines, plain text, read once off the UI thread). There is no per-frame work.
   - The Workspace client follows the `Link` of [ADR 0006](0006-session-host.md): a lost host enters `Failed` at once and raises the server problem once; a returning host is claimed again. Later failed requests raise nothing.
   - While no host is connected, the link owner of [ADR 0006](0006-session-host.md) looks for one every 2 s without starting it; when it appears the client attaches every pane again, rebinding by restore key ([ADR 0008](0008-session-lifecycle-and-restore.md)) or reporting the session gone. A host that crashed while the app was using it is started again by the link owner, at most 3 times within 60 s.
17. **Resume a lost session.** A pane in `SessionLost` (host running) is resumed, not restarted: "Resume session" starts no host, replaces the pane's session with a new shell in the pane's last directory and replays its persisted scrollback; it runs automatically once when the link enters `SessionLost`, and the screen with the action stays if it fails. `HostStopped` offers "Start host + resume session", the only state that starts a host; if the restarted host restored the session by key, the pane reattaches and no shell is created. Every pane respawn replays the old scrollback id.

## Consequences

- Toast content is derived from the retained record; there is no second message store and no feature-local duplicate surface.
- Real OS delivery and click routing work only from a bundled app and are not covered by automated tests.
- Git remote lookup is part of the typed Git capability and works for local and SSH repositories.
- One event produces one surface; a new problem kind is one spec plus one `raise` call.
- The preview of a pane restored from disk is plain text: colors and cursor are not reproduced.
- A shell resumed after a lost session is a new process: history, variables and running programs are gone; scrollback and directory remain.
- One lock check every 2 s per process while no host is connected; one ping every 10 s while one is.

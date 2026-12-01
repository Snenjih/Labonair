# 0026: Session lifecycle: close, quit and orphans

## Status

Accepted

Relates to: [0009](0009-detached-session-host.md), [0010](0010-shared-workspaces-and-multi-client-detached-sessions.md), [0011](0011-actionable-notification-presentations.md), [0025](0025-async-host-control-contract.md)

## Context

In detached mode a closed terminal tab only detached its view, so every closed tab left a running (or exited) session in the host. Startup then opened every unclaimed session as a tab without asking, although ADR 0009 says such sessions are "offered". Closing a tab neither ended its shell nor was it explained anywhere; exited sessions lingered up to 24 h until someone acknowledged them.

## Decision

Closing a hosted terminal tab or pane ends its host session when no other view or Space references it. Quit, crash and window close only detach.

| Event | Condition | Result |
|---|---|---|
| Close tab/pane (not hosted) | | Local session ends (unchanged) |
| Close tab/pane, hosted | another view attached (`attached_count` > 1) | detach |
| | exited, last view | acknowledge (session removed from the host) |
| | live, a persisted tab of another Space (or another tab) references its pane tag | detach |
| | live, a foreground job runs | confirm (existing close-confirmation dialog), then kill |
| | live, nothing else holds it | kill |
| Remove a shared tab because a peer closed it | as for "close" | as for "close" |
| Switch or close a Space, restart a pane | | detach (the Space or pane keeps its reference / reuses the session) |
| Quit, crash, window close, `close_all` | | detach; an exited session whose last view leaves is acknowledged |
| `Terminal: Quit and Stop All Sessions`, explicit kill in Manage Terminals | | kill (unchanged) |

- **Reference rule.** "Referenced elsewhere" is answered by Workspace storage: `WorkspaceStorage::scrollback_key_referenced_outside(pane_tag, space, tab)` reads the existing `scrollback_refs` table (read-only, no schema change) and ignores the closing tab's own row. Workspace asks it off the UI thread after the view detached and then ends the session through `HostControl::kill` (ADR 0025); a failed lookup keeps the session. The decision is the pure `session_lifecycle::close_action`.
- **Confirmation.** The existing close confirmation (tab and pane) also appears when closing would kill a foreground job in a hosted session, regardless of `confirmCloseTerminalTab`. It assumes nothing else references the session, so it may ask once more than strictly needed, never less.
- **Exited sessions.** The last view of an exited session leaving (close, quit, window close) acknowledges it in the host. A restored pane whose session is gone replays scrollback as for any missing session.
- **Orphans.** Host sessions that no pane of this window holds, nobody else is attached to and no persisted Space references are orphans. At startup (and after joining a Space) exited orphans are acknowledged; live orphans are never opened silently but handled by `terminal.orphanSessions`:
  - `ask` (default): one actionable notification, "N background sessions found", with actions Open (open all as tabs) and Manage (open `See / Manage Terminals`), deduplicated and offered once per start.
  - `open`: open every live orphan as a tab (the former behavior).
  - `ignore`: no prompt; exited ones are still acknowledged.
  `Terminal: Recover Background Sessions` opens every live orphan. `See / Manage Terminals` labels sessions without a tab in this window and without other clients "orphaned (background)".

## Consequences

- No more accumulating sessions from closed tabs; exited sessions disappear with their last view.
- Closing the last view of a session another Space references still leaves it running; it is found again when that Space is opened.
- Two windows closing the same session at the same moment can both detach and leave an orphan; the next start offers it.
- Closing a Space (`close_space`) still only detaches its sessions; they become orphans (offered, not killed).

## Relation to earlier ADRs

This ADR supersedes, without editing those Accepted ADRs; the docs reconciliation edits follow separately:

- ADR 0009, decision 9: "Closing a detached terminal view only detaches that client" and "A hosted session is ended through an explicit global kill or its existing exit/acknowledgement lifecycle" (closing the last unreferenced view now ends it; exited sessions are acknowledged by the last view).
- ADR 0009, Implementation notes "Lifecycle in the registry": "`TerminalRegistry::close` removes the local view and detaches a hosted session" as the complete close behavior (Workspace now follows `close` with a kill when the rule above says so; the registry itself is unchanged), and "closing the tab detaches that view" in the SSH note.
- ADR 0009, Implementation notes "See / Manage Terminals": "closing through its pane detaches that view".
- ADR 0009, decision 8 and Restore note: "unmatched sessions appear in a 'Recovered sessions' picker" / "offered once at startup": clarified; the code opened them silently, now they are offered by notification (or opened per `orphanSessions`).
- ADR 0010, decision 9 "Close and quit retain their distinct meanings": "Closing a shared tab removes its Workspace reference for every participant" still holds; what it implies for the host session (stays alive) is replaced by the table above.

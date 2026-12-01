# 0027: Space lifecycle: leave and delete

## Status

Accepted

Relates to: [0010](0010-shared-workspaces-and-multi-client-detached-sessions.md), [0022](0022-single-data-dir-provider.md), [0026](0026-session-lifecycle-close-quit-orphans.md)

## Context

"Close Space" only removed the Space from the window's local list. The store had no delete operation, so the next 200 ms catalog poll saw a longer catalog (`spaces.len() != summaries.len()`) and re-added the Space. The window kept its lease on the Space it "closed", and `close_space` closed every tab without confirming unsaved editor changes. Local `SpaceId`s were assigned by catalog position (`DEFAULT_SPACE_ID + index`), so they changed whenever the catalog changed, and the "permanent default" Space was merely the first catalog entry.

## Decision

**Close Space = leave, and delete when empty.**

1. Closing a Space leaves it for this window (the window's lease is released). If no other participant (live lease) remains afterwards, the Space is deleted; otherwise it survives unchanged for the others. There is no separate "delete" gesture and no "Leave Space" action: one rule.
2. Unsaved editor changes (and foreground jobs, per ADR 0026) in the Space's tabs are confirmed first through the existing close confirmation, for every affected tab. Nothing is closed or left until all are accepted; cancelling leaves the Space untouched.
3. Tabs of a deleted Space close under ADR 0026 (their hosted sessions end when nothing else references them). Tabs of a Space that survives only detach; they are not removed from the shared Space, so other participants keep them.
4. After leaving, the window claims another Space with the startup rule (most recently used unleased Space, else a fresh empty one with the most recent project identity). The window is never left without a Space, and no Space is "permanent".
5. Closing a Space this window has not joined deletes it only when nobody holds a live lease on it; otherwise it is refused with a notification (the Space is open in another window).

**Store contract** (`labonair-workspace-storage`):

- `leave_and_delete_if_empty(lease, now) -> LeaveOutcome::{Left, Deleted}`: one `Immediate` transaction. Fenced by the exact lease (`LeaseLost` for a stale or expired one). Deletes the lease, reaps expired leases, and deletes the Space when no live lease remains.
- `delete_space(lease, space_id, now)`: requires a live lease of the caller; the Space must be the caller's own or have no other live lease, else `SpaceOccupied`; unknown Space is `SpaceNotFound`. Deleting removes the Space row and, by foreign-key cascade, its leases, tabs, scrollback references and change log.
- **Deletion visibility.** No tombstone rows. `list_spaces`/`load_spaces` no longer contain the Space, `probe`, `changes_since`, `load_space` and `join_space` return `SpaceNotFound` for it, and `probe`'s catalog string changes (Space count) and additionally embeds a `space_delete_epoch` counter in `meta`, bumped by every deletion, so the poll detects it even if other aggregates coincide. Ids are random UUIDs and never reused, so a deleted Space cannot be silently recreated.
- **Other windows.** A window whose Space was deleted while its lease had lapsed gets `SpaceNotFound` from its sync. It shows one "Space was deleted" warning, closes that Space's tabs under ADR 0026, and claims another Space as in decision 4. Other Spaces that disappear from the catalog are removed from the local list and never re-added.

**Local ids.** `shared_id` is the key. A local `SpaceId` is allocated once per shared id for the process lifetime from a monotonic counter and is never reassigned by catalog position or reused after removal. `DEFAULT_SPACE_ID` is only the handle of the placeholder Space seeded when the process starts; the first claimed shared Space adopts it. It has no special status and can be closed. `Tab.space_id` and the `editor_diagnostics` keys are local ids: they stay valid across catalog changes and are dropped when their Space is closed or deleted. A catalog poll never removes a Space created locally and not yet persisted (`in_catalog == false`); catalog diffing compares shared ids and summaries, not lengths.

## Consequences

- A closed Space stays closed; the catalog poll no longer resurrects it.
- Closing the last view of a Space ends its sessions; closing one of several participants' views of it only detaches.
- A closed Space whose lease was already lost (taken over, `shared_taken_over`) cannot be left through its lease and reports an error; the user joins it first.
- The leave and the follow-up claim are two transactions; a crash between them leaves no lease, which the next start re-claims as usual.
- Another window that is merely viewing a Space with a live lease can never lose it, because deletion requires that no live lease remains.

## Relation to earlier ADRs

Clarifies ADR 0010 without editing it; the docs reconciliation edits follow separately:

- ADR 0010, decision 8 sentence "A lease is renewed while its Workspace instance is alive and released on clean close": a lease is also released by Close Space, which may delete the Space.
- ADR 0010, decision 8 sentence "If the store has no Space rows, seed and claim one empty Standalone default Space": the Space is not permanent; it can be closed and deleted, and a fresh one is claimed.
- ADR 0010 does not define Space deletion; ADR 0010's "Space rows" are now removable.
- `docs/design-system.md` Spaces popover sentence "(New Tab, Rename, Close Space; the Default Space cannot be closed)": every Space can be closed.
- ADR 0026 consequence "Closing a Space (`close_space`) still only detaches its sessions; they become orphans": now only when the Space survives; a deleted Space's unreferenced sessions end.

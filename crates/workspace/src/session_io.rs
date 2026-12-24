// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Session v3 capture and restore on `Workspace` (ADR 0002).
//!
//! A tab is captured as its pane tree: every leaf is `{kind, state}`
//! ([`crate::session_v3::PaneState`]). Terminals keep their scrollback ids;
//! editors carry their editor-owned session payload (including unsaved-buffer
//! recovery, for every pane, whichever tab is active); previews and SFTP
//! browsers carry their location. Transient kinds (git graph and diffs,
//! hosts) are not persisted and the tree collapses around them.
//!
//! Restore is defensive: `restore_tree` drops unknown or invalid leaves and
//! anything whose file or host no longer exists, collapses the tree and never
//! panics on corrupt input. Fresh pane ids are minted, so file-local ids never
//! collide with live panes.
//!
//! SSH policy: restored SSH panes reconnect eagerly, one connection per pane,
//! each behind its own loading screen (no lazy placeholder state exists in
//! the pane model); hosts that need a typed password prompt again.

use gpui::{Context, Window};
use labonair_terminal::{HostedSshSession, SshHostedHost};

use crate::pane::{PaneId, WorkspaceLayout};
use crate::pane_kind::PaneKind;
use crate::resume::{self, Resume};
use crate::session_lifecycle::{decide as decide_restore, HostRestore};
use crate::session_v3::{
    capture_tree, restore_tree, restore_tree_with, EditorPaneState, HostKind, PaneGroupSnapshot,
    PaneSessionKind, PaneSessionSnapshot, PaneState, RestoreResult, SessionSnapshotV3,
    SftpPaneState,
};
use crate::tabs::{Tab, TabData};
use crate::{terminal_settings, PaneEntry, Workspace};
use labonair_workspace_storage::StoredTab;

pub(crate) struct AppliedPaneTree {
    pub(crate) lost_local: bool,
    pub(crate) added: Vec<(u64, Option<PaneId>)>,
}

/// Whether a stored leaf can be opened here: its file exists, its host is
/// configured.
fn restorable(state: &PaneState, known_hosts: &std::collections::HashSet<String>) -> bool {
    state.is_valid()
        && match state {
            PaneState::Terminal(t) => {
                t.kind == PaneSessionKind::Local
                    || t.host_id
                        .as_deref()
                        .is_some_and(|host| known_hosts.contains(host))
            }
            PaneState::Editor(editor) => std::path::Path::new(&editor.path).is_file(),
            PaneState::Sftp(sftp) => known_hosts.contains(&sftp.host_id),
        }
}

/// The prefetched SSH session of a stored pane; every identity must match.
fn live_ssh_session(
    alive: &[HostedSshSession],
    wire_id: u64,
    tag: &str,
    host_id: &str,
) -> Option<HostedSshSession> {
    alive
        .iter()
        .find(|s| {
            s.wire_id == wire_id
                && s.pane_tag.as_deref() == Some(tag)
                && s.ssh_id == tag
                && s.host_id == host_id
        })
        .cloned()
}

/// One restored pane tree, ready to open as a tab.
struct RestoredTab<'a> {
    group: &'a PaneGroupSnapshot,
    layout: WorkspaceLayout,
    panes: Vec<(PaneId, PaneState)>,
    shared_id: Option<labonair_workspace_storage::TabId>,
}

impl Workspace {
    /// Restore one row from the shared Workspace database. The ids in the
    /// stored tree stay the tab's pane identity: the restore's map between
    /// them and this window's pane ids is kept with the open tab.
    pub(crate) fn restore_shared_tab(
        &mut self,
        stored: &StoredTab,
        resume_gate: &mut resume::AutoRunGate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let group = crate::shared_session::tab_group(stored)?;
        let known_hosts: std::collections::HashSet<String> =
            self.host_view.host_ids(cx).into_iter().collect();
        let restored = restore_tree(&group.tree, &mut crate::pane::next_id, &|state| {
            restorable(state, &known_hosts)
        });
        if restored.is_empty() {
            return None;
        }
        self.set_pane_labels(restored.labels);
        let tab_id = self.restore_tab(
            RestoredTab {
                group: &group,
                layout: restored.layout,
                panes: restored.panes,
                shared_id: Some(stored.id),
            },
            resume_gate,
            window,
            cx,
        )?;
        if group.pinned {
            self.tabs
                .update(cx, |tabs, cx| tabs.set_pinned(tab_id, true, cx));
        }
        let mut map = restored.map;
        self.forget_panes_outside_layout(tab_id, &mut map);
        self.shared.panes.insert(
            tab_id,
            crate::shared_workspace::TabPanes {
                map,
                tree: group.tree,
                observed: Default::default(),
            },
        );
        Some(tab_id)
    }

    /// Drop the map entries of panes that are not in `tab_id`'s layout (a pane
    /// whose resources could not be created leaves the tree).
    fn forget_panes_outside_layout(
        &self,
        tab_id: u64,
        map: &mut labonair_layout::tree_sync::PaneIdMap,
    ) {
        let live: std::collections::HashSet<PaneId> = self
            .layouts
            .get(&tab_id)
            .map(|layout| layout.group.all_ids().into_iter().collect())
            .unwrap_or_default();
        map.retain_locals(|local| live.contains(&local));
    }

    /// Apply a tree the server pushed for the open tab `tab_id` in place
    /// (ADR 0007): the tree is compared with the one this tab last followed
    /// by payload id. Panes of unchanged leaves keep their views (editor
    /// buffers, terminal emulators, scroll, selection); only new leaves get
    /// views, only removed leaves lose them, and sizes, axes, order and labels
    /// are taken from the tree. A pane that exists only here (not stored yet)
    /// is dropped: the server's tree wins (`Some(true)`: one was). `None` when
    /// the tab cannot be followed this way (the caller then replaces it).
    pub(crate) fn apply_remote_tab(
        &mut self,
        tab_id: u64,
        stored: &StoredTab,
        resume_gate: &mut resume::AutoRunGate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AppliedPaneTree> {
        use labonair_layout::tree_sync::{diff_trees, followable_map, same_identity, stored_id};
        let (Some(group), Some(old_layout), Some(sync), Some(tab)) = (
            crate::shared_session::tab_group(stored),
            self.layouts.get(&tab_id).cloned(),
            self.shared.panes.get(&tab_id),
            self.tabs.read(cx).get(tab_id).cloned(),
        ) else {
            return None;
        };
        // What this tab shows of the tree it follows, minus the leaves whose
        // view no longer fits the pushed state (a file or session swapped).
        let old_ids: std::collections::HashSet<PaneId> =
            old_layout.group.all_ids().into_iter().collect();
        let known = followable_map(
            &sync.map,
            &sync.tree,
            &group.tree,
            |local| old_ids.contains(&local),
            |local, pushed| {
                self.pane_state_for_session(&tab, local, cx)
                    .and_then(|state| state.to_wire())
                    .is_some_and(|live| !same_identity(&live, pushed))
            },
        );
        let known_hosts: std::collections::HashSet<String> =
            self.host_view.host_ids(cx).into_iter().collect();
        let mut restored =
            restore_tree_with(&group.tree, &known, &mut crate::pane::next_id, &|state| {
                restorable(state, &known_hosts)
            });
        if restored.is_empty() {
            return None;
        }

        // Views of leaves the tree no longer has (or whose content changed).
        let new_ids: std::collections::HashSet<PaneId> =
            restored.layout.group.all_ids().into_iter().collect();
        let closing = self.closing_ref(&tab, cx);
        let gone: Vec<PaneId> = old_layout
            .leaves()
            .into_iter()
            .filter(|pane| !new_ids.contains(pane))
            .collect();
        // A pane the server never stored is lost with this push.
        let lost_local = gone
            .iter()
            .any(|pane| stored_id(&sync.map, &sync.tree, *pane).is_none());
        // Nothing opened, closed or rearranged (a volatile leaf state, a
        // title, sizes this window already shows): the layout stays as it is.
        let diff = diff_trees(&sync.tree, &group.tree);
        let shape_same = gone.is_empty()
            && restored.panes.is_empty()
            && (!diff.structure_changed || restored.layout.group.same_shape(&old_layout.group));
        let added: Vec<_> = diff
            .added
            .iter()
            .map(|payload| (*payload, restored.map.local(*payload)))
            .collect();
        let added_pane = added.first().and_then(|(_, pane)| *pane);
        for pane in gone {
            self.retire_any_pane(pane, closing, cx);
        }
        let kept: Vec<PaneId> = restored
            .layout
            .leaves()
            .into_iter()
            .filter(|pane| old_ids.contains(pane))
            .collect();
        for pane in restored.layout.leaves() {
            if let Some(record) = self.panes.existing_mut(pane) {
                record.label = None;
            }
        }
        self.set_pane_labels(std::mem::take(&mut restored.labels));
        restored.layout.active = old_layout
            .active
            .filter(|active| new_ids.contains(active))
            .or(restored.layout.active);
        if !shape_same {
            self.layouts.insert(tab_id, restored.layout);
        }

        // Views for the new leaves; a file already open here is shared.
        let mut documents: Vec<(String, PaneId)> = Vec::new();
        for pane in kept {
            let (Some(slot), Some((editor, _))) = (
                self.editor_slot_of_pane(pane),
                self.editor_binding(pane, cx),
            ) else {
                continue;
            };
            if let Some(path) = editor.read(cx).path() {
                documents.push((path.to_string_lossy().into_owned(), slot));
            }
        }
        for (pane, state) in restored.panes {
            self.restore_pane(
                tab_id,
                (pane, state),
                &mut documents,
                resume_gate,
                window,
                cx,
            );
        }
        self.drop_panes_without_resources(tab_id);

        // This window's own split, close or move: focus goes where it asked.
        let focus = self
            .shared
            .pane_focus_after_push
            .remove(&tab_id)
            .and_then(|focus| match focus {
                crate::pane_intents::PushFocus::Pane(pane) => Some(pane),
                crate::pane_intents::PushFocus::NewLeaf => added_pane,
            })
            .filter(|pane| {
                self.layouts
                    .get_mut(&tab_id)
                    .is_some_and(|layout| layout.set_active(*pane))
            });
        if let Some(pane) = focus {
            self.record_pane_icon_focus(tab_id, pane);
            self.pane_ui.zoom.clear(tab_id);
            if Some(pane) == added_pane {
                self.pane_ui.fresh_pane = Some(pane);
            }
            if self.tabs.read(cx).active_id() == tab_id {
                self.focus_pane(pane, window, cx);
            }
        } else if let Some(pane) = added_pane {
            self.record_pane_icon_open(tab_id, pane);
        }

        if tab.kind == PaneKind::Terminal || group.title.is_some() {
            self.tabs.update(cx, |tabs, cx| {
                tabs.set_custom_title(tab_id, group.title.clone(), cx)
            });
        }
        self.tabs
            .update(cx, |tabs, cx| tabs.set_pinned(tab_id, group.pinned, cx));
        self.ensure_layout(tab_id, cx);
        self.sync_pane_meta(cx);
        self.sync_tab_kind(tab_id, cx);
        self.sync_tab_dirty(tab_id, cx);

        let mut map = restored.map;
        self.forget_panes_outside_layout(tab_id, &mut map);
        let observed = self
            .shared
            .panes
            .remove(&tab_id)
            .map(|sync| sync.observed)
            .unwrap_or_default();
        self.shared.panes.insert(
            tab_id,
            crate::shared_workspace::TabPanes {
                map,
                tree: group.tree,
                observed,
            },
        );
        cx.notify();
        let added = added
            .into_iter()
            .map(|(stored, pane)| {
                (
                    stored,
                    pane.filter(|pane| {
                        self.layouts
                            .get(&tab_id)
                            .is_some_and(|layout| layout.group.find_pane(*pane))
                    }),
                )
            })
            .collect();
        Some(AppliedPaneTree { lost_local, added })
    }

    /// Panes whose resources could not be created (a shell that would not
    /// start) leave the tree: the tab keeps whatever did come back.
    fn set_pane_labels(&mut self, labels: impl IntoIterator<Item = (PaneId, String)>) {
        for (pane, label) in labels {
            self.panes.record_mut(pane).label = Some(label);
        }
    }

    fn drop_panes_without_resources(&mut self, tab_id: u64) {
        let missing: Vec<PaneId> = self
            .tab_pane_ids(tab_id)
            .into_iter()
            .filter(|p| !self.pane_has_resources(*p))
            .collect();
        for pane in missing {
            if let Some(layout) = self.layouts.get_mut(&tab_id) {
                let before = layout.group.clone();
                layout.close_pane(pane);
                layout.group.settle(&before, None, false);
            }
        }
    }

    pub(crate) fn snapshot_tab(&self, tab: &Tab, cx: &gpui::App) -> Option<PaneGroupSnapshot> {
        let layout = match self.layouts.get(&tab.id) {
            Some(layout) => layout.clone(),
            // A tab that was never rendered has no tree yet: it is its one pane.
            None if tab.kind != PaneKind::Terminal => WorkspaceLayout::new(tab.id),
            None => return None,
        };
        let mut tree = capture_tree(&layout, |pane| self.pane_state_for_session(tab, pane, cx));
        tree.set_labels(|pane| self.panes.record(pane).and_then(|r| r.label.clone()));
        tree.root.as_ref()?;
        Some(PaneGroupSnapshot {
            // Only terminal groups keep a user-visible title; file / host
            // titles are derived again on restore.
            title: (tab.kind == PaneKind::Terminal)
                .then(|| tab.custom_title.clone())
                .flatten(),
            pinned: tab.pinned,
            tree,
        })
    }

    pub(crate) fn pane_state_for_session(
        &self,
        tab: &Tab,
        pane: PaneId,
        cx: &gpui::App,
    ) -> Option<PaneState> {
        match self.pane_kind(pane, cx) {
            PaneKind::Terminal => {
                let entry = self.panes.terminal(pane)?;
                let ts = terminal_settings(cx);
                let ssh = self.panes.ssh(pane);
                // The host persists the scrollback of a terminal under its pane
                // tag; an SSH pane is found again by its tag: the SSH session id.
                let scrollback_id = Some(match ssh {
                    None => entry.scrollback_id.clone(),
                    Some(ssh) => ssh.ssh_id.clone(),
                });
                let view = entry.view.read(cx);
                let cwd = view.cwd();
                // An offer the user has not answered yet is kept, so a second
                // quit/crash before they decide does not lose it.
                let resume_command = view.resume_offer().map(str::to_string).or_else(|| {
                    let foreground = view.handle().foreground_process();
                    resume::snapshot_command(
                        ssh.is_some(),
                        cwd.as_deref(),
                        foreground.as_ref().map(|f| f.name.as_str()),
                        &view.shell_title().unwrap_or_default(),
                        &ts.resume_commands(),
                    )
                });
                Some(PaneState::Terminal(PaneSessionSnapshot {
                    kind: if ssh.is_none() {
                        PaneSessionKind::Local
                    } else {
                        PaneSessionKind::Ssh
                    },
                    cwd,
                    host_id: ssh.map(|s| s.host_id.clone()),
                    scrollback_id,
                    resume_command,
                    host_session_id: Some(view.handle().host_session_id()),
                    host_kind: HostKind::Detached,
                }))
            }
            PaneKind::Editor => {
                let slot = self.editor_slot_of_pane(pane)?;
                if self.remote_edits.read(cx).contains(slot) {
                    return None;
                }
                let (editor, group) = self.editor_binding(pane, cx)?;
                let editor = editor.read(cx);
                let path = editor.path()?.to_string_lossy().into_owned();
                Some(PaneState::Editor(EditorPaneState {
                    path,
                    cwd: self.panes.record(pane).and_then(|r| r.anchor.clone()),
                    state: Some(editor.session_snapshot()),
                    preview: editor.group_view_mode(group) == labonair_editor_ui::ViewMode::Preview,
                }))
            }
            PaneKind::Sftp => {
                let view = self.panes.sftp(pane).map(|s| &s.view)?.read(cx);
                let _ = tab;
                Some(PaneState::Sftp(SftpPaneState {
                    host_id: view.host_id().to_string(),
                    title: None,
                }))
            }
            // Transient kinds — never persisted.
            _ => None,
        }
    }

    /// Replay one space's tabs, recreating pane groups and the active tab.
    pub(crate) fn restore_session(
        &mut self,
        snapshot: &SessionSnapshotV3,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RestoreResult {
        let known_hosts: std::collections::HashSet<String> =
            self.host_view.host_ids(cx).into_iter().collect();
        let mut result = RestoreResult::default();
        let mut resume_gate = resume::AutoRunGate::default();
        let mut created: Vec<Option<u64>> = Vec::with_capacity(snapshot.tabs.len());
        for (index, group) in snapshot.tabs.iter().enumerate() {
            let restored = restore_tree(&group.tree, &mut crate::pane::next_id, &|state| {
                restorable(state, &known_hosts)
            });
            if restored.is_empty() {
                result.failed.push((
                    format!("tab {}", index + 1),
                    "nothing could be restored".into(),
                ));
                created.push(None);
                continue;
            }
            self.set_pane_labels(restored.labels);
            let tab_id = self.restore_tab(
                RestoredTab {
                    group,
                    layout: restored.layout,
                    panes: restored.panes,
                    shared_id: None,
                },
                &mut resume_gate,
                window,
                cx,
            );
            if tab_id.is_some() {
                result.restored += 1;
            }
            created.push(tab_id);
        }
        let target = created
            .get(snapshot.active_tab_index)
            .copied()
            .flatten()
            .or_else(|| created.iter().find_map(|c| *c));
        if let Some(id) = target {
            self.select_tab(id, window, cx);
        }
        result
    }

    /// Open the tab for one restored pane tree and create each pane's view.
    fn restore_tab(
        &mut self,
        tab: RestoredTab<'_>,
        resume_gate: &mut resume::AutoRunGate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let RestoredTab {
            group,
            layout,
            panes,
            shared_id,
        } = tab;
        let (_, first_state) = panes.first()?;
        let (kind, data) = match first_state {
            PaneState::Terminal(t) => (
                PaneKind::Terminal,
                TabData {
                    cwd: t.cwd.clone(),
                    host_id: t.host_id.clone(),
                    ..TabData::default()
                },
            ),
            PaneState::Editor(e) => (
                PaneKind::Editor,
                TabData {
                    path: Some(e.path.clone()),
                    ..TabData::default()
                },
            ),
            PaneState::Sftp(s) => (
                PaneKind::Sftp,
                TabData {
                    host_id: Some(s.host_id.clone()),
                    ..TabData::default()
                },
            ),
        };
        let tab_id = self.tabs.update(cx, |s, cx| {
            let id = s.open(kind, data, cx);
            if let Some(shared_id) = shared_id {
                s.set_shared_id(id, shared_id);
            }
            id
        });
        self.layouts.insert(tab_id, layout);
        let mut documents: Vec<(String, PaneId)> = Vec::new();
        for (pane, state) in panes {
            self.restore_pane(
                tab_id,
                (pane, state),
                &mut documents,
                resume_gate,
                window,
                cx,
            );
        }
        self.drop_panes_without_resources(tab_id);
        if let Some(title) = &group.title {
            self.tabs.update(cx, |s, cx| {
                s.set_custom_title(tab_id, Some(title.clone()), cx)
            });
        }
        // Terminal panes are not registered by `restore_pane`; without metadata
        // the group label reads "Empty" until the tab is first selected.
        self.ensure_layout(tab_id, cx);
        self.sync_pane_meta(cx);
        self.sync_tab_kind(tab_id, cx);
        Some(tab_id)
    }

    /// Restore a terminal pane by attaching its still-living detached-host
    /// session. `false` = not applicable or not alive: replay instead.
    pub(crate) fn restore_hosted_pane(
        &mut self,
        tab_id: u64,
        pane: PaneId,
        t: &PaneSessionSnapshot,
        resume_gate: &mut resume::AutoRunGate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // This window created the session for this very tab: use it.
        let created = t
            .scrollback_id
            .as_deref()
            .and_then(|key| self.shared.sync.new_sessions.remove(key))
            .map(|(session_id, handle)| {
                (
                    session_id,
                    handle,
                    t.scrollback_id.clone().unwrap_or_default(),
                )
            });
        let mut recreated = false;
        let mut attaching = None;
        let (session_id, handle, scrollback_id) = match created {
            Some(created) => created,
            None => {
                let alive = self.shared.restore_alive.as_deref().unwrap_or_default();
                let HostRestore::Attach(host_session_id) =
                    decide_restore(t.host_session_id, t.scrollback_id.as_deref(), alive)
                else {
                    return false;
                };
                // Wire ids are new for every server lifetime: a recreated
                // session carries an id the pane never saw.
                recreated = alive.iter().any(|s| {
                    s.id == host_session_id && s.restored && t.host_session_id != Some(s.id)
                });
                let scrollback_id = t.scrollback_id.clone().unwrap_or_default();
                let Ok(adopted) = self.adopt_hosted_session(host_session_id, scrollback_id, cx)
                else {
                    return false;
                };
                attaching = Some(adopted.attached);
                (adopted.session_id, adopted.handle, adopted.scrollback_id)
            }
        };
        let view = self.new_terminal_view(handle, tab_id, pane, window, cx);
        let mut resumed = None;
        if recreated {
            let resume = self.pane_resume(t, resume_gate);
            resumed = Some(resume.clone());
            match resume {
                Resume::Run(command) => {
                    view.update(cx, |v, cx| v.send_text(&format!("{command}\r"), cx));
                }
                Resume::Offer { command, note } => {
                    view.update(cx, |v, cx| v.offer_resume(command, note, cx));
                }
                Resume::None => {}
            }
        }
        self.panes.set_terminal(
            pane,
            PaneEntry {
                session_id,
                view,
                scrollback_id,
            },
        );
        if tab_id != 0
            && self
                .tabs
                .read(cx)
                .get(tab_id)
                .is_some_and(|tab| tab.data.session_id.is_none() && tab.kind == PaneKind::Terminal)
        {
            let cwd = t.cwd.clone();
            self.tabs
                .update(cx, |s, cx| s.set_session(tab_id, session_id, cwd, cx));
        }
        if let Some(attached) = attaching {
            let t = t.clone();
            let mut gate = resume_gate.clone();
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Err(error)) = attached.await else {
                    return;
                };
                this.update_in(cx, |this, window, cx| {
                    let current = this
                        .panes
                        .terminal(pane)
                        .is_some_and(|e| e.session_id == session_id);
                    if !current {
                        return;
                    }
                    tracing::warn!(%error, "could not attach the hosted terminal");
                    this.registry.close(session_id);
                    let resume = resumed.unwrap_or_else(|| this.pane_resume(&t, &mut gate));
                    this.replay_terminal_pane(
                        tab_id,
                        pane,
                        &t,
                        resume,
                        Some(session_id),
                        window,
                        cx,
                    );
                    this.focus_active(window, cx);
                    this.save_session_soon(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        true
    }

    /// A new shell in `pane` carrying over the stored one's cwd and
    /// scrollback. `replaced` is the session the tab pointed at before.
    #[allow(
        clippy::too_many_arguments,
        reason = "one call per restore outcome, all values of the pane being restored"
    )]
    fn replay_terminal_pane(
        &mut self,
        tab_id: u64,
        pane: PaneId,
        t: &PaneSessionSnapshot,
        resume: Resume,
        replaced: Option<labonair_terminal::SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let startup = match &resume {
            Resume::Run(command) => Some(command.clone()),
            _ => None,
        };
        let Some((session_id, handle, scrollback_id)) =
            self.spawn_session_with(t.cwd.clone(), t.scrollback_id.as_deref(), startup, None, cx)
        else {
            return;
        };
        let view = self.new_terminal_view(handle, tab_id, pane, window, cx);
        if let Resume::Offer { command, note } = resume {
            view.update(cx, |v, cx| v.offer_resume(command, note, cx));
        }
        self.panes.set_terminal(
            pane,
            PaneEntry {
                session_id,
                view,
                scrollback_id,
            },
        );
        if tab_id != 0
            && self.tabs.read(cx).get(tab_id).is_some_and(|tab| {
                tab.data.session_id == replaced && tab.kind == PaneKind::Terminal
            })
        {
            let cwd = t.cwd.clone();
            self.tabs
                .update(cx, |s, cx| s.set_session(tab_id, session_id, cwd, cx));
        }
    }

    /// What a restored local pane with a cwd does with its stored agent
    /// command; one continue-latest auto-run per program and directory.
    fn pane_resume(&self, t: &PaneSessionSnapshot, gate: &mut resume::AutoRunGate) -> Resume {
        if t.kind != PaneSessionKind::Local || t.cwd.is_none() {
            return Resume::None;
        }
        gate.admit(
            resume::decide(t.resume_command.as_deref()),
            t.cwd.as_deref(),
        )
    }

    /// Restore an SSH pane by attaching its still-living background-host
    /// session (found by the pane tag, which is the SSH session id). `false` =
    /// not applicable or not alive: the normal reconnect flow applies.
    pub(crate) fn restore_hosted_ssh_pane(
        &mut self,
        tab_id: u64,
        pane: PaneId,
        host_id: &str,
        t: &PaneSessionSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (HostKind::Detached, Some(wire_id), Some(tag)) =
            (t.host_kind, t.host_session_id, t.scrollback_id.clone())
        else {
            return false;
        };
        let Some(alive) = live_ssh_session(&self.shared.restore_alive_ssh, wire_id, &tag, host_id)
        else {
            return false;
        };
        let ts = terminal_settings(cx);
        let (host, attached) = SshHostedHost::adopting_deferred(
            self.daemon_services.clone(),
            &crate::WorkspaceDirs::data(cx),
            ts.detached_scrollback_lines(),
            tag.clone(),
            tag.clone(),
            wire_id,
        );
        let Ok((session_id, feed, handle)) = self.registry_hosted_ssh(
            &host,
            self.theme_colors(cx),
            crate::adopted_session_options(
                crate::terminal_emulator_config(cx),
                ts.detached_scrollback_lines(),
            ),
        ) else {
            return false;
        };
        self.attach_ssh_terminal_with(
            crate::SshPaneSession {
                host_id: host_id.to_string(),
                ssh_id: alive.ssh_id,
                session_id,
                feed,
                handle,
            },
            pane,
            tab_id,
            Some((alive.connected, attached)),
            window,
            cx,
        );
        true
    }

    fn pane_has_resources(&self, pane: PaneId) -> bool {
        self.panes.terminal(pane).is_some()
            || self.editors.contains_key(&pane)
            || self.panes.record(pane).is_some_and(|r| r.alias.is_some())
            || self.panes.sftp(pane).is_some()
    }

    fn restore_pane(
        &mut self,
        tab_id: u64,
        restored: (PaneId, PaneState),
        documents: &mut Vec<(String, PaneId)>,
        resume_gate: &mut resume::AutoRunGate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (pane, state) = restored;
        match state {
            PaneState::Terminal(t) => match (t.kind, t.host_id.clone()) {
                (PaneSessionKind::Ssh, Some(host_id)) => {
                    // Alive in the background host: show it, do not reconnect.
                    if self.restore_hosted_ssh_pane(tab_id, pane, &host_id, &t, window, cx) {
                        return;
                    }
                    if let Some((ssh_id, session_id, feed, handle)) =
                        self.new_ssh_session(&host_id, cx)
                    {
                        self.attach_ssh_terminal(
                            crate::SshPaneSession {
                                host_id,
                                ssh_id,
                                session_id,
                                feed,
                                handle,
                            },
                            pane,
                            tab_id,
                            window,
                            cx,
                        );
                    }
                }
                _ => {
                    // The session may still be running in the server (attach,
                    // its process never stopped) or the server recreated it
                    // after a restart (attach and resume the agent, ADR 0008).
                    if self.restore_hosted_pane(tab_id, pane, &t, resume_gate, window, cx) {
                        return;
                    }
                    let resume = self.pane_resume(&t, resume_gate);
                    self.replay_terminal_pane(tab_id, pane, &t, resume, None, window, cx);
                }
            },
            PaneState::Editor(e) => {
                self.set_pane_anchor(
                    pane,
                    e.cwd.clone().or_else(|| {
                        let parent = std::path::Path::new(&e.path).parent()?;
                        Some(parent.to_string_lossy().into_owned())
                    }),
                );
                let shared = documents
                    .iter()
                    .find(|(path, _)| *path == e.path)
                    .map(|(_, owner)| *owner);
                if let Some(owner) = shared {
                    // Same file twice in one tree: the second pane is another
                    // view group on the first pane's document.
                    if self.clone_editor_pane_for_restore(owner, pane, e.preview, cx) {
                        self.register_pane(pane, PaneKind::Editor);
                    }
                    return;
                }
                let view = self.new_editor_view(pane, cx);
                self.watch_editor(pane, &view, cx);
                self.editors.insert(pane, view.clone());
                self.register_pane(pane, PaneKind::Editor);
                let path = std::path::PathBuf::from(&e.path);
                if let Some(state) = e.state {
                    view.update(cx, |editor, _| editor.set_pending_session(state));
                }
                let preview = e.preview;
                view.update(cx, |editor, cx| {
                    editor.open_path(path.clone(), cx);
                    if preview && editor.preview_kind().is_some() {
                        editor.set_view_mode(labonair_editor_ui::ViewMode::Preview, cx);
                    }
                });
                documents.push((e.path.clone(), pane));
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if pane == tab_id || self.tab_pane_ids(tab_id).first() == Some(&pane) {
                        let name = name.to_string();
                        self.tabs
                            .update(cx, |s, cx| s.set_custom_title(tab_id, Some(name), cx));
                    }
                }
            }
            PaneState::Sftp(s) => {
                let label = self
                    .host_view
                    .host_name(&s.host_id, cx)
                    .unwrap_or_else(|| s.host_id.clone());
                let session_id = uuid::Uuid::new_v4().to_string();
                self.ssh_store(cx).update(cx, |store, cx| {
                    store.begin(
                        session_id.clone(),
                        s.host_id.clone(),
                        label.clone(),
                        crate::ssh_connection::ConnectionKind::Sftp,
                        Vec::new(),
                        cx,
                    );
                });
                let view =
                    self.new_sftp_view(pane, session_id.clone(), s.host_id, label.clone(), cx);
                self.panes.record_mut(pane).sftp =
                    Some(crate::pane_record::SftpPane { view, session_id });
                self.register_pane(pane, PaneKind::Sftp);
                if self.tab_pane_ids(tab_id).first() == Some(&pane) {
                    let title = label.to_string();
                    self.tabs
                        .update(cx, |st, cx| st.set_custom_title(tab_id, Some(title), cx));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ssh_pane_attaches_only_to_its_own_live_session() {
        let alive = vec![HostedSshSession {
            wire_id: 7,
            ssh_id: "tag".into(),
            host_id: "host".into(),
            connected: true,
            pane_tag: Some("tag".into()),
        }];
        assert!(live_ssh_session(&alive, 7, "tag", "host").is_some());
        assert!(live_ssh_session(&alive, 8, "tag", "host").is_none());
        assert!(live_ssh_session(&alive, 7, "other", "host").is_none());
        assert!(live_ssh_session(&alive, 7, "tag", "other").is_none());
        assert!(live_ssh_session(&[], 7, "tag", "host").is_none());
    }

    #[test]
    fn restore_drops_missing_files_and_unknown_hosts() {
        let hosts = std::collections::HashSet::from(["known".to_string()]);
        let sftp = |host: &str| {
            PaneState::Sftp(SftpPaneState {
                host_id: host.into(),
                title: None,
            })
        };
        assert!(restorable(&sftp("known"), &hosts));
        assert!(!restorable(&sftp("gone"), &hosts));
    }
}

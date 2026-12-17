// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! One [`PaneRecord`] per pane owns everything the workspace knows about that
//! pane, so tearing a pane down is one [`Panes::remove`]. Editor documents are
//! not pane state: several panes can show one, so they are keyed by document
//! slot on the workspace.

use std::collections::BTreeMap;

use labonair_terminal::agent::Agent;

use gpui::Entity;

use crate::agent_integration::AgentPane;
use crate::context::ExplorerMode;
use crate::pane::PaneId;
use crate::pane_items::EditorBinding;
use crate::pane_kind::{PaneKind, PaneMeta};
use crate::{PaneEntry, SshTab};
use labonair_sftp_ui::SftpView;

/// The browser of an SFTP pane and the SSH session it runs over.
pub(crate) struct SftpPane {
    pub view: Entity<SftpView>,
    pub session_id: String,
}

#[derive(Default)]
pub(crate) struct PaneRecord {
    /// Kind, title and dirty marker for the pane bar and tab label.
    pub meta: Option<PaneMeta>,
    pub terminal: Option<PaneEntry>,
    /// The SSH connection behind `terminal`.
    pub ssh: Option<SshTab>,
    pub sftp: Option<SftpPane>,
    /// Set on editor panes that are not the first pane of their document.
    pub alias: Option<EditorBinding>,
    /// Coding agent currently in the foreground.
    pub agent_icon: Option<Agent>,
    /// Status tracking for the detected coding agent, when enabled.
    pub agent: Option<AgentPane>,
    /// Screen revision used for the last agent status classification.
    pub agent_screen_revision: Option<u64>,
    /// Unacknowledged completion badge, independent of the agent process.
    pub agent_done_pending: bool,
    /// Clear name of the foreground program (pane header title).
    pub program_name: Option<&'static str>,
    pub foreground_name: Option<String>,
    /// Explorer follow/pin override; the default comes from the space kind.
    pub explorer_mode: Option<ExplorerMode>,
    /// Directory a non-terminal pane was opened from. It never follows
    /// anything afterwards, so breadcrumb, Explorer and Git keep the path of
    /// the context the pane came from.
    pub anchor: Option<String>,
    /// User or command assigned label, persisted with the pane.
    pub label: Option<String>,
    /// Public `pane:<uuid>` id, minted with the record; it lasts for this
    /// process (the stored identity of a pane is its payload id).
    pub public_id: labonair_workspace_storage::PaneId,
    /// Already resumed automatically after its session was lost.
    pub auto_resumed: bool,
}

/// Ordered by id so iteration is deterministic.
#[derive(Default)]
pub(crate) struct Panes(BTreeMap<PaneId, PaneRecord>);

impl Panes {
    pub(crate) fn record(&self, pane: PaneId) -> Option<&PaneRecord> {
        self.0.get(&pane)
    }

    /// The record of `pane`, created on first use.
    pub(crate) fn record_mut(&mut self, pane: PaneId) -> &mut PaneRecord {
        self.0.entry(pane).or_default()
    }

    pub(crate) fn existing_mut(&mut self, pane: PaneId) -> Option<&mut PaneRecord> {
        self.0.get_mut(&pane)
    }

    pub(crate) fn remove(&mut self, pane: PaneId) -> Option<PaneRecord> {
        labonair_problems::resolve_subject(&labonair_problems::Subject::Pane(pane));
        self.0.remove(&pane)
    }

    pub(crate) fn records(&self) -> impl Iterator<Item = (PaneId, &PaneRecord)> {
        self.0.iter().map(|(id, record)| (*id, record))
    }

    pub(crate) fn records_mut(&mut self) -> impl Iterator<Item = (PaneId, &mut PaneRecord)> {
        self.0.iter_mut().map(|(id, record)| (*id, record))
    }

    pub(crate) fn terminal(&self, pane: PaneId) -> Option<&PaneEntry> {
        self.record(pane)?.terminal.as_ref()
    }

    pub(crate) fn terminals(&self) -> impl Iterator<Item = (PaneId, &PaneEntry)> {
        self.records()
            .filter_map(|(id, record)| Some((id, record.terminal.as_ref()?)))
    }

    pub(crate) fn set_terminal(&mut self, pane: PaneId, entry: PaneEntry) {
        let record = self.record_mut(pane);
        record.terminal = Some(entry);
        record.agent_icon = None;
        record.agent = None;
        record.agent_screen_revision = None;
        record.foreground_name = None;
        record.program_name = None;
    }

    pub(crate) fn ssh(&self, pane: PaneId) -> Option<&SshTab> {
        self.record(pane)?.ssh.as_ref()
    }

    pub(crate) fn ssh_links(&self) -> impl Iterator<Item = &SshTab> {
        self.0.values().filter_map(|record| record.ssh.as_ref())
    }

    pub(crate) fn ssh_links_mut(&mut self) -> impl Iterator<Item = &mut SshTab> {
        self.0.values_mut().filter_map(|record| record.ssh.as_mut())
    }

    pub(crate) fn ssh_by_id(&self, ssh_id: &str) -> Option<&SshTab> {
        self.ssh_links().find(|link| link.ssh_id == ssh_id)
    }

    pub(crate) fn sftp(&self, pane: PaneId) -> Option<&SftpPane> {
        self.record(pane)?.sftp.as_ref()
    }

    pub(crate) fn sftps(&self) -> impl Iterator<Item = (PaneId, &SftpPane)> {
        self.records()
            .filter_map(|(id, record)| Some((id, record.sftp.as_ref()?)))
    }

    pub(crate) fn meta(&self, pane: PaneId) -> Option<&PaneMeta> {
        self.record(pane)?.meta.as_ref()
    }

    pub(crate) fn set_meta(&mut self, pane: PaneId, meta: PaneMeta) {
        self.record_mut(pane).meta = Some(meta);
    }

    /// The existing pane of a singleton `kind`, if any. Always `None` for
    /// non-singleton kinds. "Open again" focuses this pane.
    pub(crate) fn find_singleton(&self, kind: PaneKind) -> Option<PaneId> {
        self.records()
            .find(|(_, record)| {
                kind.is_singleton() && record.meta.as_ref().is_some_and(|m| m.kind == kind)
            })
            .map(|(id, _)| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_singleton_kinds_are_found_again() {
        let mut panes = Panes::default();
        panes.set_meta(2, PaneMeta::new(PaneKind::Editor));
        panes.set_meta(9, PaneMeta::new(PaneKind::GitGraph));
        assert_eq!(panes.find_singleton(PaneKind::GitGraph), Some(9));
        assert_eq!(panes.find_singleton(PaneKind::Diff), None);
        assert_eq!(panes.find_singleton(PaneKind::Editor), None);
        assert!(panes.remove(9).is_some());
        assert_eq!(panes.find_singleton(PaneKind::GitGraph), None);
    }
}

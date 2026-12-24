// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Adding tabs through the session server: a tab appears when the server's
//! push of its commit arrives (ADR 0007 decision 3).

use labonair_terminal::{SessionHandle, SessionId};
use labonair_workspace_storage::TabId;

use crate::session_v3::PaneState;
use crate::tab_intents::TabIntent;
use crate::Workspace;

impl Workspace {
    /// Whether a tab can be added through the server right now.
    pub(crate) fn can_publish_now(&self, cx: &gpui::App) -> bool {
        use crate::server_workspace::ConnectionState;
        self.shared.phase.is_ready()
            && !self.shared.transition_pending
            && self.shared.pending_join.is_none()
            && self.server_workspace.read(cx).state() == &ConnectionState::Connected
    }

    /// [`Self::can_publish_now`]; tells the user why not.
    pub(crate) fn can_publish_tab(&self, cx: &mut gpui::Context<Self>) -> bool {
        let ready = self.can_publish_now(cx);
        if !ready {
            labonair_notifications::notify_err::<()>(
                "Workspace",
                Err("The Workspace is not connected to the session server yet.".into()),
                cx,
            );
        }
        ready
    }

    /// Add a tab for a local terminal session this window just created. The
    /// tab appears when the server's push arrives: it adopts `session` instead
    /// of attaching again, and becomes the active tab.
    pub(crate) fn publish_terminal_tab(
        &mut self,
        (session_id, handle, scrollback_id): (SessionId, SessionHandle, String),
        cwd: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) -> Option<TabId> {
        use crate::session_v3::{
            capture_tree, HostKind, PaneGroupSnapshot, PaneSessionKind, PaneSessionSnapshot,
        };
        let state = PaneState::Terminal(PaneSessionSnapshot {
            kind: PaneSessionKind::Local,
            cwd,
            host_id: None,
            scrollback_id: Some(scrollback_id.clone()),
            resume_command: None,
            host_session_id: Some(handle.host_session_id()),
            host_kind: HostKind::Detached,
        });
        let mut tree = capture_tree(&crate::pane::WorkspaceLayout::new(1), |_| {
            Some(state.clone())
        });
        tree.active = None;
        let group = PaneGroupSnapshot {
            title: None,
            pinned: false,
            tree,
        };
        let tab = crate::shared_session::stored_tab(TabId::new(), &group)?;
        let id = tab.id;
        self.shared
            .sync
            .new_sessions
            .insert(scrollback_id, (session_id, handle));
        self.shared.sync.pending_activation = Some(tab.id);
        self.submit_tab_intent(TabIntent::Add(tab), cx);
        Some(id)
    }

    /// Add a tab with an SFTP browser for `host_id`. The tab appears when the
    /// server's push arrives; the push opens the browser's connection and
    /// activates the tab.
    pub(crate) fn publish_sftp_tab(
        &mut self,
        host_id: String,
        cx: &mut gpui::Context<Self>,
    ) -> Option<TabId> {
        use crate::session_v3::{PaneGroupSnapshot, SftpPaneState};
        let leaf = PaneState::Sftp(SftpPaneState {
            host_id,
            title: None,
        })
        .to_wire()?;
        let group = PaneGroupSnapshot {
            title: None,
            pinned: false,
            tree: labonair_layout::snapshot::SerializedTree {
                root: Some(labonair_layout::snapshot::SerializedNode::Pane { id: 1, pane: leaf }),
                active: None,
            },
        };
        let tab = crate::shared_session::stored_tab(TabId::new(), &group)?;
        let id = tab.id;
        self.shared.sync.pending_activation = Some(tab.id);
        self.submit_tab_intent(TabIntent::Add(tab), cx);
        Some(id)
    }
}

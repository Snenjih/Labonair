// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Space switching and project transitions of the [`Workspace`]: retargeting
//! the active Space, switching and creating Spaces and the folder-picker
//! requests.

use crate::editor_git_bridge::EditorGitContext;
use crate::spaces::SpaceId;
use crate::workspace_events::WorkspaceEvent;
use crate::{context, Workspace};
use gpui::Context;

impl Workspace {
    /// Apply one explicit project/standalone identity transition.
    ///
    /// Also writes the resulting identity back onto the currently active
    /// Space. `apply_space_switch` already left the active Space's stored
    /// identity in sync before calling this, so that write is a harmless
    /// no-op there; for the direct "Open Project…" / "Return to Standalone"
    /// commands (which retarget the active Space in place rather than
    /// creating a new one) it is the fix that keeps `SpaceStore` from going
    /// stale — without it, switching away and back to that Space would
    /// silently revert the retarget.
    pub(crate) fn apply_transition(
        &mut self,
        transition: context::WorkspaceTransition,
        cx: &mut Context<Self>,
    ) {
        if !self.context.apply_transition(&transition) {
            return;
        }
        self.sync_editor_git_context();
        self.defer_project_trust_sync(cx);
        let active_space = self.spaces.read(cx).active_id();
        match transition {
            context::WorkspaceTransition::OpenProject { root } => {
                self.last_project_settings_rejection_signature = None;
                labonair_settings::set_active_project_root(cx, Some(root.clone()));
                self.spaces.update(cx, |s, cx| {
                    s.set_identity(active_space, context::WorkspaceIdentity::project(root), cx)
                });
                self.notify_project_settings_rejections(cx);
                cx.notify();
            }
            context::WorkspaceTransition::ReturnToStandalone => {
                self.last_project_settings_rejection_signature = None;
                labonair_settings::set_active_project_root(cx, None);
                self.spaces.update(cx, |s, cx| {
                    s.set_identity(active_space, context::WorkspaceIdentity::Standalone, cx)
                });
                cx.notify();
            }
        }
    }

    /// Explicit "Open Project…" action: re-roots the *active* Space at
    /// `root` in place (unlike `create_space_from_project`, which opens a
    /// new Space for it) and records it in Recent Projects. The shell's
    /// project-folder picker calls this once a folder is chosen, rather than
    /// `apply_transition` directly, so a bare internal resync (Space switch)
    /// never bumps Recent Projects on its own.
    pub fn open_project_in_place(&mut self, root: std::path::PathBuf, cx: &mut Context<Self>) {
        self.apply_transition(
            context::WorkspaceTransition::OpenProject { root: root.clone() },
            cx,
        );
        self.spaces_ui.record_recent(root, cx);
    }

    /// Switch which Space is visible. No-op if `target` is already active or
    /// unknown. Reuses `apply_transition` for Explorer/Git/settings-root
    /// retargeting — the same path "Open Project…" already uses — so a Space
    /// switch changes both which tabs are shown *and* which project scope is
    /// live, in one step.
    pub(crate) fn switch_space(&mut self, target: SpaceId, cx: &mut Context<Self>) {
        if target == self.spaces.read(cx).active_id() {
            return;
        }
        let Some(target_space) = self.spaces.read(cx).get(target).cloned() else {
            return;
        };
        let current_shared = self.shared.base.as_ref().map(|base| base.id);
        if self.shared.phase.is_ready()
            && (!target_space.loaded || current_shared != Some(target_space.shared_id))
        {
            self.request_shared_space_join(target, cx);
            return;
        }
        self.apply_space_switch(target, cx);
    }

    /// The actual switch, without the "already active" guard — also used to
    /// land on the right space/tab once startup restore has recreated every
    /// space's tabs (see `Workspace::new`), where the freshly-seeded
    /// `SpaceStore` may already *report* `DEFAULT_SPACE_ID` as active even
    /// though its identity/active-tab still need to be applied.
    pub(crate) fn apply_space_switch(&mut self, target: SpaceId, cx: &mut Context<Self>) {
        let Some(target_space) = self.spaces.read(cx).get(target).cloned() else {
            return;
        };
        let outgoing = self.spaces.read(cx).active_id();
        let current_tab = self.tabs.read(cx).active_id();
        let current_belongs =
            self.tabs.read(cx).get(current_tab).map(|t| t.space_id) == Some(outgoing);
        let resume_tab = self.spaces.update(cx, |s, cx| {
            s.switch_recording(outgoing, current_belongs.then_some(current_tab), target, cx)
        });
        self.tabs.update(cx, |s, _| s.set_current_space(target));
        self.defer_project_trust_sync(cx);

        // Edge case: the target space's project root was deleted from disk
        // since it was last active. Don't silently point Explorer/Git at a
        // dead root — switch the tabs but leave the current identity as-is
        // and tell the user why.
        match &target_space.identity {
            context::WorkspaceIdentity::Project { root } if root.is_dir() => {
                self.apply_transition(
                    context::WorkspaceTransition::OpenProject { root: root.clone() },
                    cx,
                );
            }
            context::WorkspaceIdentity::Project { root } => {
                labonair_notifications::notify_err::<()>(
                    "Switch Space",
                    Err(format!(
                        "\"{}\"'s project folder no longer exists ({}).",
                        target_space.name,
                        root.display()
                    )),
                    cx,
                );
            }
            context::WorkspaceIdentity::Standalone => {
                self.apply_transition(context::WorkspaceTransition::ReturnToStandalone, cx);
            }
        }

        let next_tab = resume_tab
            .filter(|id| self.tabs.read(cx).get(*id).map(|t| t.space_id) == Some(target))
            .or_else(|| {
                self.tabs
                    .read(cx)
                    .tabs_in_space(target)
                    .first()
                    .map(|t| t.id)
            });
        if let Some(id) = next_tab {
            self.tabs.update(cx, |s, cx| s.set_active(id, cx));
        } else {
            self.tabs.update(cx, |s, cx| s.clear_active(cx));
        }
        cx.notify();
    }

    /// Create a new Standalone space (auto-numbered name) and switch to it.
    pub(crate) fn create_space_standalone(&mut self, cx: &mut Context<Self>) -> SpaceId {
        let n = self.spaces.read(cx).len() + 1;
        let id = self.spaces.update(cx, |s, cx| {
            s.create(
                format!("Space {n}"),
                context::WorkspaceIdentity::Standalone,
                cx,
            )
        });
        if self.shared.phase.is_ready() {
            self.request_shared_space_create(id, cx);
        } else {
            self.switch_space(id, cx);
        }
        id
    }

    /// Create a new Project-backed space rooted at `root` and switch to it.
    /// Called by the shell once the native folder picker resolves (mirrors
    /// `request_open_project`'s split: Workspace owns the identity, the shell
    /// owns the platform picker).
    pub fn create_space_from_project(
        &mut self,
        root: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> SpaceId {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        let id = self.spaces.update(cx, |s, cx| {
            s.create(name, context::WorkspaceIdentity::project(root.clone()), cx)
        });
        if self.shared.phase.is_ready() {
            self.request_shared_space_create(id, cx);
        } else {
            self.switch_space(id, cx);
        }
        self.spaces_ui.record_recent(root, cx);
        id
    }

    /// Reopen a project from "Recent Projects": switches to the existing
    /// Space already rooted there if one is open, otherwise creates a new
    /// one — avoids piling up duplicate Spaces for the same folder.
    pub(crate) fn open_or_create_project_space(
        &mut self,
        root: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> SpaceId {
        let existing = self
            .spaces
            .read(cx)
            .spaces()
            .iter()
            .find(|s| s.identity.project_root() == Some(root.as_path()))
            .map(|s| s.id);
        if let Some(id) = existing {
            self.switch_space(id, cx);
            self.spaces_ui.record_recent(root, cx);
            id
        } else {
            self.create_space_from_project(root, cx)
        }
    }

    /// Ask the application shell to present the native folder picker for a
    /// *new* space (as opposed to `request_open_project`, which re-roots the
    /// current space).
    pub(crate) fn request_new_project_space(&self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::NewProjectSpace);
    }

    fn sync_editor_git_context(&self) {
        self.editor_services
            .git_bridge
            .set_context(EditorGitContext {
                root: self
                    .context
                    .identity()
                    .project_root()
                    .map(|root| root.to_string_lossy().into_owned()),
                session_id: None,
            });
    }

    /// Request an explicit project-folder selection from the application
    /// composition root. Workspace owns the resulting identity; the shell
    /// only supplies the platform picker because it owns the application
    /// window and platform services.
    pub(crate) fn request_open_project(&self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::OpenProject);
    }
}

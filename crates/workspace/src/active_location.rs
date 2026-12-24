// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Where the [`Workspace`] currently is: the active pane's location, cwd and anchor,
//! the filesystem, Git and Explorer roots derived from them.

use crate::cwd_breadcrumb::ActiveLocation;
use crate::pane::PaneId;
use crate::{context, Workspace};
use gpui::{App, Context};
use labonair_editor::{FileFinderQuery, FileFinderResult};

/// The roots last seen for focused panes that report none of their own
/// (editors, SFTP), so Git and file surfaces keep their root instead of
/// going blank.
#[derive(Default)]
pub(crate) struct StickyRoots {
    explorer: std::cell::RefCell<Option<context::ExplorerTarget>>,
    cwd: std::cell::RefCell<Option<String>>,
}

impl StickyRoots {
    fn explorer(&self) -> Option<context::ExplorerTarget> {
        self.explorer.borrow().clone()
    }

    fn remember_explorer(&self, target: labonair_explorer_host::ExplorerRootTarget) {
        *self.explorer.borrow_mut() = Some(target);
    }

    fn cwd(&self) -> Option<String> {
        self.cwd.borrow().clone()
    }

    fn remember_cwd(&self, cwd: String) {
        *self.cwd.borrow_mut() = Some(cwd);
    }
}

impl Workspace {
    /// Return the filesystem root for workspace-owned file surfaces.
    ///
    /// The workspace owns the project/standalone precedence rule. Shell
    /// composition roots should consume this contract instead of rebuilding
    /// it for individual panels.
    pub(crate) fn filesystem_root(&self, cx: &App) -> Option<String> {
        context::resolve_filesystem_root(
            self.context
                .identity()
                .project_root()
                .map(std::path::Path::to_path_buf),
            self.context_cwd(cx),
            dirs::home_dir(),
        )
    }

    /// The root and remote host identity the sidebar Explorer should browse.
    /// Whether it follows the pane's cwd or stays put is decided per pane
    /// (`context::resolve_explorer_root`).
    pub fn explorer_root(&self, cx: &App) -> Option<context::ExplorerTarget> {
        self.explorer_resolve(cx).0
    }

    /// Whether the Explorer currently follows the focused pane's cwd.
    pub fn explorer_follows(&self, cx: &App) -> bool {
        self.explorer_resolve(cx).1
    }

    /// Flip the focused pane between following and staying at its current root.
    pub fn toggle_explorer_follow(&mut self, cx: &mut Context<Self>) {
        let Some((_, pane)) = self.active_pane(cx) else {
            return;
        };
        let (target, follows) = self.explorer_resolve(cx);
        let mode = if follows {
            context::ExplorerMode::Pinned(target)
        } else {
            context::ExplorerMode::Follow
        };
        self.panes.record_mut(pane).explorer_mode = Some(mode);
        cx.notify();
    }

    fn explorer_resolve(&self, cx: &App) -> (Option<context::ExplorerTarget>, bool) {
        let mode = self
            .active_pane(cx)
            .and_then(|(_, pane)| self.panes.record(pane)?.explorer_mode.as_ref());
        let remote = self.active_remote_target(cx).map(|(host_id, session_id)| {
            labonair_explorer_host::RemoteExplorerTarget {
                host_id,
                session_id,
            }
        });
        let live = self
            .active_cwd(cx)
            .map(|path| labonair_explorer_host::ExplorerRootTarget { path, remote });
        let (target, follows) = context::resolve_explorer_root(
            mode,
            self.context
                .identity()
                .project_root()
                .map(std::path::Path::to_path_buf),
            live.clone(),
            self.sticky_roots.explorer(),
            dirs::home_dir(),
        );
        if let (true, Some(live)) = (follows, live) {
            self.sticky_roots.remember_explorer(live);
        }
        (target, follows)
    }

    /// The live SSH connection id backing the active tab's terminal, if any.
    fn active_ssh_session_id(&self, cx: &App) -> Option<String> {
        let (_, pane) = self.active_pane(cx)?;
        self.panes.ssh(pane).map(|ssh| ssh.ssh_id.clone())
    }

    /// Spawn the Workspace filesystem adapter for one Editor-owned finder
    /// generation. The root is passed explicitly and all traversal and
    /// canonicalization happen on the blocking runtime, never on GPUI's
    /// foreground thread.
    pub(crate) fn file_finder_listing(
        &self,
        filesystem_root: std::path::PathBuf,
        query: FileFinderQuery,
        generation: u64,
    ) -> tokio::task::JoinHandle<Result<FileFinderResult, String>> {
        crate::file_finder::spawn_listing(&self.tokio, filesystem_root, query, generation)
    }

    /// Return the repository root for workspace-owned Git surfaces.
    pub fn git_root(&self, cx: &App) -> Option<String> {
        context::resolve_git_root(
            self.context
                .identity()
                .project_root()
                .map(std::path::Path::to_path_buf),
            self.context_cwd(cx),
        )
    }

    /// The working directory of the active pane's shell, if known — feeds the
    /// status-bar cwd breadcrumb.
    pub(crate) fn active_cwd(&self, cx: &App) -> Option<String> {
        self.active_pane_location(cx).map(|location| location.dir())
    }

    /// What the status-bar breadcrumb shows for the active tab: the open
    /// file, else the location of the active pane.
    pub(crate) fn active_location(&self, cx: &App) -> Option<ActiveLocation> {
        self.active_file_path(cx)
            .map(ActiveLocation::File)
            .or_else(|| self.active_pane_location(cx))
    }

    /// The active SFTP side, else the shell's working directory (live, or the
    /// pane's anchor).
    fn active_pane_location(&self, cx: &App) -> Option<ActiveLocation> {
        let (_, pane) = self.active_pane(cx)?;
        if let Some(sftp) = self.panes.sftp(pane) {
            return Some(ActiveLocation::Sftp(sftp.view.read(cx).active_location()));
        }
        let cwd = self
            .panes
            .terminal(pane)
            .and_then(|entry| entry.view.read(cx).cwd())
            .or_else(|| self.panes.record(pane).and_then(|r| r.anchor.clone()))?;
        Some(ActiveLocation::Terminal {
            cwd,
            remote: self.active_ssh_session_id(cx).is_some(),
        })
    }

    /// Navigates what the breadcrumb describes: the active SFTP side, else
    /// the active terminal via `cd`.
    pub(crate) fn navigate_active_location(&self, path: String, cx: &mut Context<Self>) {
        let sftp = self
            .active_pane(cx)
            .and_then(|(_, pane)| self.panes.sftp(pane))
            .map(|sftp| sftp.view.clone());
        match sftp {
            Some(view) => view.update(cx, |view, cx| {
                let side = view.active_location().side;
                view.navigate_to(side, path, cx);
            }),
            None => crate::cwd_status_item::dispatch_cd(&path, cx),
        }
    }

    /// [`Self::active_cwd`], falling back to the last local one for focused
    /// panes that have neither a live cwd nor an anchor. Remote (SSH) cwds
    /// are never remembered: the fallback feeds local-only surfaces.
    fn context_cwd(&self, cx: &App) -> Option<String> {
        let live = self.active_cwd(cx);
        let remote = self.active_remote_target(cx).is_some();
        if let (Some(cwd), false) = (&live, remote) {
            self.sticky_roots.remember_cwd(cwd.clone());
        }
        live.or_else(|| self.sticky_roots.cwd())
    }

    /// The directory a pane opened right now is anchored to: the current
    /// workspace context (project root, else the focused pane's cwd/anchor),
    /// falling back to the opened file's own directory.
    pub(crate) fn anchor_dir(&self, file: Option<&str>, cx: &App) -> Option<String> {
        self.git_root(cx).or_else(|| {
            let parent = std::path::Path::new(file?).parent()?;
            Some(parent.to_string_lossy().into_owned())
        })
    }

    /// Pin `pane` to `dir` (see [`PaneRecord::anchor`]).
    pub(crate) fn set_pane_anchor(&mut self, pane: PaneId, dir: Option<String>) {
        match dir {
            Some(dir) => {
                self.panes.record_mut(pane).anchor = Some(dir);
            }
            None => {
                if let Some(record) = self.panes.existing_mut(pane) {
                    record.anchor = None;
                }
            }
        }
    }

    /// The working directory to seed a freshly spawned local terminal with.
    /// Prefers the active pane's live cwd, so splits/new tabs keep following
    /// wherever the user already `cd`-ed to; falls back to the active space's
    /// project root when there is no live cwd yet (e.g. the first terminal
    /// opened in a brand-new Project space), and finally to the shell's own
    /// default (home) when there is no project scope either.
    pub(crate) fn terminal_spawn_cwd(&self, cx: &App) -> Option<String> {
        context::resolve_terminal_cwd(
            self.context_cwd(cx),
            self.context
                .identity()
                .project_root()
                .map(std::path::Path::to_path_buf),
        )
    }
}

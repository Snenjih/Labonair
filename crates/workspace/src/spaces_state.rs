// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `SpacesUi` — the interaction state of the Spaces popover, the Tabs sidebar
//! Spaces section and the Recent Projects list (ADR 0023).
//!
//! The Space catalog itself stays in [`SpaceStore`](crate::spaces::SpaceStore);
//! this controller owns only what the two presentations share: open surfaces,
//! collapse state, the inline rename target, the new-space search field and
//! the persisted project MRU.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui::{App, Entity, FocusHandle};
use labonair_ui_kit::InputState;

use crate::close_commands::PendingSpaceRemoval;
use crate::menu_slot::MenuSlot;
use crate::recent_projects::{self, RecentProject, RecentProjectsList};
use crate::spaces::{SpaceId, SpaceStore};
use crate::spaces_ui::SpacePickerState;
use crate::WorkspaceDirs;

pub struct SpacesUi {
    /// One surface for both modes: the catalog or the new-space list.
    pub(crate) picker: MenuSlot<SpacePickerState>,
    /// The per-space "..." menu: `(space id, anchor)`.
    pub(crate) actions_menu: MenuSlot<(SpaceId, gpui::Point<gpui::Pixels>)>,
    /// Collapsed spaces, shared by the popover and the Tabs sidebar.
    pub(crate) collapsed: HashSet<SpaceId>,
    /// Space whose name is being edited in the workspace rename input.
    pub(crate) rename: Option<SpaceId>,
    /// MRU of project folders opened via Spaces; independent of the catalog so
    /// a closed Space's project stays one click away.
    pub(crate) recent_projects: RecentProjectsList,
    pub(crate) recent_projects_open: bool,
    /// Filter field shared by the new-space picker in both anchors.
    pub(crate) new_space_search: Entity<InputState>,
    pub(crate) picker_focus: FocusHandle,
    pub(crate) menu_focus: FocusHandle,
    pub(crate) picker_refocus: bool,
    /// The Space removal waiting in the confirm dialog.
    pub(crate) pending_removal: Option<PendingSpaceRemoval>,
}

impl SpacesUi {
    pub(crate) fn new(
        recent_projects: RecentProjectsList,
        new_space_search: Entity<InputState>,
        picker_focus: FocusHandle,
        menu_focus: FocusHandle,
    ) -> Self {
        Self {
            picker: MenuSlot::new(),
            actions_menu: MenuSlot::new(),
            collapsed: HashSet::new(),
            rename: None,
            recent_projects,
            recent_projects_open: false,
            new_space_search,
            picker_focus,
            menu_focus,
            picker_refocus: false,
            pending_removal: None,
        }
    }

    /// Records `root` in the persisted Recent Projects list (best-effort disk
    /// write); every path that roots a Space at a project folder goes here.
    pub(crate) fn record_recent(&mut self, root: PathBuf, cx: &App) {
        self.recent_projects.record(root);
        recent_projects::save(&WorkspaceDirs::data(cx), &self.recent_projects);
    }

    /// Recent projects matching the new-space search field (case-insensitive
    /// substring on name or path; empty matches all), minus folders that
    /// already root a Space.
    pub(crate) fn filtered_recent(
        &self,
        spaces: &Entity<SpaceStore>,
        cx: &App,
    ) -> Vec<RecentProject> {
        let query = self.new_space_search.read(cx).value().trim().to_lowercase();
        let space_roots = spaces
            .read(cx)
            .spaces()
            .iter()
            .filter_map(|space| {
                space
                    .identity
                    .project_root()
                    .map(std::path::Path::to_path_buf)
            })
            .collect::<HashSet<_>>();
        self.recent_projects
            .entries()
            .iter()
            .filter(|entry| {
                !space_roots.contains(&entry.root)
                    && (query.is_empty()
                        || entry.name.to_lowercase().contains(&query)
                        || entry.root.to_string_lossy().to_lowercase().contains(&query))
            })
            .cloned()
            .collect()
    }
}

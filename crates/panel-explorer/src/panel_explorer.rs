// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Sidebar file explorer.
//!
//! A per-directory node map (`idle | loading | loaded | error`), a `generation`
//! counter that a slow `readDir` compares against so a stale response can't
//! overwrite a scope the user has since navigated away from, lazy loading of
//! only the visible subtree, a `showHidden` toggle that invalidates the cache,
//! and a flatten pass that turns the node map into an ordered row list. That
//! state machine lives in [`TreeModel`] (pure, unit-tested); [`ExplorerView`]
//! wraps it with the GPUI rendering, async filesystem calls and the watcher.
//!
//! The filesystem work runs in-process through [`labonair_filesystem`]
//! (`tree::read_dir_page` + `mutate::{create_file_sync, create_dir_sync,
//! rename_sync, delete_sync}`) on `cx.background_executor()`.
//!
//! * Rows render into a plain `overflow_y_scroll` column. The per-directory
//!   500-entry page cap and lazy loading keep the element count bounded.
//! * The directory watcher is embedded in this entity via
//!   `notify-debouncer-mini` (300 ms debounce, non-recursive, watch-set synced
//!   to the loaded directories).
//! * File and folder icons come from the active built-in icon theme.

// Crate root: this file is the `labonair-panel-explorer` lib root.
// The `theme` module resolves `crate::…` paths against its
// new home crate.

pub(crate) mod theme {
    pub(crate) use labonair_theme::store::*;
}

mod actions;
pub mod command_provider;
mod model;
mod problems;

pub use model::DiagnosticSeverity;
use model::*;
use rows::*;
mod render;
mod rows;
mod search_ops;
use labonair_git::{GitService, GitStatus};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, px, uniform_list, App, AppContext, ClickEvent, Context, Entity, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, Task, UniformListScrollHandle, Window,
};

use labonair_settings::{ExplorerQuickAction, ExplorerSettings, Settings as _};
use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{new_debouncer, Debouncer};

use labonair_filesystem::{mutate, tree};
use tokio::runtime::Handle as TokioHandle;

use crate::theme::ThemeStore;
use labonair_activity_ui::{try_activity_center, ActivityCenter, ActivityDraft, ActivityKind};
use labonair_commands_core::{CommandId, Decision};
use labonair_explorer_host::{ExplorerHost, ExplorerRootTarget, RemoteExplorerTarget};
use labonair_notifications::{notification_center, Notification, NotificationActionEvent};
use labonair_ui_kit::{
    button, chevron_icon_path, context_menu, icon_button_builder, icon_for_path,
    search_clear_button, search_field, search_input, svg_artwork, svg_path, text_input, tree_row,
    ButtonSize, ButtonVariant, IconName, InputEvent, InputState, MenuClick, MenuItem, Palette,
    PresenceSlot, TreeRowState,
};

const OPEN_DESTINATION_ACTION: &str = "explorer.open-destination";

#[derive(Clone, Debug)]
pub enum ExplorerEvent {
    OpenDestination,
}

/// A menu action expressed against the view + window (wrapped into a
/// [`MenuClick`] by `render_context_menu`).
type ExpAct = Box<dyn Fn(&mut ExplorerView, &mut Window, &mut Context<ExplorerView>)>;

const PAGE_LIMIT: usize = tree::DEFAULT_LOCAL_PAGE_LIMIT;
const INDENT: f32 = 12.0;
const WATCH_DEBOUNCE: Duration = Duration::from_millis(300);
const DRAIN_INTERVAL: Duration = Duration::from_millis(400);
/// Bounds for the project-wide search walk — deep enough for a
/// normal project, capped so a pathological tree can't stall the walk.
const SEARCH_MAX_DEPTH: usize = 8;
const SEARCH_MAX_VISITS: usize = 4000;

/// `DraggedPaths` / `quote_paths` live in the shared
/// `labonair-explorer-host` value crate so the terminal view can
/// accept explorer-row drops without either module depending on the other.
pub use labonair_explorer_host::{quote_paths, DraggedPaths};

fn path_argument(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn paths_argument(paths: Vec<PathBuf>) -> Vec<String> {
    paths.iter().map(|path| path_argument(path)).collect()
}

/// Build the Explorer contribution for the workspace-owned panel registry.
pub fn panel_registration(
    view: &Entity<ExplorerView>,
    cx: &App,
) -> labonair_panel::PanelRegistration {
    use labonair_panel::{AnyPanelHandle, Panel, PanelRegistration};

    let handle = view.clone();
    let registration = PanelRegistration {
        persistent_name: ExplorerView::persistent_name(),
        default_position: view.read(cx).position(cx),
        icon: view.read(cx).icon(),
        build: Arc::new(move |_window, _cx| Arc::new(handle.clone()) as AnyPanelHandle),
    };
    registration
}

/// The little chip that follows the pointer while dragging explorer rows.
pub struct DragPreview {
    label: SharedString,
    palette: Palette,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py(px(2.0))
            .rounded_sm()
            .bg(self.palette.popover)
            .text_color(self.palette.popover_fg)
            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
            .child(self.label.clone())
    }
}

pub struct ExplorerView {
    git: Option<Arc<dyn GitService>>,
    theme: Entity<ThemeStore>,
    /// Narrow open-file / open-terminal / open-preview / active-file contract.
    /// The composition root wires it to the active workspace; this view never
    /// holds the workspace entity.
    host: ExplorerHost,
    tokio: TokioHandle,
    model: TreeModel,
    selection: Vec<PathBuf>,
    clipboard: Option<Clipboard>,
    drop_target: Option<PathBuf>,
    edit_buffer: String,
    /// Real text field backing the inline create/rename row.
    /// Lazily created on `begin_create` / `begin_rename` (needs a `Window`).
    edit_field: Option<Entity<InputState>>,
    /// Collapsible file-name filter below the Explorer toolbar. Keep the native input entity alive while
    /// it is visible so it retains focus, selection and IME state.
    search_open: bool,
    search_field: Option<Entity<InputState>>,
    context_menu: Option<(PathBuf, Point<Pixels>)>,
    /// The compact root row's `…` overflow menu anchor.
    overflow_menu: Option<Point<Pixels>>,
    /// Last painted panel width — decides whether the toolbar actions render
    /// as inline icon buttons or collapse into the `…` overflow menu.
    measured_width: Option<Pixels>,
    /// Delete confirmation dialog (paths + exit-fade state).
    confirm_delete: PresenceSlot<Vec<PathBuf>>,
    pending_delete: Option<labonair_commands::DecisionSender>,
    focus: FocusHandle,
    /// Virtual-list scroll handle — drives sticky-ancestor computation and
    /// active-file reveal.
    scroll: UniformListScrollHandle,
    /// The file open in the active editor (for auto-reveal).
    active_file: Option<PathBuf>,
    notification_destinations: HashMap<u64, PathBuf>,
    /// A pending "scroll the tree to this path" request, serviced in `render`.
    pending_reveal: Option<PathBuf>,
    /// `absolute path → git status char`, local roots only.
    git_status: HashMap<PathBuf, char>,
    /// Typed diagnostic hook — no source feeds it yet.
    diagnostics: HashMap<PathBuf, DiagnosticSeverity>,
    /// Extra project-wide search hits from the bounded async FS walk
    /// beyond what the lazily-loaded model already holds.
    search_hits: Vec<(PathBuf, String, usize, bool)>,
    /// Bumped per walk so a slow response for a stale query is discarded.
    search_gen: u64,
    /// A bounded FS walk is in flight — drives the in-panel progress hint.
    search_walking: bool,
    /// Parent directories flagged dirty by the watcher, drained on a timer.
    dirty: Arc<Mutex<HashSet<PathBuf>>>,
    watched: HashSet<PathBuf>,
    debouncer: Option<Debouncer<RecommendedWatcher>>,
    _drain: Task<()>,
}

impl EventEmitter<ExplorerEvent> for ExplorerView {}

/// [`Panel`](labonair_panel::Panel) wiring.
///
/// The explorer docks on the **left** at **260 px**, comfortably above the
/// shell's 180 px `SIDEBAR_MIN` floor (also the
/// [`min_size`](labonair_panel::Panel::min_size) here). A vertical file tree is
/// only meaningful in a side dock, so the bottom dock is rejected. Dock
/// move/persistence is owned by the dock model; [`set_position`] is a no-op and
/// [`position`] reports the compile-time default.
impl labonair_panel::Panel for ExplorerView {
    fn persistent_name() -> &'static str {
        "explorer"
    }

    fn title(&self, _cx: &App) -> SharedString {
        "Explorer".into()
    }

    fn icon(&self) -> labonair_panel::PanelIcon {
        labonair_panel::PanelIcon::Explorer
    }

    fn position(&self, _cx: &App) -> labonair_panel::DockPosition {
        labonair_panel::DockPosition::Left
    }

    fn position_is_valid(&self, position: labonair_panel::DockPosition) -> bool {
        matches!(
            position,
            labonair_panel::DockPosition::Left | labonair_panel::DockPosition::Right
        )
    }

    fn set_position(
        &mut self,
        _position: labonair_panel::DockPosition,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        // The dock model owns the position; nothing to persist here.
    }

    fn default_size(&self, _cx: &App) -> gpui::Pixels {
        gpui::px(260.0)
    }

    fn min_size(&self) -> Option<gpui::Pixels> {
        Some(gpui::px(180.0))
    }
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Source-Control panel — Git status & staging.
//!
//! [`GitPanelView`] is the Source Control sidebar panel. It polls the Git
//! capability's batched [`git_get_workspace_state`] for the repo at the active
//! working directory, renders changed files categorised into Conflicts / Staged
//! / Unstaged / Untracked, lets the user stage/unstage whole files, whole
//! sections and individual hunks, shows a unified-diff preview for the selected
//! file, and drives commit / pull / push / fetch.
//!
//! The Git logic is supplied through `labonair_git::GitService`; this view only
//! owns presentation state and dispatches asynchronous capability calls.
//!
//! Polling uses a *generation guard* (`target_gen`, bumped only on a genuine
//! repo/session change) plus an in-flight flag so a slow response for a
//! previous target can never overwrite a newer target's state.

mod branches;
mod change_list;
mod change_list_view;
mod chrome;
pub mod command_provider;
mod commit;
mod commit_mode;
mod diff_navigation;
mod fields;
mod footer;
pub mod git_change_row;
pub mod git_text;
mod history;
mod history_row;
mod menus;
mod operations;
mod problems;
pub mod project_diff;
mod refresh;
mod stashes;
mod sync;
mod tags;

use crate::change_list::{bucketize, flatten_git, flatten_git_tree, Buckets, Section, Sections};
use crate::change_list_view::git_list_element;
use crate::chrome::WidthClass;
use crate::commit_mode::RepoOperation;
use crate::history::{CommitLog, PanelMode};
use crate::refresh::POLL_INTERVAL;
use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, px, uniform_list, App, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Pixels, Point, Render, SharedString, Styled,
    Window,
};
use labonair_activity_ui::{try_activity_center, ActivityDraft, ActivityKind};
use labonair_commands::DecisionSender;
use labonair_git::{GitService, WorkspaceGitState};
use labonair_theme::store::ThemeStore;
use labonair_ui_kit::{
    segmented_control, ConfirmPrompt, InputState, Palette, SegmentSize, SegmentVariant,
};
use std::{collections::HashMap, sync::Arc};
use tokio::runtime::Handle as TokioHandle;

/// Build the Source Control contribution for the workspace-owned panel registry.
pub fn panel_registration(
    view: &Entity<GitPanelView>,
    cx: &App,
) -> labonair_panel::PanelRegistration {
    use labonair_panel::{AnyPanelHandle, Panel, PanelRegistration};

    let handle = view.clone();
    let registration = PanelRegistration {
        persistent_name: GitPanelView::persistent_name(),
        default_position: view.read(cx).position(cx),
        icon: view.read(cx).icon(),
        build: Arc::new(move |_window, _cx| Arc::new(handle.clone()) as AnyPanelHandle),
    };
    registration
}

// The panel and workspace Project Diff surface share one implementation.
// Re-exported for the pre-existing public API surface.
pub use labonair_editor::unified::{
    build_hunk_patch, is_whole_file_single_hunk, parse_diff_hunks, DiffHunk, FileDiff,
};

/// Current `scmFileTree` setting (`false` when settings are not yet loaded, e.g.
/// in headless tests).
fn scm_file_tree_setting(cx: &App) -> bool {
    use labonair_settings::Settings as _;
    labonair_settings::ScmSettings::try_get(cx)
        .map(|s| s.file_tree())
        .unwrap_or(false)
}

/// Which native text field currently receives key events.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    BranchFilter,
    NewBranchName,
    NewBranchFrom,
    TagName,
    TagMessage,
    TagFrom,
    StashMsg,
    Rename,
}

/// The currently selected file (highlighted in the list; focused in the
/// workspace Project Diff item).
#[derive(Clone, PartialEq, Eq)]
struct Selected {
    path: String,
    /// `true` → diff index↔HEAD; `false` → diff worktree↔index.
    staged: bool,
    untracked: bool,
}

/// Which transient header/footer popover menu is open, and where.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelMenu {
    ViewOptions,
    Overflow,
    Repo,
    Commit,
}

struct PendingGitConfirmation {
    prompt: ConfirmPrompt,
    reply: DecisionSender,
}

pub struct GitPanelView {
    git: std::sync::Arc<dyn GitService>,
    tokio: TokioHandle,
    theme: Entity<ThemeStore>,
    focus: FocusHandle,

    /// Directory the panel points at (the active terminal cwd).
    root: Option<String>,
    /// SSH host backing the active remote repository, if any.
    host_id: Option<String>,
    /// Remote SSH session id, if the target is remote (local repos: `None`).
    session_id: Option<String>,
    /// Resolved repository root (`git rev-parse --show-toplevel`).
    repo_root: Option<String>,
    is_repo: bool,
    poll_error: Option<String>,

    state: Option<WorkspaceGitState>,

    target_gen: u64,
    last_target: Option<(Option<String>, Option<String>, Option<String>)>,
    refreshing: bool,
    /// Horizontal room measured from the panel's own bounds.
    width_class: WidthClass,
    op_in_progress: bool,
    /// Identity of the repo-wide op in flight (progress / disable derivation).
    repo_op: RepoOperation,

    /// Panel information mode — `Changes` list vs `History` commit log.
    mode: PanelMode,
    /// Tree vs flat presentation of the change list.
    file_tree: bool,

    collapsed: std::collections::HashSet<u8>,
    /// Collapsed directory nodes (tree presentation), keyed by dir path.
    dir_collapsed: std::collections::HashSet<String>,

    selected: Option<Selected>,
    /// Open source-control file right-click menu: `(path, section, cursor)`.
    file_menu: Option<(String, Section, Point<Pixels>)>,
    /// Open header/footer popover menu: `(which, anchor)`.
    panel_menu: Option<(PanelMenu, Point<Pixels>)>,
    /// A command awaiting the user's decision.
    pending_confirmation: Option<PendingGitConfirmation>,

    /// Real text input; created lazily in `render` (needs a `Window`).
    commit_input: Option<Entity<InputState>>,
    /// Tracked from `InputEvent::Focus`/`Blur` — `commit_input` strips
    /// gpui-component's own focus border (`.focus_bordered(false)`) to blend
    /// into the panel, so this drives the composer's own focus ring instead.
    commit_input_focused: bool,
    field_inputs: HashMap<Field, Entity<InputState>>,
    _field_input_subscriptions: Vec<gpui::Subscription>,
    /// Seed text before the input exists (tests / first paint).
    commit_seed: String,
    commit_error: Option<String>,
    /// `--amend` toggle.
    amend: bool,
    /// Expanded (taller) composer.
    commit_expanded: bool,

    // ── history mode ──
    history: CommitLog,
    history_loading: bool,
    /// Last `git log` failure, shown in place of the list.
    history_error: Option<String>,
    /// Keyboard-focused history row (also the click highlight).
    history_selected: Option<usize>,
    /// Open history right-click menu: `(row index, cursor anchor)`.
    history_menu: Option<(usize, Point<Pixels>)>,

    branch_picker_open: bool,
    branch_filter: String,
    checkout_error: Option<String>,
    remotes_collapsed: bool,
    /// Branch currently being renamed inline (its row shows a text field).
    rename_target: Option<String>,
    rename_buf: String,

    // ── new-branch form ──
    new_branch_open: bool,
    new_branch_name: String,
    new_branch_from: String,
    new_branch_checkout: bool,
    new_branch_error: Option<String>,

    tags_collapsed: bool,
    new_tag_open: bool,
    new_tag_name: String,
    new_tag_message: String,
    new_tag_from: String,
    tag_error: Option<String>,
    delete_confirm_tag: Option<String>,

    stash_collapsed: bool,
    stash_form_open: bool,
    stash_msg: String,
    /// Stash entry (index, hash) pending a drop confirmation.
    drop_confirm_stash: Option<(u32, String)>,

    active_field: Option<Field>,
}

impl Focusable for GitPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl GitPanelView {
    pub fn new(
        git: std::sync::Arc<dyn GitService>,
        tokio: TokioHandle,
        theme: Entity<ThemeStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();

        // Pick up external edits to `scmFileTree`.
        if cx.has_global::<labonair_settings::SettingsStore>() {
            cx.observe_global::<labonair_settings::SettingsStore>(|this, cx| {
                this.file_tree = scm_file_tree_setting(cx);
                cx.notify();
            })
            .detach();
        }
        let file_tree = scm_file_tree_setting(cx);

        // Poll loop — stops when the view is dropped.
        cx.spawn(async move |this, cx| loop {
            let interval = this
                .read_with(cx, |this, _| this.poll_interval())
                .unwrap_or(POLL_INTERVAL);
            cx.background_executor().timer(interval).await;
            if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                break;
            }
        })
        .detach();

        Self {
            git,
            tokio,
            theme,
            focus: cx.focus_handle(),
            root: None,
            host_id: None,
            session_id: None,
            repo_root: None,
            is_repo: false,
            poll_error: None,
            state: None,
            target_gen: 0,
            last_target: None,
            refreshing: false,
            width_class: WidthClass::default(),
            op_in_progress: false,
            repo_op: RepoOperation::Idle,
            mode: PanelMode::Changes,
            file_tree,
            collapsed: std::collections::HashSet::new(),
            dir_collapsed: std::collections::HashSet::new(),
            selected: None,
            file_menu: None,
            panel_menu: None,
            pending_confirmation: None,
            commit_input: None,
            commit_input_focused: false,
            field_inputs: HashMap::new(),
            _field_input_subscriptions: Vec::new(),
            commit_seed: String::new(),
            commit_error: None,
            amend: false,
            commit_expanded: false,
            history: CommitLog::default(),
            history_loading: false,
            history_error: None,
            history_selected: None,
            history_menu: None,
            branch_picker_open: false,
            branch_filter: String::new(),
            checkout_error: None,
            remotes_collapsed: true,
            rename_target: None,
            rename_buf: String::new(),
            new_branch_open: false,
            new_branch_name: String::new(),
            new_branch_from: String::new(),
            new_branch_checkout: true,
            new_branch_error: None,
            tags_collapsed: true,
            new_tag_open: false,
            new_tag_name: String::new(),
            new_tag_message: String::new(),
            new_tag_from: String::new(),
            tag_error: None,
            delete_confirm_tag: None,
            stash_collapsed: true,
            stash_form_open: false,
            stash_msg: String::new(),
            drop_confirm_stash: None,
            active_field: None,
        }
    }
}

impl GitPanelView {
    /// Zero-cost canvas that reports the panel width; the class only changes
    /// (and re-renders) when a threshold is crossed.
    fn width_probe(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let current = self.width_class;
        canvas(
            move |bounds, window, cx| {
                let class = WidthClass::from_width(bounds.size.width.into());
                if class == current {
                    return;
                }
                let view = view.clone();
                window.defer(cx, move |_window, cx| {
                    view.update(cx, |this, cx| {
                        this.width_class = class;
                        cx.notify();
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

impl Render for GitPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span =
            tracing::trace_span!(target: "labonair::perf", "render", view = "scm_panel").entered();
        let theme = self.theme.read(cx);
        let c = Palette::from_theme(theme);
        let modified = theme.status_modified();
        self.ensure_commit_input(window, cx);

        let mut root = div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_field_key))
            .flex()
            .flex_col()
            .size_full()
            .relative()
            // Framed docks: the card supplies the (glass) surface; flush paints it.
            .when_some(c.dock_surface(), |el, fill| el.bg(fill))
            .text_color(c.sidebar_fg)
            .child(self.width_probe(cx))
            .children(labonair_ui_kit::render_probe::enter("scm_panel", cx));
        let confirmation = self.render_confirmation(window, cx);

        if !self.is_repo {
            return root
                .child(self.render_no_repo(c, cx))
                .children(confirmation);
        }
        self.ensure_field_inputs(window, cx);

        // Panel-owned tab bar: Changes | History (two real information modes).
        let mode_key = match self.mode {
            PanelMode::Changes => "changes",
            PanelMode::History => "history",
        };
        let change_count = self
            .state
            .as_ref()
            .map(|state| {
                state.status.staged.len()
                    + state.status.unstaged.len()
                    + state.status.untracked.len()
            })
            .unwrap_or(0);
        root = root.child(
            div()
                .flex()
                .items_center()
                .h(px(34.0))
                .w_full()
                .px(px(4.0))
                .child(
                    segmented_control("git-tabs", c, mode_key)
                        .variant(SegmentVariant::Flat)
                        .size(SegmentSize::Md)
                        .segment("changes", format!("Changes ({change_count})"))
                        .segment("history", "History")
                        .on_select(cx.listener(|this, key: &SharedString, _w, cx| {
                            let mode = if key.as_ref() == "history" {
                                PanelMode::History
                            } else {
                                PanelMode::Changes
                            };
                            this.set_mode(mode, cx);
                        })),
                ),
        );

        if self.mode == PanelMode::History {
            return root
                .child(self.render_history(c, cx))
                .children(confirmation);
        }

        let buckets = self
            .state
            .as_ref()
            .map(|s| bucketize(&s.status))
            .unwrap_or(Buckets {
                conflicted: vec![],
                staged: vec![],
                unstaged: vec![],
                untracked: vec![],
            });

        root = root.child(self.render_changes_header(&buckets, c, cx));

        if !self.stash_collapsed {
            root = root.child(self.render_stash_panel(c, cx));
        }

        // Flattened, virtualised change list (§12.5) — tree or flat over one
        // change model.
        let sections: Sections<'_> = [
            (Section::Conflicts, "Conflicts", &buckets.conflicted),
            (Section::Staged, "Staged", &buckets.staged),
            (Section::Unstaged, "Changes", &buckets.unstaged),
            (Section::Untracked, "Untracked", &buckets.untracked),
        ];
        let sel = self.selected.as_ref().map(|s| s.path.as_str());
        let entries = if self.file_tree {
            flatten_git_tree(&sections, &self.collapsed, &self.dir_collapsed, sel)
        } else {
            flatten_git(&sections, &self.collapsed, sel)
        };
        let row_h = c.density_tokens().tree_row_height();
        let view = cx.entity();
        let width = self.width_class;
        let list = uniform_list("git-file-list", entries.len(), move |range, _win, cx| {
            let _span = tracing::trace_span!(
                target: "labonair::perf",
                "scm_viewport_build",
                built = range.len(),
                total = entries.len()
            )
            .entered();
            range
                .map(|i| git_list_element(&entries[i], c, modified, row_h, width, &view, cx))
                .collect::<Vec<_>>()
        })
        .flex_1()
        .py(px(2.0));

        root.child(list)
            .child(self.render_branch_picker(c, cx))
            .child(self.render_footer(c, cx))
            .child(self.render_commit_composer(c, cx))
            .children(self.render_file_menu(cx))
            .children(self.render_panel_menu(c, cx))
            .children(confirmation)
    }
}

/// [`Panel`](labonair_panel::Panel) wiring.
///
/// Source Control docks on the **left** at **300 px**, which gives the
/// two-column status list and inline diff room without crowding. It is a
/// vertical list, so only side docks are valid. The dock model owns the
/// position; [`set_position`] is a no-op.
impl labonair_panel::Panel for GitPanelView {
    fn persistent_name() -> &'static str {
        "source-control"
    }

    fn title(&self, _cx: &App) -> SharedString {
        "Source Control".into()
    }

    fn icon(&self) -> labonair_panel::PanelIcon {
        labonair_panel::PanelIcon::SourceControl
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

    fn default_size(&self, _cx: &App) -> Pixels {
        px(300.0)
    }

    fn min_size(&self) -> Option<Pixels> {
        Some(px(200.0))
    }
}

#[cfg(test)]
mod tests {}

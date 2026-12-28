// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The browser view.

mod browser_prefs;
mod clip_ops;
mod clipboard;
mod command_ops;
mod connection;
mod context_menu;
mod delete_confirm;
mod dialogs;
mod drag_ghost;
mod editing;
mod entries;
mod external_drop;
mod file_drag;
mod list_view;
mod navigation;
mod pane;
mod pane_layout;
mod pane_view;
mod paths;
mod quick_actions;
mod rows;
mod selection;

use crate::command_provider;
use crate::view::browser_prefs::sftp_browser_settings;
use crate::view::connection::Conn;
use crate::view::context_menu::Menu;
use crate::view::dialogs::{PermDialog, PropsDialog};
use crate::view::pane::Pane;
use drag_ghost::*;
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, App, AppContext, ClickEvent, Context, Entity, EventEmitter, ExternalPaths,
    FocusHandle, Focusable, InteractiveElement, IntoElement, MouseDownEvent, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Timer, UniformListScrollHandle,
    Window,
};
use labonair_activity_ui::{try_activity_center, ActivityDraft, ActivityKind};
use labonair_commands::DecisionSender;
use labonair_commands_core::{CommandId, Decision};
use labonair_filesystem::{mutate, tree};
use labonair_settings::{SettingsStore, SftpColumn, SftpPaneLayout, SftpQuickAction};
use labonair_sftp::{SftpBrowserService, SftpSessionHandle, SftpSessionService};
use labonair_ssh::{SshConnectionService, SshRemoteCommandService};
use labonair_theme::store::ThemeStore;
use labonair_transfers::TransferHandle;
use labonair_ui_kit::{
    button, divider, icon_for_path, tree_row, Axis, BlinkCursor, ButtonSize, ButtonVariant,
    IconName, Palette, Presence, Tooltip,
};
use labonair_util::size::format_bytes;
use rows::*;
use serde_json::{json, Value};
use std::rc::Rc;
use tokio::runtime::Handle as TokioHandle;

/// Which of the two panes a location or action belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Local,
    Remote,
}

struct PendingDelete {
    paths: Vec<String>,
    reply: DecisionSender,
}

/// A browsable location: one pane and the directory it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpLocation {
    pub side: Side,
    pub path: String,
}

impl SftpLocation {
    fn new(side: Side, path: &str) -> Self {
        Self {
            side,
            path: path.to_string(),
        }
    }

    pub fn remote(&self) -> bool {
        self.side == Side::Remote
    }
}

/// SFTP view → workspace notifications.
pub enum SftpEvent {
    /// The connection notice asks for the connection log.
    RequestLog { session_id: String },
    /// Result of the remote SSH/SFTP connection attempt — drives the shared
    /// connecting screen (`ConnectionStatusStore`). `error` is `None` on success.
    ConnResult {
        session_id: String,
        error: Option<String>,
    },
    /// The active pane or the directory it shows changed.
    LocationChanged(SftpLocation),
}

/// Payload of a pointer-drag of one or more rows from one pane to the other.
/// Dropping on the opposite pane queues an upload/download.
#[derive(Clone)]
pub(crate) struct SftpDrag {
    pub from: Side,
    pub paths: Vec<String>,
}

pub struct SftpView {
    ssh: std::sync::Arc<dyn SshConnectionService>,
    ssh_remote: std::sync::Arc<dyn SshRemoteCommandService>,
    sftp_session: std::sync::Arc<dyn SftpSessionService>,
    sftp_browser: std::sync::Arc<dyn SftpBrowserService>,
    tokio: TokioHandle,
    theme: Entity<ThemeStore>,
    /// The SSH/SFTP session id (shared registry key).
    session_id: String,
    commands: SftpCommandDispatch,
    transfers: TransferHandle,
    host_id: String,
    host_label: SharedString,
    conn: Conn,
    /// Connection log shown inside the connection notice, while toggled on.
    conn_log: Option<Vec<String>>,
    sftp_handle: Option<SftpSessionHandle>,
    local: Pane,
    remote: Pane,
    /// Visible metadata columns, in display order (from `fileManager` settings,
    /// reorderable by dragging the column headers).
    columns: Vec<SftpColumn>,
    /// Per-column pixel width, indexed by [`column_ord`]. Persisted to
    /// `fileManager.sftpColumnWidths` once a resize drag ends.
    col_widths: [f32; 5],
    /// Local-pane fraction (`0.2..0.8`) of the draggable split between the
    /// local and remote panes. Persisted to `fileManager.sftpSplitRatio`
    /// once a split-drag ends.
    split_ratio: f32,
    /// Panes shown; persisted to `fileManager.sftpPaneLayout` on change.
    pane_layout: SftpPaneLayout,
    /// Which resize gesture (if any) is currently in progress — set at the
    /// drag's `on_drag` start, read and cleared by the shared left
    /// mouse-up handler, which persists the final value exactly once
    /// rather than on every `on_drag_move` frame (each settings write is a
    /// synchronous file read+patch+rename on the UI thread).
    resizing: Option<ResizeKind>,
    /// Toolbar buttons of each pane, in display order.
    quick_actions: Vec<SftpQuickAction>,
    /// Alternating row background.
    zebra: bool,
    /// Show the synthetic `..` row at the top of non-root directories.
    show_up_folder: bool,
    /// Relative (`13d ago`) vs absolute timestamps in the list.
    relative_times: bool,
    menu: Option<Menu>,
    /// Items marked by Copy or Cut, pasted into the active pane.
    clip: Option<clipboard::FileClip>,
    perm: Option<PermDialog>,
    confirm_delete: Option<PendingDelete>,
    props: Option<PropsDialog>,
    /// Exit-fade state of the two dialogs; the dialog data stays set while
    /// its surface fades out and is dropped by `tick_dialogs`.
    perm_fade: Presence,
    props_fade: Presence,
    /// Which pane currently owns keyboard focus — drives the visible focus
    /// ring and which pane arrow/Enter/F2/Delete/Backspace act on.
    active_pane: Side,
    /// Last location published through [`SftpEvent::LocationChanged`].
    published_location: Option<SftpLocation>,
    local_focus: FocusHandle,
    remote_focus: FocusHandle,
    /// The pane a row-drag currently originates from, if any — dims that
    /// pane's body for the duration of the drag. Set from the dragged row's
    /// `on_drag` constructor (GPUI's drag-start hook); cleared on the next
    /// left mouse-up, which GPUI guarantees fires whether the drag lands on
    /// a valid target, an invalid one, or empty space.
    /// The current row-drag already offered itself to the OS; set at the
    /// drag's start, so the native hand-off is attempted once per drag.
    native_drag_declined: bool,
    edit_focus: FocusHandle,
    dialog_focus: FocusHandle,
    /// Drives the caret blink for every hand-rolled field on this view (path
    /// edit, name filter, rename, chmod) — only one is ever focused at once.
    blink: Entity<BlinkCursor>,
    _blink_obs: Subscription,
    /// `cx.on_focus`/`cx.on_blur` need a `Window`, which `new()` doesn't
    /// have — wired lazily on first render instead.
    blink_focus_wired: bool,
    _blink_focus_subs: Vec<Subscription>,
    edit_focused: bool,
    dialog_focused: bool,
}

/// The connection, remote-command and browsing capabilities an [`SftpView`]
/// is built on.
pub struct SftpServices {
    pub ssh: std::sync::Arc<dyn SshConnectionService>,
    pub ssh_remote: std::sync::Arc<dyn SshRemoteCommandService>,
    pub sftp_session: std::sync::Arc<dyn SftpSessionService>,
    pub sftp_browser: std::sync::Arc<dyn SftpBrowserService>,
    pub transfers: TransferHandle,
    pub commands: SftpCommandDispatch,
}

/// Dispatches an SFTP view action through its owner command provider.
pub type SftpCommandCallback = Rc<dyn Fn(CommandId, Value, &mut App)>;

#[derive(Clone)]
pub struct SftpCommandDispatch {
    pub open_local_file: CommandId,
    pub edit_host: CommandId,
    pub new_terminal: CommandId,
    pub new_ssh: CommandId,
    pub dispatch_app: SftpCommandCallback,
    pub dispatch_pane: SftpCommandCallback,
}

impl EventEmitter<SftpEvent> for SftpView {}

impl Focusable for SftpView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        match self.active_pane {
            Side::Local => self.local_focus.clone(),
            Side::Remote => self.remote_focus.clone(),
        }
    }
}

impl SftpView {
    pub fn new(
        services: SftpServices,
        tokio: TokioHandle,
        theme: Entity<ThemeStore>,
        session_id: String,
        host_id: String,
        host_label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let SftpServices {
            ssh,
            ssh_remote,
            sftp_session,
            sftp_browser,
            transfers,
            commands,
        } = services;
        let home = dirs::home_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "/".to_string());
        let s = sftp_browser_settings(cx);
        let mut local = Pane::new(home);
        let mut remote = Pane::new("/".to_string());
        local.show_hidden = s.show_hidden;
        remote.show_hidden = s.show_hidden;
        let blink = cx.new(|_| BlinkCursor::new());
        let _blink_obs = cx.observe(&blink, |_, _, cx| cx.notify());
        let mut this = Self {
            ssh,
            ssh_remote,
            sftp_session,
            sftp_browser,
            tokio,
            theme,
            session_id,
            commands,
            transfers,
            host_id,
            host_label: host_label.into(),
            conn: Conn::Connecting,
            conn_log: None,
            sftp_handle: None,
            local,
            remote,
            columns: s.columns,
            col_widths: s.col_widths,
            split_ratio: s.split_ratio,
            pane_layout: s.pane_layout,
            resizing: None,
            quick_actions: s.quick_actions,
            zebra: s.zebra,
            show_up_folder: s.show_up_folder,
            relative_times: s.relative_times,
            menu: None,
            clip: None,
            perm: None,
            confirm_delete: None,
            props: None,
            perm_fade: Presence::new(),
            props_fade: Presence::new(),
            active_pane: pane_layout::coerce_active(s.pane_layout, Side::Local),
            published_location: None,
            local_focus: cx.focus_handle(),
            remote_focus: cx.focus_handle(),
            native_drag_declined: false,
            edit_focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            blink,
            _blink_obs,
            blink_focus_wired: false,
            _blink_focus_subs: Vec::new(),
            edit_focused: false,
            dialog_focused: false,
        };
        cx.observe_global::<SettingsStore>(Self::apply_settings)
            .detach();
        this.load_local(cx);
        this.connect(cx);
        this
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn host_label(&self) -> SharedString {
        self.host_label.clone()
    }

    pub fn sftp_handle(&self) -> Option<SftpSessionHandle> {
        self.sftp_handle.clone()
    }

    fn dispatch_sftp_command(&self, id: CommandId, args: Value, cx: &mut App) {
        (self.commands.dispatch_pane)(id, args, cx);
    }
}

// ── tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_reports_side_and_remote_flag() {
        let l = SftpLocation::new(Side::Remote, "/srv");
        assert!(l.remote() && l.side == Side::Remote && l.path == "/srv");
        assert!(!SftpLocation::new(Side::Local, "/home").remote());
    }
}

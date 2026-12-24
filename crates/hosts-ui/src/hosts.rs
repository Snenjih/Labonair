// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host-Manager dashboard — the "Home" tab.
//!
//! Lives in `labonair-hosts-ui`; `Workspace` still owns the
//! `Entity<HostManagerView>` and contributes the host-open commands.
//!
//! Hosts grouped by group, a status indicator per host, connect / edit /
//! duplicate / delete actions, a host add/edit form and a credential manager.
//! Persistence uses the host, credential, and snippet capability stores (SQLite
//! + the app secret store); secrets are never shown in clear text here.
//!
//! Connecting dispatches the typed SSH/SFTP tab commands; the workspace opens
//! the tab and drives the trust / auth prompts.

mod commands;
mod connectivity;
mod credential_form;
mod forward_editors;
mod forwards;
mod groups;
mod host_form;
mod host_list;
mod import_export;
mod lookups;
mod page;
mod persistence;

use crate::hosts::connectivity::Ping;
use crate::hosts::credential_form::{CredField, CredForm};
use crate::hosts::host_form::{AuthMethod, HostField, HostForm};
use crate::hosts::host_list::HostSort;
use crate::hosts::import_export::{ExportState, ImportState};
use crate::theme::ThemeStore;
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, App, AppContext, ClickEvent, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, ListAlignment,
    ListState, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
};
use labonair_commands::DecisionSender;
use labonair_credentials::{self, Credential};
use labonair_forwards::{parse_saved, serialize_saved, HostForwards, SavedForward};
use labonair_hosts::store::HostUpdateRequest;
use labonair_hosts::{store as host_store, Group, Host};
use labonair_notifications::{notification_center, Notification};
use labonair_persistence::Database;
use labonair_secrets::SecretsState;
use labonair_ssh::{ForwardId, SshConfigService, SshConnectionTester};
use labonair_ui_kit::{
    caret, context_menu, indicator, search_clear_button, search_field, search_input, text_field,
    text_field_surface, text_input, BlinkCursor, IconName, IndicatorSize, InputEvent, InputState,
    MenuItem, Palette, SelectOption, TextFieldState,
};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::runtime::Handle as TokioHandle;

pub use host_form::host_icon;

/// Connection status lives in the leaf `labonair-hosts-host` contract and is
/// re-exported here as `labonair_hosts_ui::HostStatus`.
pub use labonair_hosts_host::{ForwardLive, HostStatus};

/// Reports saved forwards so Workspace can reconcile running forwards.
pub enum HostManagerEvent {
    /// The host's saved forwards were persisted; the workspace reconciles
    /// running forwards (`plan_forward_changes`).
    ForwardsSaved {
        host_id: String,
        forwards: Vec<SavedForward>,
    },
}

/// Dispatches an SSH or SFTP host-open request from a Hosts UI action.
pub fn dispatch_host_open_command(host_id: String, sftp: bool, cx: &mut Context<HostManagerView>) {
    labonair_commands::dispatch_user(
        cx,
        if sftp {
            labonair_hosts::command_ids::NEW_SFTP_TAB
        } else {
            labonair_hosts::command_ids::NEW_SSH_TAB
        },
        serde_json::json!({"host": host_id}),
    );
}

/// Autosave lifecycle indicator (`SaveStatusIcon`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SaveState {
    #[default]
    Idle,
    Pending,
    Saving,
    Saved,
    Error,
}

/// Which hand-rolled focus region currently owns keyboard input — tracked by
/// the `cx.on_focus`/`cx.on_blur` listeners wired once in `render()` for the
/// remaining string-backed drafts and rename fields.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusRegion {
    Group,
    GroupRename,
}

/// Key of one lazily created text input: a field of the host or credential form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FieldKey {
    Host(HostField),
    Cred(CredField),
}

/// The Hosts | Credentials switch beside the search field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageMode {
    Hosts,
    Credentials,
}

/// Which select list is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropdownKind {
    Group,
    Credential,
    JumpHost,
    Snippet,
    Sort,
}

/// The open select list: its options, current value and anchor.
struct Dropdown {
    kind: DropdownKind,
    at: Point<Pixels>,
    options: Vec<SelectOption>,
    selected: String,
}

/// A destructive action waiting for confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Confirm {
    Host(String),
    Group(String),
    Credential(String),
    Forward { host: String, forward: String },
}

/// Persistence and SSH services a [`HostManagerView`] is built on.
pub struct HostManagerServices {
    pub database: Database,
    pub secrets: std::sync::Arc<SecretsState>,
    pub data_dir: std::path::PathBuf,
    pub ssh_tester: std::sync::Arc<dyn SshConnectionTester>,
    pub ssh_config: std::sync::Arc<dyn SshConfigService>,
}

pub struct HostManagerView {
    database: Database,
    secrets: std::sync::Arc<SecretsState>,
    data_dir: std::path::PathBuf,
    ssh_tester: std::sync::Arc<dyn SshConnectionTester>,
    ssh_config: std::sync::Arc<dyn SshConfigService>,
    tokio: TokioHandle,
    theme: Entity<ThemeStore>,
    hosts: Vec<Host>,
    groups: Vec<Group>,
    credentials: Vec<Credential>,
    snippets: Vec<(String, String)>,
    statuses: Vec<(String, HostStatus)>,
    /// Live state of running forwards by id (fed by the workspace).
    forward_states: HashMap<ForwardId, ForwardLive>,
    /// The host detail sub-page, `Some` while a host is open.
    form: Option<HostForm>,
    /// Accordion state of the open host's port forwards.
    forward_editors: Vec<forward_editors::ForwardEditor>,
    forward_editors_host: Option<String>,
    /// The credential detail sub-page, `Some` while a credential is open.
    cred_form: Option<CredForm>,
    mode: PageMode,
    /// One real text input per form field, created lazily on first render and
    /// dropped whenever a different form is opened.
    inputs: HashMap<FieldKey, (Entity<InputState>, Subscription)>,
    /// The field whose input currently has keyboard focus (focus ring).
    focused_input: Option<FieldKey>,
    dropdown: Option<Dropdown>,
    dropdown_list: ListState,
    confirm: Option<Confirm>,
    pending_decision: Option<DecisionSender>,
    /// Anchor of the open Import/Export overflow menu.
    more_menu: Option<Point<Pixels>>,
    /// The mode the search placeholder currently describes.
    search_hint_mode: PageMode,
    /// `Some(true)` = key credentials only, `Some(false)` = passwords only.
    cred_filter: Option<bool>,
    /// Inline "new group" buffer, `Some` while the field is open.
    group_draft: Option<String>,
    group_focus: FocusHandle,
    /// SSH-config import dialog, `Some` while open.
    import: Option<ImportState>,
    /// SSH-config export dialog, `Some` while open.
    export: Option<ExportState>,
    /// Open host list-item right-click menu: `(host id, cursor)`.
    host_menu: Option<(String, Point<Pixels>)>,
    /// Open group-chip right-click menu: `(group id, group name, cursor)`.
    group_menu: Option<(String, String, Point<Pixels>)>,
    /// In-progress inline group rename: `(group id, buffer)`.
    group_rename: Option<(String, String)>,
    group_rename_focus: FocusHandle,
    /// Left-pane search / quick-connect box.
    search: String,
    search_input: Option<Entity<InputState>>,
    _search_input_subscription: Option<Subscription>,
    search_input_focused: bool,
    sort: HostSort,
    /// `None` = all groups; `Some("")` = ungrouped only; `Some(id)` = that group.
    group_filter: Option<String>,
    /// Per-host reachability, refreshed by the ping worker.
    ping: HashMap<String, Ping>,
    save_state: SaveState,
    /// Whether the host-icon picker is open.
    icon_picker_open: bool,
    /// Bumped on every `Saved` transition so the saved badge replays its
    /// entrance animation and the idle reset ignores stale timers.
    saved_gen: u64,
    /// Bumped on every field edit; the debounced autosave task no-ops if it
    /// changed while the task was sleeping.
    edit_gen: u64,
    _ping_task: Task<()>,
    focus_handle: FocusHandle,
    /// Shared blink driver for every hand-rolled field's caret (only one is
    /// ever focused at a time); repaints on every tick via `_blink_obs`.
    blink: Entity<BlinkCursor>,
    _blink_obs: Subscription,
    /// The per-field `cx.on_focus`/`cx.on_blur` listeners need a `Window`,
    /// which `new()` doesn't have — wired lazily on first render instead.
    blink_focus_wired: bool,
    _blink_focus_subs: Vec<Subscription>,
    /// Which region a `cx.on_focus` listener last fired for; `None` once its
    /// matching `cx.on_blur` fires. See [`FocusRegion`].
    focused_region: Option<FocusRegion>,
}

impl HostManagerView {
    pub fn new(
        services: HostManagerServices,
        tokio: TokioHandle,
        theme: Entity<ThemeStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        let HostManagerServices {
            database,
            secrets,
            data_dir,
            ssh_tester,
            ssh_config,
        } = services;
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        let ping_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(30))
                .await;
            if this.update(cx, |this, cx| this.refresh_ping(cx)).is_err() {
                break;
            }
        });
        let blink = cx.new(|_| BlinkCursor::new());
        let _blink_obs = cx.observe(&blink, |_, _, cx| cx.notify());
        let this = Self {
            database,
            secrets,
            data_dir,
            ssh_tester,
            ssh_config,
            tokio,
            theme,
            hosts: Vec::new(),
            groups: Vec::new(),
            credentials: Vec::new(),
            snippets: Vec::new(),
            statuses: Vec::new(),
            forward_states: HashMap::new(),
            form: None,
            forward_editors: Vec::new(),
            forward_editors_host: None,
            cred_form: None,
            mode: PageMode::Hosts,
            inputs: HashMap::new(),
            focused_input: None,
            dropdown: None,
            dropdown_list: ListState::new(0, ListAlignment::Top, px(320.0)),
            confirm: None,
            pending_decision: None,
            more_menu: None,
            search_hint_mode: PageMode::Hosts,
            cred_filter: None,
            group_draft: None,
            group_focus: cx.focus_handle(),
            import: None,
            export: None,
            host_menu: None,
            group_menu: None,
            group_rename: None,
            group_rename_focus: cx.focus_handle(),
            search: String::new(),
            search_input: None,
            _search_input_subscription: None,
            search_input_focused: false,
            sort: HostSort::LastConnected,
            group_filter: None,
            ping: HashMap::new(),
            save_state: SaveState::Idle,
            icon_picker_open: false,
            saved_gen: 0,
            edit_gen: 0,
            _ping_task: ping_task,
            focus_handle: cx.focus_handle(),
            blink,
            _blink_obs,
            blink_focus_wired: false,
            _blink_focus_subs: Vec::new(),
            focused_region: None,
        };
        this.reload(cx);
        this
    }

    /// A view over an empty catalog in `data_dir`, for tests of its consumers.
    #[cfg(feature = "test-support")]
    #[allow(
        clippy::expect_used,
        reason = "test support: a panic is the failure signal"
    )]
    pub fn for_tests(
        data_dir: std::path::PathBuf,
        ssh_tester: std::sync::Arc<dyn SshConnectionTester>,
        ssh_config: std::sync::Arc<dyn SshConfigService>,
        tokio: TokioHandle,
        theme: Entity<ThemeStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        let connection =
            labonair_persistence::initialize_database(data_dir.clone()).expect("test database");
        let services = HostManagerServices {
            database: Database(std::sync::Arc::new(std::sync::Mutex::new(connection))),
            secrets: std::sync::Arc::new(SecretsState::new(data_dir.clone())),
            data_dir,
            ssh_tester,
            ssh_config,
        };
        Self::new(services, tokio, theme, cx)
    }

    fn notify(&self, title: &str, body: String, cx: &mut Context<Self>) {
        let n = Notification::info(title.to_string(), body);
        notification_center(cx).update(cx, |c, cx| {
            c.push(n, cx);
        });
    }

    fn notify_error(
        &self,
        title: &'static str,
        details: String,
        dedupe_key: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        notification_center(cx).update(cx, |center, cx| {
            center.push(
                Notification::problem_titled(
                    &crate::problems::OPERATION_FAILED,
                    title,
                    "The host operation could not be completed.",
                )
                .source("hosts")
                .details(details)
                .dedupe_key(dedupe_key.into())
                .toast_for(Duration::from_secs(8)),
                cx,
            );
        });
    }

    // ── key handling for the inline text fields ─────────────────────────────

    fn edit_str(buf: &mut String, ks: &gpui::Keystroke) -> bool {
        match ks.key.as_str() {
            "backspace" => {
                buf.pop();
                true
            }
            key => {
                if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
                    return false;
                }
                let ch = ks
                    .key_char
                    .clone()
                    .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control()))
                    .or_else(|| (key.chars().count() == 1).then(|| key.to_string()));
                if let Some(ch) = ch {
                    buf.push_str(&ch);
                    true
                } else {
                    false
                }
            }
        }
    }
}

impl EventEmitter<HostManagerEvent> for HostManagerView {}

impl Focusable for HostManagerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

// ── rendering ──────────────────────────────────────────────────────────────

impl HostManagerView {
    /// The per-render token snapshot: the shared [`labonair_ui_kit::Palette`],
    /// so every ui-kit primitive takes it directly instead of a `&ThemeStore`.
    fn palette(&self, cx: &App) -> Palette {
        Palette::from_theme(self.theme.read(cx))
    }

    /// Small host-manager action button — thin wrapper over the shared
    /// [`labonair_ui_kit::button`] builder (`Xs` size; `Default` variant for
    /// primary actions, `Outline` otherwise).
    fn btn(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        p: &Palette,
        primary: bool,
        _cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let variant = if primary {
            labonair_ui_kit::ButtonVariant::Filled
        } else {
            labonair_ui_kit::ButtonVariant::Outlined
        };
        labonair_ui_kit::button(id, *p, variant, labonair_ui_kit::ButtonSize::Xs)
            .child(label.into())
    }

    /// Load `host` into the detail-pane form.
    fn select_host(&mut self, host: &Host, cx: &mut Context<Self>) {
        self.reset_detail();
        self.form = Some(HostForm::from_host(host));
        cx.notify();
    }

    /// Open a blank host form (saved once it has an address).
    fn new_host(&mut self, cx: &mut Context<Self>) {
        self.reset_detail();
        self.form = Some(HostForm::blank());
        cx.notify();
    }

    /// Close any open detail sub-page without saving.
    fn reset_detail(&mut self) {
        self.form = None;
        self.cred_form = None;
        self.forward_editors.clear();
        self.forward_editors_host = None;
        self.inputs.clear();
        self.focused_input = None;
        self.dropdown = None;
        self.icon_picker_open = false;
        self.save_state = SaveState::Idle;
    }

    /// Back from a detail sub-page to the list: saves a pending edit first.
    /// A credential created from a host form returns to that host with the
    /// new credential selected.
    fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.flush_open_form(cx);
        let back_to = self.cred_form.as_ref().and_then(|c| {
            c.origin_host
                .clone()
                .map(|host| (host, c.editing_id.clone()))
        });
        self.reset_detail();
        if let Some((host_id, credential)) = back_to {
            self.mode = PageMode::Hosts;
            if let Some(host) = self.hosts.iter().find(|h| h.id == host_id).cloned() {
                self.select_host(&host, cx);
                if let (Some(form), Some(credential)) = (self.form.as_mut(), credential) {
                    form.credential = Some(credential);
                    form.auth = AuthMethod::Credential;
                    self.schedule_autosave(cx);
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Command-Snippets system.
//!
//! Reusable command templates with optional `${VAR_NAME}` prompts, executed
//! either locally (a new terminal tab) or over SSH (a chosen host), plus a
//! run-log drawer for the "silent" execution mode.
//!
//! * Pure helpers ([`extract_snippet_variables`],
//!   [`substitute_snippet_variables`], [`parse_tags`], [`serialize_tags`]).
//! * [`SnippetsView`] is the GPUI sidebar panel: grouped list + search, the
//!   create/edit form, the variable-prompt and host-picker modals and the log
//!   drawer. CRUD/groups/reorder persist through `labonair_snippets::store`;
//!   execution is delegated to the injected
//!   [`labonair_snippets_host::SnippetExecutionHost`] (terminal / inject) or
//!   the standalone `labonair_snippets::exec` runner (silent).

mod chrome;
pub mod command_provider;
mod command_run;
mod form_view;
mod list_view;
mod log_view;
mod problems;
mod variables;

use labonair_commands::{dispatch_user, Actor, CommandError, Decision, DecisionSender};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use variables::*;
pub use variables::{
    extract_snippet_variables, parse_tags, serialize_tags, substitute_snippet_variables, RunLine,
    RunStatus, SnippetRunLog, SnippetVariable,
};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
};
use labonair_hosts::{store as host_store, Host};
use labonair_persistence::Database;
use labonair_snippets::{
    exec::{
        run_local, LocalRunRegistry, OutputStream, SnippetRunEvent, SnippetRunEventSink,
        SshCommandExecutor,
    },
    store as snippet_store, CommandSnippet, SnippetGroup, SnippetReorderItem,
};
use labonair_util::time::now_millis;
use tokio::runtime::Handle as TokioHandle;

use labonair_snippets_host::SnippetExecutionHost;
use labonair_theme::store::ThemeStore;
use labonair_ui_kit::ConfirmPrompt;
use labonair_ui_kit::{
    button, context_menu, dialog_surface, disclosure, icon_button_builder, list_header,
    modal_overlay, segmented_control, text_area_surface, text_field, text_field_surface_sized,
    text_input, BlinkCursor, ButtonSize, ButtonVariant, IconName, InputEvent, InputState, ListItem,
    MenuItem, Palette, TextFieldSize, TextFieldState,
};

/// Build the Snippets contribution for the workspace-owned panel registry.
pub fn panel_registration(
    view: &Entity<SnippetsView>,
    cx: &App,
) -> labonair_panel::PanelRegistration {
    use labonair_panel::{AnyPanelHandle, Panel, PanelRegistration};

    let handle = view.clone();
    let registration = PanelRegistration {
        persistent_name: SnippetsView::persistent_name(),
        default_position: view.read(cx).position(cx),
        icon: view.read(cx).icon(),
        build: Arc::new(move |_window, _cx| Arc::new(handle.clone()) as AnyPanelHandle),
    };
    registration
}

pub(crate) fn dispatch_delete_button(snippet_id: &str, cx: &mut App) {
    dispatch_user(
        cx,
        labonair_snippets::command_ids::DELETE,
        serde_json::json!({"snippet": snippet_id}),
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecMode {
    Terminal,
    Silent,
    Inject,
}

impl ExecMode {
    fn as_str(self) -> &'static str {
        match self {
            ExecMode::Terminal => "terminal",
            ExecMode::Silent => "silent",
            ExecMode::Inject => "inject",
        }
    }
    fn from_str(s: &str) -> Self {
        match s {
            "silent" => ExecMode::Silent,
            "inject" => ExecMode::Inject,
            _ => ExecMode::Terminal,
        }
    }
    fn label(self) -> &'static str {
        match self {
            ExecMode::Terminal => "Terminal",
            ExecMode::Silent => "Silent",
            ExecMode::Inject => "Inject",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Name,
    Description,
    Command,
    WorkingDir,
    GroupName,
    Search,
    VarValue,
    Host,
}

/// Heading, description and confirm-button label of a snippet modal.
struct ModalText<'a> {
    title: &'a str,
    desc: &'a str,
    confirm_label: &'static str,
}

#[derive(Clone)]
struct FormState {
    id: Option<String>,
    name: String,
    description: String,
    command: String,
    target_ssh: bool,
    host_id: String,
    mode: ExecMode,
    working_dir: String,
    group_id: String,
    sort_order: i64,
}

impl FormState {
    fn empty() -> Self {
        Self {
            id: None,
            name: String::new(),
            description: String::new(),
            command: String::new(),
            target_ssh: false,
            host_id: String::new(),
            mode: ExecMode::Terminal,
            working_dir: String::new(),
            group_id: String::new(),
            sort_order: 0,
        }
    }
    fn from_snippet(s: &CommandSnippet) -> Self {
        Self {
            id: Some(s.id.clone()),
            name: s.name.clone(),
            description: s.description.clone().unwrap_or_default(),
            command: s.command.clone(),
            target_ssh: s.target == "ssh",
            host_id: s.host_id.clone().unwrap_or_default(),
            mode: ExecMode::from_str(&s.default_exec_mode),
            working_dir: s.working_dir.clone().unwrap_or_default(),
            group_id: s.group_id.clone().unwrap_or_default(),
            sort_order: s.sort_order,
        }
    }
}

/// A run held back until the user answers the variable-prompt / host-picker.
struct PendingRun {
    snippet: CommandSnippet,
    mode: ExecMode,
    target_pane: Option<String>,
    completion: Option<tokio::sync::oneshot::Sender<labonair_commands::CommandResult>>,
}

struct VarPrompt {
    pending: PendingRun,
    vars: Vec<SnippetVariable>,
    values: Vec<(String, String)>,
    active: usize,
}

struct HostPicker {
    pending: PendingRun,
    /// `command` already has its `${VAR}`s resolved.
    command: String,
    selected: String,
}

struct PendingConfirmation {
    prompt: ConfirmPrompt,
    reply: DecisionSender,
}

/// Backend → view snippet-run events, forwarded off the broadcast bus.
enum RunEvent {
    Output {
        run_id: String,
        data: String,
        is_err: bool,
    },
    Done {
        run_id: String,
        exit_code: i32,
        cancelled: bool,
    },
}

pub struct SnippetsView {
    database: Database,
    tokio: TokioHandle,
    theme: Entity<ThemeStore>,
    exec_host: SnippetExecutionHost,
    focus: FocusHandle,

    snippets: Vec<CommandSnippet>,
    groups: Vec<SnippetGroup>,
    hosts: Vec<Host>,
    run_logs: Vec<SnippetRunLog>,

    query: String,
    search_open: bool,
    collapsed_groups: HashSet<String>,
    /// `Some` while the create/edit form is on screen.
    form: Option<FormState>,
    form_inputs: HashMap<Field, Entity<InputState>>,
    _form_input_subscriptions: Vec<Subscription>,
    adding_group: bool,
    group_name_buf: String,
    active_field: Option<Field>,

    var_prompt: Option<VarPrompt>,
    host_picker: Option<HostPicker>,
    pending_confirmation: Option<PendingConfirmation>,

    log_open: bool,
    selected_run: Option<String>,

    /// Open snippet-item right-click menu: `(snippet id, cursor anchor)`.
    menu: Option<(String, gpui::Point<gpui::Pixels>)>,

    run_events: std::sync::mpsc::Receiver<RunEvent>,
    run_event_tx: std::sync::mpsc::Sender<RunEvent>,
    local_runs: std::sync::Arc<LocalRunRegistry>,
    ssh_executor: std::sync::Arc<dyn SshCommandExecutor>,
    _poll: gpui::Task<()>,
    /// Drives the caret blink for whichever hand-rolled field `active_field`
    /// currently points at — only one is ever focused at a time.
    blink: Entity<BlinkCursor>,
    _blink_obs: Subscription,
    /// `cx.on_focus`/`cx.on_blur` need a `Window`, which `new()` doesn't
    /// have — wired lazily on first render instead.
    blink_focus_wired: bool,
    _blink_focus_subs: Vec<Subscription>,
}

impl Focusable for SnippetsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SnippetsView {
    pub fn new(
        database: Database,
        tokio: TokioHandle,
        theme: Entity<ThemeStore>,
        exec_host: SnippetExecutionHost,
        ssh_executor: std::sync::Arc<dyn SshCommandExecutor>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();

        let (tx, rx) = std::sync::mpsc::channel::<RunEvent>();

        let poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(60))
                .await;
            let ok = this
                .update(cx, |this, cx| {
                    let mut evs = Vec::new();
                    while let Ok(ev) = this.run_events.try_recv() {
                        evs.push(ev);
                    }
                    if !evs.is_empty() {
                        for ev in evs {
                            this.apply_run_event(ev);
                        }
                        cx.notify();
                    }
                })
                .is_ok();
            if !ok {
                break;
            }
        });

        let blink = cx.new(|_| BlinkCursor::new());
        let _blink_obs = cx.observe(&blink, |_, _, cx| cx.notify());
        let this = Self {
            database,
            tokio,
            theme,
            exec_host,
            focus: cx.focus_handle(),
            snippets: Vec::new(),
            groups: Vec::new(),
            hosts: Vec::new(),
            run_logs: Vec::new(),
            query: String::new(),
            search_open: false,
            collapsed_groups: HashSet::new(),
            form: None,
            form_inputs: HashMap::new(),
            _form_input_subscriptions: Vec::new(),
            adding_group: false,
            group_name_buf: String::new(),
            active_field: None,
            var_prompt: None,
            host_picker: None,
            pending_confirmation: None,
            log_open: false,
            selected_run: None,
            menu: None,
            run_events: rx,
            run_event_tx: tx,
            local_runs: std::sync::Arc::new(LocalRunRegistry::new()),
            ssh_executor,
            _poll: poll,
            blink,
            _blink_obs,
            blink_focus_wired: false,
            _blink_focus_subs: Vec::new(),
        };
        this.reload(cx);
        this
    }

    // ── data ──────────────────────────────────────────────────────────────

    /// Reload snippets, groups, and hosts from their capability stores.
    pub(crate) fn reload(&self, cx: &mut Context<Self>) {
        let database = self.database.clone();
        let jh = self.tokio.spawn(async move {
            let snippets = snippet_store::snippets_get_all(&database)
                .await
                .unwrap_or_default();
            let groups = snippet_store::snippet_groups_get_all(&database)
                .await
                .unwrap_or_default();
            let hosts = host_store::hosts_get_all(&database)
                .await
                .unwrap_or_default();
            (snippets, groups, hosts)
        });
        cx.spawn(async move |this, cx| {
            if let Ok((s, g, h)) = jh.await {
                let _ = this.update(cx, |this, cx| {
                    this.snippets = s;
                    this.groups = g;
                    this.hosts = h;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn host_name(&self, id: &str) -> Option<String> {
        self.hosts
            .iter()
            .find(|h| h.id == id)
            .map(|h| h.name.clone())
    }

    fn apply_run_event(&mut self, ev: RunEvent) {
        match ev {
            RunEvent::Output {
                run_id,
                data,
                is_err,
            } => {
                if let Some(log) = self.run_logs.iter_mut().find(|l| l.run_id == run_id) {
                    log.lines.push(RunLine { data, is_err });
                }
            }
            RunEvent::Done {
                run_id,
                exit_code,
                cancelled,
            } => {
                if let Some(log) = self.run_logs.iter_mut().find(|l| l.run_id == run_id) {
                    log.exit_code = Some(exit_code);
                    log.status = if cancelled {
                        RunStatus::Cancelled
                    } else if exit_code == 0 {
                        RunStatus::Done
                    } else {
                        RunStatus::Error
                    };
                }
            }
        }
    }

    // ── CRUD ──────────────────────────────────────────────────────────────

    fn save_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.clone() else {
            return;
        };
        if form.name.trim().is_empty() || form.command.trim().is_empty() {
            return;
        }
        let database = self.database.clone();
        let opt = |s: String| (!s.trim().is_empty()).then(|| s.trim().to_string());
        let name = form.name.trim().to_string();
        let description = opt(form.description.clone());
        let command = form.command.clone();
        let target = if form.target_ssh { "ssh" } else { "local" }.to_string();
        let host_id = (form.target_ssh && !form.host_id.is_empty()).then(|| form.host_id.clone());
        let mode = form.mode.as_str().to_string();
        let working_dir = if form.target_ssh {
            None
        } else {
            opt(form.working_dir.clone())
        };
        let group_id = (!form.group_id.is_empty()).then(|| form.group_id.clone());
        let sort_order = form.sort_order;
        let id = form.id.clone();

        let jh = self.tokio.spawn(async move {
            match id {
                None => snippet_store::snippets_create(
                    &database,
                    snippet_store::NewSnippet {
                        name,
                        command,
                        target,
                        description,
                        host_id,
                        default_exec_mode: Some(mode),
                        working_dir,
                        group_id,
                        tags: None,
                        sort_order: Some(sort_order),
                    },
                )
                .await
                .map(|_| ()),
                Some(id) => snippet_store::snippets_update(
                    &database,
                    id,
                    snippet_store::SnippetPatch {
                        name: Some(name),
                        command: Some(command),
                        target: Some(target),
                        description: Some(description.unwrap_or_default()),
                        host_id,
                        default_exec_mode: Some(mode),
                        working_dir,
                        group_id,
                        tags: None,
                        sort_order: Some(sort_order),
                    },
                )
                .await
                .map(|_| ()),
            }
        });
        cx.spawn(async move |this, cx| {
            let _ = jh.await;
            let _ = this.update(cx, |this, cx| {
                this.set_form(None);
                this.reload(cx);
            });
        })
        .detach();
    }

    /// Persist the current on-screen order of a group's snippets (0,1,2,…) —
    /// the "reorder" path. Used by the row up/down buttons.
    fn move_snippet(&mut self, id: &str, delta: i64, cx: &mut Context<Self>) {
        let group_id = self
            .snippets
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.group_id.clone());
        let mut ordered: Vec<CommandSnippet> = self
            .snippets
            .iter()
            .filter(|s| s.group_id == group_id)
            .cloned()
            .collect();
        ordered.sort_by(|a, b| a.sort_order.cmp(&b.sort_order).then(a.name.cmp(&b.name)));
        let Some(pos) = ordered.iter().position(|s| s.id == id) else {
            return;
        };
        let target = pos as i64 + delta;
        if target < 0 || target as usize >= ordered.len() {
            return;
        }
        ordered.swap(pos, target as usize);
        let items: Vec<SnippetReorderItem> = ordered
            .iter()
            .enumerate()
            .map(|(i, s)| SnippetReorderItem {
                id: s.id.clone(),
                sort_order: i as i64,
            })
            .collect();
        let database = self.database.clone();
        let jh = self
            .tokio
            .spawn(async move { snippet_store::snippets_reorder(&database, items).await });
        cx.spawn(async move |this, cx| {
            let _ = jh.await;
            let _ = this.update(cx, |this, cx| this.reload(cx));
        })
        .detach();
    }

    fn create_group(&mut self, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let database = self.database.clone();
        let jh = self.tokio.spawn(async move {
            snippet_store::snippet_groups_create(&database, name, None, None).await
        });
        cx.spawn(async move |this, cx| {
            let _ = jh.await;
            let _ = this.update(cx, |this, cx| {
                this.adding_group = false;
                this.group_name_buf.clear();
                this.reload(cx);
            });
        })
        .detach();
    }

    // ── execution ─────────────────────────────────────────────────────────

    /// `(id, name, default exec mode)` for every loaded snippet — for the
    /// command palette's "Run Snippet…" sub-page.
    pub fn snippet_choices(&self) -> Vec<(String, String, String)> {
        self.snippets
            .iter()
            .map(|s| (s.id.clone(), s.name.clone(), s.default_exec_mode.clone()))
            .collect()
    }

    pub(crate) fn command_database(&self) -> Database {
        self.database.clone()
    }

    pub(crate) fn command_runtime(&self) -> TokioHandle {
        self.tokio.clone()
    }

    pub(crate) fn request_confirmation(
        &mut self,
        prompt: ConfirmPrompt,
        reply: DecisionSender,
        cx: &mut Context<Self>,
    ) {
        if let Some(previous) = self.pending_confirmation.take() {
            previous.reply.send(Decision::Cancelled);
        }
        self.pending_confirmation = Some(PendingConfirmation { prompt, reply });
        cx.notify();
    }

    pub(crate) fn answer_confirmation(&mut self, decision: Decision, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_confirmation.take() {
            pending.reply.send(decision);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn has_pending_confirmation(&self) -> bool {
        self.pending_confirmation.is_some()
    }

    pub(crate) fn running_run(&self, id: &str) -> bool {
        self.run_logs
            .iter()
            .any(|log| log.run_id == id && log.status == RunStatus::Running)
    }

    pub(crate) fn cancel_handles(
        &self,
    ) -> (
        std::sync::Arc<LocalRunRegistry>,
        std::sync::Arc<dyn SshCommandExecutor>,
    ) {
        (self.local_runs.clone(), self.ssh_executor.clone())
    }

    fn set_form(&mut self, form: Option<FormState>) {
        self.form = form;
        self.active_field = None;
        self.form_inputs.clear();
        self._form_input_subscriptions.clear();
    }

    fn ensure_form_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else {
            return;
        };
        let fields = [
            (Field::Name, form.name.clone(), "e.g. Deploy"),
            (Field::Description, form.description.clone(), "Optional"),
            (Field::Command, form.command.clone(), "Enter command…"),
            (
                Field::WorkingDir,
                form.working_dir.clone(),
                "Inherit from terminal",
            ),
        ];

        for (field, value, placeholder) in fields {
            if let Some(input) = self.form_inputs.get(&field).cloned() {
                let current = input.read(cx).value().to_string();
                if current != value && self.active_field != Some(field) {
                    input.update(cx, |state, cx| state.set_value(value, window, cx));
                }
                continue;
            }

            let input = cx.new(|cx| {
                let mut state = text_field(window, cx).placeholder(placeholder);
                if field == Field::Command {
                    state = state.multi_line(true).auto_grow(2, 8);
                }
                if !value.is_empty() {
                    state.set_value(value, window, cx);
                }
                state
            });
            let subscription =
                cx.subscribe(
                    &input,
                    move |this, input, event: &InputEvent, cx| match event {
                        InputEvent::Change => {
                            let value = input.read(cx).value().to_string();
                            if let Some(form) = this.form.as_mut() {
                                match field {
                                    Field::Name => form.name = value,
                                    Field::Description => form.description = value,
                                    Field::Command => form.command = value,
                                    Field::WorkingDir => form.working_dir = value,
                                    _ => {}
                                }
                            }
                            cx.notify();
                        }
                        InputEvent::Focus => {
                            this.active_field = Some(field);
                            cx.notify();
                        }
                        InputEvent::Blur => {
                            if this.active_field == Some(field) {
                                this.active_field = None;
                                cx.notify();
                            }
                        }
                        InputEvent::PressEnter { .. } => {
                            if field != Field::Command {
                                this.save_form(cx);
                                cx.stop_propagation();
                            }
                        }
                    },
                );
            self.form_inputs.insert(field, input);
            self._form_input_subscriptions.push(subscription);
        }
    }

    // ── key handling ──────────────────────────────────────────────────────

    fn field_buf_mut(&mut self, f: Field) -> Option<&mut String> {
        match f {
            Field::Search => Some(&mut self.query),
            Field::GroupName => Some(&mut self.group_name_buf),
            Field::VarValue => self
                .var_prompt
                .as_mut()
                .and_then(|p| p.values.get_mut(p.active).map(|(_, v)| v)),
            Field::Name | Field::Description | Field::Command | Field::WorkingDir => None,
            Field::Host => None,
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.active_field else {
            return;
        };
        if matches!(
            field,
            Field::Name | Field::Description | Field::Command | Field::WorkingDir
        ) {
            return;
        }
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" => {
                match field {
                    Field::Search => {
                        self.query.clear();
                        self.search_open = false;
                    }
                    Field::GroupName => {
                        self.adding_group = false;
                        self.group_name_buf.clear();
                    }
                    Field::VarValue => {
                        if let Some(prompt) = self.var_prompt.take() {
                            complete_run(prompt.pending.completion, Err(CommandError::cancelled()));
                        }
                    }
                    Field::Host => {
                        if let Some(picker) = self.host_picker.take() {
                            complete_run(picker.pending.completion, Err(CommandError::cancelled()));
                        }
                    }
                    _ => {}
                }
                self.active_field = None;
            }
            "enter" => match field {
                Field::GroupName => {
                    let name = self.group_name_buf.clone();
                    self.create_group(name, cx);
                }
                Field::Command => {
                    if let Some(f) = self.form.as_mut() {
                        f.command.push('\n');
                    }
                }
                Field::VarValue => {
                    let last = self
                        .var_prompt
                        .as_ref()
                        .map(|p| p.active + 1 >= p.vars.len())
                        .unwrap_or(true);
                    if last {
                        self.submit_var_prompt(window, cx);
                    } else if let Some(p) = self.var_prompt.as_mut() {
                        p.active += 1;
                    }
                }
                _ => {}
            },
            "tab" => {
                if field == Field::VarValue {
                    if let Some(p) = self.var_prompt.as_mut() {
                        p.active = (p.active + 1) % p.vars.len().max(1);
                    }
                }
            }
            "backspace" => {
                if let Some(buf) = self.field_buf_mut(field) {
                    buf.pop();
                }
                self.blink.update(cx, |b, cx| b.pause(cx));
            }
            key => {
                if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
                    return;
                }
                let ch = ks
                    .key_char
                    .clone()
                    .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control()))
                    .or_else(|| (key.chars().count() == 1).then(|| key.to_string()));
                if let Some(ch) = ch {
                    if let Some(buf) = self.field_buf_mut(field) {
                        buf.push_str(&ch);
                    }
                    self.blink.update(cx, |b, cx| b.pause(cx));
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// [`Panel`](labonair_panel::Panel) wiring.
///
/// Snippets docks on the **left** at **260 px**, same footprint as the file
/// tree. It is a vertical list, so only side docks are valid. The dock model
/// owns the position; [`set_position`] is a no-op.
impl labonair_panel::Panel for SnippetsView {
    fn persistent_name() -> &'static str {
        "snippets"
    }

    fn title(&self, _cx: &App) -> SharedString {
        "Snippets".into()
    }

    fn icon(&self) -> labonair_panel::PanelIcon {
        labonair_panel::PanelIcon::Snippets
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
        px(260.0)
    }

    fn min_size(&self) -> Option<gpui::Pixels> {
        Some(px(180.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(vars: &[SnippetVariable]) -> Vec<&str> {
        vars.iter().map(|v| v.name.as_str()).collect()
    }

    #[test]
    fn extract_empty_for_no_variables() {
        assert!(extract_snippet_variables("docker compose up -d").is_empty());
    }

    #[test]
    fn extract_single_no_default() {
        assert_eq!(
            extract_snippet_variables("echo ${NAME}"),
            vec![SnippetVariable {
                name: "NAME".into(),
                default_value: None
            }]
        );
    }

    #[test]
    fn extract_with_default() {
        assert_eq!(
            extract_snippet_variables("deploy ${ENVIRONMENT:-staging}"),
            vec![SnippetVariable {
                name: "ENVIRONMENT".into(),
                default_value: Some("staging".into())
            }]
        );
    }

    #[test]
    fn extract_dedupes_keeping_first() {
        assert_eq!(
            extract_snippet_variables("echo ${NAME} > ${NAME}.txt"),
            vec![SnippetVariable {
                name: "NAME".into(),
                default_value: None
            }]
        );
        assert_eq!(
            extract_snippet_variables("echo ${NAME:-world} && echo ${NAME}"),
            vec![SnippetVariable {
                name: "NAME".into(),
                default_value: Some("world".into())
            }]
        );
    }

    #[test]
    fn extract_substring_names_do_not_collide() {
        assert_eq!(
            names(&extract_snippet_variables("echo ${VAR} ${VAR_2}")),
            vec!["VAR", "VAR_2"]
        );
    }

    #[test]
    fn extract_preserves_order() {
        assert_eq!(
            names(&extract_snippet_variables(
                "scp ${SRC} user@${HOST_NAME}:${DEST}"
            )),
            vec!["SRC", "HOST_NAME", "DEST"]
        );
    }

    #[test]
    fn extract_excludes_reserved_names() {
        assert!(extract_snippet_variables("echo $PATH && echo ${PATH}").is_empty());
        assert_eq!(
            names(&extract_snippet_variables(
                "HOME=${HOME} ${TARGET_DIR:-/tmp}"
            )),
            vec!["TARGET_DIR"]
        );
    }

    #[test]
    fn extract_ignores_positional_and_lowercase() {
        assert!(extract_snippet_variables("echo ${1} ${@} ${#}").is_empty());
        assert!(extract_snippet_variables("echo ${name} ${Name}").is_empty());
    }

    // ── substitute_snippet_variables ────────────────────────────────────

    fn vals(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn substitute_single() {
        assert_eq!(
            substitute_snippet_variables("echo ${NAME}", &vals(&[("NAME", "world")])),
            "echo world"
        );
    }

    #[test]
    fn substitute_duplicates_same_value() {
        assert_eq!(
            substitute_snippet_variables("echo ${NAME} > ${NAME}.txt", &vals(&[("NAME", "log")])),
            "echo log > log.txt"
        );
    }

    #[test]
    fn substitute_default_form() {
        assert_eq!(
            substitute_snippet_variables(
                "deploy ${ENVIRONMENT:-staging}",
                &vals(&[("ENVIRONMENT", "prod")])
            ),
            "deploy prod"
        );
    }

    #[test]
    fn substitute_leaves_reserved_and_unsupplied_untouched() {
        assert_eq!(
            substitute_snippet_variables("echo ${PATH}", &HashMap::new()),
            "echo ${PATH}"
        );
        assert_eq!(
            substitute_snippet_variables("echo ${NAME}", &HashMap::new()),
            "echo ${NAME}"
        );
        assert_eq!(
            substitute_snippet_variables("docker compose up -d", &HashMap::new()),
            "docker compose up -d"
        );
    }

    #[test]
    fn parse_tags_valid_and_invalid() {
        assert_eq!(
            parse_tags(Some(r#"["foo","bar","baz"]"#)),
            vec!["foo", "bar", "baz"]
        );
        assert!(parse_tags(None).is_empty());
        assert!(parse_tags(Some("")).is_empty());
        assert!(parse_tags(Some("not-json")).is_empty());
        assert!(parse_tags(Some(r#"{"key":"value"}"#)).is_empty());
        assert!(parse_tags(Some("null")).is_empty());
        assert_eq!(
            parse_tags(Some(r#"["hello world","foo-bar"]"#)),
            vec!["hello world", "foo-bar"]
        );
    }

    #[test]
    fn serialize_tags_and_roundtrip() {
        assert_eq!(serialize_tags(&[]), None);
        assert_eq!(
            serialize_tags(&["foo".into()]).as_deref(),
            Some(r#"["foo"]"#)
        );
        let tags = vec!["tag1".to_string(), "tag2".to_string(), "tag3".to_string()];
        assert_eq!(parse_tags(serialize_tags(&tags).as_deref()), tags);
    }

    // ── run-log ring buffer ────────────────────────────────────────────

    #[test]
    fn run_log_is_newest_first_capped_at_50() {
        let mut logs = Vec::new();
        for i in 0..60 {
            push_run_log(
                &mut logs,
                SnippetRunLog {
                    run_id: format!("r{i}"),
                    snippet_name: format!("s{i}"),
                    started_at: 0,
                    status: RunStatus::Running,
                    exit_code: None,
                    lines: Vec::new(),
                },
            );
        }
        assert_eq!(logs.len(), 50);
        assert_eq!(logs[0].run_id, "r59");
        assert_eq!(logs[49].run_id, "r10");
    }
}

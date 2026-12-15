// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`PortForwards`]: the workspace's port-forward controller. It owns the
//! engine snapshot, the per-connection host attachments, which forwards the
//! user started and their open notifications. What it needs from other
//! surfaces it asks for through [`PortForwardsEvent`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{App, Context, EventEmitter, Task};
use labonair_hosts_host::{ForwardLive, HostView};
use labonair_ssh::SshForwardService;
use tokio::runtime::Handle as TokioHandle;

use crate::forward_attachments::ForwardAttachments;
use crate::{connections_settings, forward_notify};

pub enum PortForwardsEvent {
    /// Present the prompt dialog of an `AwaitingInput` forward.
    Prompt(labonair_ssh::ForwardId),
}

pub struct PortForwards {
    service: Arc<dyn SshForwardService>,
    tokio: TokioHandle,
    host_view: HostView,
    attachments: ForwardAttachments,
    /// The engine's `list()`, refreshed on revision change.
    snapshot: Vec<labonair_ssh::ForwardInfo>,
    /// Only these auto-open the prompt dialog on `AwaitingInput`.
    user_started: HashSet<labonair_ssh::ForwardId>,
    /// Open notification per forward (dismissed on recovery/replace).
    notices: HashMap<labonair_ssh::ForwardId, u64>,
    _poll: Task<()>,
}

impl EventEmitter<PortForwardsEvent> for PortForwards {}

impl PortForwards {
    pub(crate) fn start_saved_command(
        &mut self,
        host_id: &str,
        forward_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, labonair_commands_core::CommandError> {
        let id = labonair_ssh::ForwardId(forward_id.to_string());
        let running = self.service.list();
        if running.iter().any(|forward| {
            forward.spec.id == id && forward.spec.host_id == host_id && forward.is_running()
        }) {
            return Ok(serde_json::json!({"forward": forward_id}));
        }
        if running
            .iter()
            .any(|forward| forward.spec.id == id && forward.spec.host_id == host_id)
        {
            self.user_started.insert(id.clone());
            let service = self.service.clone();
            self.tokio.spawn(async move {
                if let Err(error) = service.restart(id).await {
                    tracing::warn!(%error, "restarting port forward failed");
                }
            });
            return Ok(serde_json::json!({"forward": forward_id}));
        }
        let saved = self
            .saved_by_host(cx)
            .into_iter()
            .find(|host| host.host_id == host_id)
            .and_then(|host| {
                host.forwards
                    .into_iter()
                    .find(|forward| forward.id == forward_id)
            })
            .ok_or_else(|| {
                labonair_commands_core::CommandError::no_target(
                    "no saved forward has this host and id",
                )
            })?;
        self.open_saved(host_id, saved, labonair_ssh::ForwardLifetime::Pinned, cx);
        Ok(serde_json::json!({"forward": forward_id}))
    }

    pub(crate) fn new_command(
        &mut self,
        host_id: &str,
        quick: &str,
        force: bool,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, labonair_commands_core::CommandError> {
        if !self.host_view.host_ids(cx).iter().any(|id| id == host_id) {
            return Err(labonair_commands_core::CommandError::no_target(
                "no saved host has this id",
            ));
        }
        let spec = labonair_forwards::parse_quick(quick)
            .map_err(|error| labonair_commands_core::CommandError::bad_args(error.to_string()))?;
        let defaults = self.editor_defaults(cx);
        let draft = labonair_forwards::ForwardDraft::from_quick(&spec, &defaults);
        let spec = draft.to_spec(host_id).map_err(|errors| {
            labonair_commands_core::CommandError::bad_args(
                errors
                    .into_iter()
                    .map(|error| error.message)
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        })?;
        if defaults.confirm_public_bind
            && labonair_forwards::is_public_bind(&spec.listen_host)
            && !force
        {
            return Err(labonair_commands_core::CommandError::confirmation_required(
                "a public port bind requires confirmation; pass `force: true` to proceed",
            ));
        }
        let id = spec.id.0.clone();
        self.open_forward(
            labonair_ssh::ForwardOpenRequest {
                spec,
                lifetime: labonair_ssh::ForwardLifetime::Pinned,
            },
            cx,
        );
        Ok(serde_json::json!({"forward": id}))
    }

    pub(crate) fn start_saved_for_host(
        &mut self,
        host_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, labonair_commands_core::CommandError> {
        let host = self
            .saved_by_host(cx)
            .into_iter()
            .find(|host| host.host_id == host_id)
            .ok_or_else(|| {
                labonair_commands_core::CommandError::no_target(
                    "no saved forwards have this host id",
                )
            })?;
        let running: HashSet<_> = self
            .service
            .list()
            .into_iter()
            .filter(|forward| forward.spec.host_id == host_id && forward.is_running())
            .map(|forward| forward.spec.id.0)
            .collect();
        for forward in host.forwards {
            if running.contains(&forward.id) {
                continue;
            }
            self.open_saved(host_id, forward, labonair_ssh::ForwardLifetime::Pinned, cx);
        }
        Ok(serde_json::Value::Null)
    }

    pub(crate) fn toggle_command(
        &mut self,
        host_id: &str,
        forward_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, labonair_commands_core::CommandError> {
        let id = labonair_ssh::ForwardId(forward_id.to_string());
        if self.service.list().iter().any(|forward| {
            forward.spec.id == id && forward.spec.host_id == host_id && forward.is_running()
        }) {
            self.close_forward(id);
            return Ok(serde_json::Value::Null);
        }
        self.start_saved_command(host_id, forward_id, cx)?;
        Ok(serde_json::Value::Null)
    }

    pub(crate) fn stop_all_command(&self) -> serde_json::Value {
        let running: Vec<_> = self
            .service
            .list()
            .into_iter()
            .filter(|forward| forward.is_running())
            .map(|forward| forward.spec.id)
            .collect();
        for id in running {
            self.close_forward(id);
        }
        serde_json::Value::Null
    }

    pub(crate) fn stop_forward_if_running(&self, forward_id: &str) {
        if self
            .service
            .list()
            .iter()
            .any(|forward| forward.spec.id.0 == forward_id && forward.is_running())
        {
            self.close_forward(labonair_ssh::ForwardId(forward_id.to_string()));
        }
    }

    pub(crate) fn copy_address_command(
        &self,
        forward_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, labonair_commands_core::CommandError> {
        let forward = self
            .service
            .list()
            .into_iter()
            .find(|forward| forward.spec.id.0 == forward_id)
            .ok_or_else(|| {
                labonair_commands_core::CommandError::no_target("no forward has this id")
            })?;
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(forward.address_label()));
        Ok(serde_json::Value::Null)
    }

    pub(crate) fn open_in_browser_command(
        &self,
        forward_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, labonair_commands_core::CommandError> {
        let forward = self
            .service
            .list()
            .into_iter()
            .find(|forward| forward.spec.id.0 == forward_id)
            .ok_or_else(|| {
                labonair_commands_core::CommandError::no_target("no forward has this id")
            })?;
        let url = labonair_forwards::browser_url(&forward).ok_or_else(|| {
            labonair_commands_core::CommandError::unavailable(
                "this forward has no active HTTP address",
            )
        })?;
        cx.open_url(&url);
        Ok(serde_json::Value::Null)
    }

    pub fn request_prompt(&self, id: labonair_ssh::ForwardId, cx: &mut Context<Self>) {
        cx.emit(PortForwardsEvent::Prompt(id));
    }

    pub(crate) fn stop_command(
        &self,
        forward_id: &str,
    ) -> Result<serde_json::Value, labonair_commands_core::CommandError> {
        let id = labonair_ssh::ForwardId(forward_id.to_string());
        if !self
            .service
            .list()
            .iter()
            .any(|forward| forward.spec.id == id && forward.is_running())
        {
            return Err(labonair_commands_core::CommandError::no_target(
                "no running forward has this id",
            ));
        }
        self.close_forward(id);
        Ok(serde_json::Value::Null)
    }

    pub(crate) fn new(
        service: Arc<dyn SshForwardService>,
        tokio: TokioHandle,
        host_view: HostView,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut revision = service.revision();
        let poll = cx.spawn(async move |this, cx| loop {
            if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                break;
            }
            // Err = sender dropped: stop instead of busy-looping.
            if revision.changed().await.is_err() {
                break;
            }
        });
        Self {
            service,
            tokio,
            host_view,
            attachments: Default::default(),
            snapshot: Vec::new(),
            user_started: Default::default(),
            notices: Default::default(),
            _poll: poll,
        }
    }

    /// Forwards known to the forward service with their host names — feeds
    /// the palette's forward pickers.
    pub fn palette_rows(&self, cx: &App) -> Vec<labonair_forwards::ForwardRow> {
        let hosts = self.saved_by_host(cx);
        labonair_forwards::forward_rows(&hosts, self.service.list(), |id| {
            self.host_view
                .host_name(id, cx)
                .unwrap_or_else(|| id.to_string())
        })
    }

    /// Saved forwards of every known host (typed, from the hosts catalog).
    pub fn saved_by_host(&self, cx: &App) -> Vec<labonair_forwards::HostForwards> {
        self.host_view
            .host_ids(cx)
            .into_iter()
            .filter_map(|id| {
                let forwards = self.host_view.saved_forwards(&id, cx);
                (!forwards.is_empty()).then(|| labonair_forwards::HostForwards {
                    host_name: self
                        .host_view
                        .host_name(&id, cx)
                        .unwrap_or_else(|| id.clone()),
                    host_id: id,
                    forwards,
                })
            })
            .collect()
    }

    pub(crate) fn saved_forward_command(
        &self,
        host_id: &str,
        forward_id: &str,
        cx: &App,
    ) -> Result<labonair_forwards::SavedForward, labonair_commands_core::CommandError> {
        if !self.host_view.host_ids(cx).iter().any(|id| id == host_id) {
            return Err(labonair_commands_core::CommandError::no_target(
                "no saved host has this id",
            ));
        }
        self.saved_by_host(cx)
            .into_iter()
            .find(|host| host.host_id == host_id)
            .and_then(|host| {
                host.forwards
                    .into_iter()
                    .find(|forward| forward.id == forward_id)
            })
            .ok_or_else(|| {
                labonair_commands_core::CommandError::no_target(
                    "no saved forward has this host and id",
                )
            })
    }

    pub(crate) fn editor_request(
        &self,
        host_id: Option<&str>,
        forward_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<Option<labonair_forwards::SavedForward>, labonair_commands_core::CommandError> {
        if let Some(host_id) = host_id {
            if !self.host_view.host_ids(cx).iter().any(|id| id == host_id) {
                return Err(labonair_commands_core::CommandError::no_target(
                    "no saved host has this id",
                ));
            }
        }
        let edit = match (host_id, forward_id) {
            (_, None) => None,
            (None, Some(_)) => {
                return Err(labonair_commands_core::CommandError::bad_args(
                    "`host` is required when editing a saved forward",
                ));
            }
            (Some(host_id), Some(forward_id)) => {
                Some(self.saved_forward_command(host_id, forward_id, cx)?)
            }
        };
        Ok(edit)
    }

    /// Open a forward; a failure goes to Notifications.
    fn open_forward(&mut self, request: labonair_ssh::ForwardOpenRequest, cx: &mut Context<Self>) {
        self.user_started.insert(request.spec.id.clone());
        let service = self.service.clone();
        let task = self.tokio.spawn(async move { service.open(request).await });
        cx.spawn(async move |_, cx| {
            let error = match task.await {
                Ok(Ok(_)) => return,
                Ok(Err(error)) => error,
                Err(error) => error.to_string(),
            };
            cx.update(|cx| {
                let title = if error.contains(forward_notify::RESTART_HOST_HINT) {
                    "Background host needs a restart"
                } else {
                    "Port forward failed"
                };
                labonair_notifications::notify_err::<()>(title, Err(error), cx);
            })
            .ok();
        })
        .detach();
    }

    /// A host's saved forwards were persisted: reconcile its running forwards
    /// (only when it has any, so editing an idle host never opens anything).
    /// Runs from the Hosts view's `ForwardsSaved` event (form autosave and
    /// `save_forward`), the single point where saved forwards change.
    pub fn apply_saved(
        &mut self,
        host_id: &str,
        saved: &[labonair_forwards::SavedForward],
        cx: &mut Context<Self>,
    ) {
        use labonair_forwards::Change;
        let running: Vec<_> = self
            .service
            .list()
            .into_iter()
            .filter(|f| f.spec.host_id == host_id && f.is_running())
            .collect();
        if running.is_empty() {
            return;
        }
        for change in labonair_forwards::plan_forward_changes(saved, &running) {
            match change {
                Change::Close(id) => self.close_forward(id),
                Change::Open(f) => self.open_saved(
                    host_id,
                    f,
                    labonair_ssh::ForwardLifetime::WithConnection,
                    cx,
                ),
                Change::Restart(f) => {
                    // Closing is async; open after it finishes so the id is free.
                    let service = self.service.clone();
                    let id = labonair_ssh::ForwardId(f.id.clone());
                    let request = labonair_ssh::ForwardOpenRequest {
                        spec: f.into_spec(host_id),
                        lifetime: labonair_ssh::ForwardLifetime::WithConnection,
                    };
                    let close = self.tokio.spawn(async move { service.close(id).await });
                    cx.spawn(async move |this, cx| {
                        if let Ok(Err(error)) = close.await {
                            tracing::warn!(%error, "closing port forward failed");
                        }
                        this.update(cx, |this, cx| this.open_forward(request, cx))
                            .ok();
                    })
                    .detach();
                }
            }
        }
    }

    fn close_forward(&self, id: labonair_ssh::ForwardId) {
        let service = self.service.clone();
        self.tokio.spawn(async move {
            if let Err(error) = service.close(id).await {
                tracing::warn!(%error, "closing port forward failed");
            }
        });
    }

    fn open_saved(
        &mut self,
        host_id: &str,
        saved: labonair_forwards::SavedForward,
        lifetime: labonair_ssh::ForwardLifetime,
        cx: &mut Context<Self>,
    ) {
        self.open_forward(
            labonair_ssh::ForwardOpenRequest {
                spec: saved.into_spec(host_id),
                lifetime,
            },
            cx,
        );
    }

    /// Answer a forward's pending prompt through the service (off the UI thread).
    pub fn answer_prompt(
        &mut self,
        id: labonair_ssh::ForwardId,
        request_id: labonair_ssh::PromptRequestId,
        answer: labonair_ssh::PromptAnswer,
    ) {
        let service = self.service.clone();
        self.tokio.spawn(async move {
            if let Err(error) = service.answer_prompt(id, request_id, answer).await {
                tracing::warn!(%error, "answering forward prompt failed");
            }
        });
    }

    /// `(id, name)` of every known host — feeds the forward editor's picker.
    pub fn editor_hosts(&self, cx: &App) -> Vec<(String, String)> {
        self.host_view
            .picker_rows(cx)
            .into_iter()
            .map(|row| (row.id, row.name))
            .collect()
    }

    /// Perform a forward-editor submit: persist into the host (Hosts owns the
    /// write), then open the forward. Open errors go to Notifications.
    pub fn submit_editor(
        &mut self,
        event: labonair_forwards::ForwardEditorEvent,
        cx: &mut Context<Self>,
    ) {
        use labonair_forwards::SubmitAction;
        for action in labonair_forwards::plan_submit(event) {
            match action {
                SubmitAction::Save { host_id, forward } => {
                    self.host_view.save_forward(&host_id, forward, cx);
                }
                SubmitAction::Open(request) => {
                    self.user_started.insert(request.spec.id.clone());
                    let service = self.service.clone();
                    let task = self.tokio.spawn(async move { service.open(request).await });
                    cx.spawn(async move |_, cx| {
                        let error = match task.await {
                            Ok(Ok(_)) => return,
                            Ok(Err(error)) => error,
                            Err(error) => error.to_string(),
                        };
                        cx.update(|cx| {
                            labonair_notifications::notify_err::<()>(
                                "Port forward failed",
                                Err(error),
                                cx,
                            );
                        })
                        .ok();
                    })
                    .detach();
                }
            }
        }
    }

    /// Bring up this host's configured local port-forwards on a dedicated
    /// background SSH connection (ref-counted per host by the backend).
    pub(crate) fn attach_host(&mut self, key: &str, host_id: &str, cx: &mut Context<Self>) {
        if !self.attachments.attach(key, host_id) {
            return;
        }
        let forwards = self.service.clone();
        let hid = host_id.to_string();
        let jh = self
            .tokio
            .spawn(async move { forwards.attach_host(hid).await });
        cx.spawn(async move |_, _| {
            if let Ok(Err(e)) = jh.await {
                tracing::warn!(%e, "failed to start SSH tunnels");
            }
        })
        .detach();
    }

    /// Release the forward-engine attachment held by `key`, if any (exactly once).
    pub(crate) fn release_host(&mut self, key: &str) {
        if let Some(host_id) = self.attachments.detach(key) {
            let forwards = self.service.clone();
            self.tokio.spawn(async move {
                let _ = forwards.detach_host(host_id).await;
            });
        }
    }

    /// Latest snapshot of the forward engine's forwards.
    pub fn snapshot(&self) -> &[labonair_ssh::ForwardInfo] {
        &self.snapshot
    }

    /// Host display name and jump route (outermost first) for the forwards UI.
    pub fn host_label(&self, host_id: &str, cx: &App) -> (String, Vec<String>) {
        (
            self.host_view
                .host_name(host_id, cx)
                .unwrap_or_else(|| host_id.to_string()),
            self.host_view.route_labels(host_id, cx),
        )
    }

    /// Publish/replace/resolve forward notifications for state transitions
    /// between the previous snapshot and `new` (registry only).
    fn publish_notices(&mut self, new: &[labonair_ssh::ForwardInfo], cx: &mut Context<Self>) {
        use forward_notify::{forward_notification, ForwardNotice as N};
        use labonair_notifications::{notification_center, Notification};
        if !cx.has_global::<labonair_notifications::GlobalNotificationCenter>() {
            return;
        }
        let center = notification_center(cx);
        for f in new {
            let id = &f.spec.id;
            let prev = self
                .snapshot
                .iter()
                .find(|p| p.spec.id == *id)
                .map(|p| &p.state);
            let Some(notice) = forward_notification(prev, &f.state, self.user_started.contains(id))
            else {
                continue;
            };
            let old = self.notices.remove(id);
            if let Some(old) = old {
                center.update(cx, |c, cx| c.dismiss(old, cx));
            }
            let label = labonair_forwards::route_label(&f.spec);
            let note = match &notice {
                N::Recovered => continue,
                N::Failed { reason } => Notification::problem(
                    &crate::problems::PORT_FORWARD_FAILED,
                    format!("{label}: {reason}"),
                )
                .action(forward_notify::SHOW_ACTION, "Show"),
                N::Lost { reason } => Notification::problem(
                    &crate::problems::PORT_FORWARD_LOST,
                    format!("{label}: {reason}"),
                )
                .action(forward_notify::SHOW_ACTION, "Show"),
                N::NeedsInput => {
                    Notification::problem(&crate::problems::PORT_FORWARD_NEEDS_INPUT, label).action(
                        format!("{}{}", forward_notify::AUTH_ACTION_PREFIX, id.0),
                        "Authenticate",
                    )
                }
            }
            .dedupe_key(notice.key(&id.0));
            if let Some(nid) = center.update(cx, |c, cx| c.push(note, cx)) {
                self.notices.insert(id.clone(), nid);
            }
        }
        // Recovery (and removal) resolves what is still open.
        for f in new {
            if matches!(f.state, labonair_ssh::ForwardState::Active) {
                if let Some(old) = self.notices.remove(&f.spec.id) {
                    center.update(cx, |c, cx| c.dismiss(old, cx));
                }
            }
        }
        self.notices
            .retain(|id, _| new.iter().any(|f| f.spec.id == *id));
    }

    /// Feed `forwards.autoReconnect` into the forward engine.
    pub(crate) fn sync_policy(&self, cx: &App) {
        self.service
            .set_reconnect_policy(connections_settings(cx).forwards_auto_reconnect());
    }

    /// Editor defaults from the current `connections` settings.
    pub fn editor_defaults(&self, cx: &App) -> labonair_forwards::EditorDefaults {
        let s = connections_settings(cx);
        labonair_forwards::EditorDefaults::from_settings(
            s.forwards_default_listen_host(),
            s.forwards_confirm_public_bind(),
        )
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let new = self.service.list();
        let prompt = new
            .iter()
            .find(|f| {
                let previous = self
                    .snapshot
                    .iter()
                    .find(|p| p.spec.id == f.spec.id)
                    .map(|p| &p.state);
                should_auto_prompt(self.user_started.contains(&f.spec.id), previous, &f.state)
            })
            .map(|f| f.spec.id.clone());
        // A settled forward no longer needs the user-started marker.
        self.user_started.retain(|id| {
            !new.iter().any(|f| {
                f.spec.id == *id
                    && matches!(
                        f.state,
                        labonair_ssh::ForwardState::Active
                            | labonair_ssh::ForwardState::Failed { .. }
                    )
            })
        });
        self.publish_notices(&new, cx);
        self.snapshot = new;
        if let Some(id) = prompt {
            cx.emit(PortForwardsEvent::Prompt(id));
        }
        self.host_view
            .set_forward_states(forward_states(&self.snapshot), cx);
        cx.notify();
    }
}

/// Whether a forward's state change should pop the prompt dialog: only for
/// forwards the user started, and only for a prompt not already seen.
fn should_auto_prompt(
    user_started: bool,
    previous: Option<&labonair_ssh::ForwardState>,
    new: &labonair_ssh::ForwardState,
) -> bool {
    use labonair_ssh::ForwardState::AwaitingInput;
    let AwaitingInput(now) = new else {
        return false;
    };
    user_started
        && !matches!(previous, Some(AwaitingInput(before)) if before.request_id == now.request_id)
}

/// Live state of every known forward by id, for the Hosts forwards tab.
fn forward_states(
    forwards: &[labonair_ssh::ForwardInfo],
) -> std::collections::HashMap<labonair_ssh::ForwardId, ForwardLive> {
    forwards
        .iter()
        .map(|f| {
            (
                f.spec.id.clone(),
                ForwardLive {
                    state: f.state.clone(),
                    bound_port: f.bound_port,
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn forward_states_cover_every_forward_with_bound_port() {
        use labonair_ssh::{
            ForwardId, ForwardInfo, ForwardKind, ForwardLifetime, ForwardOrigin, ForwardSpec,
            ForwardState,
        };
        let info = |id: &str, state, port| ForwardInfo {
            spec: ForwardSpec {
                id: ForwardId(id.into()),
                host_id: "h".into(),
                kind: ForwardKind::Local,
                name: None,
                listen_host: "127.0.0.1".into(),
                listen_port: 0,
                target_host: "db".into(),
                target_port: 5432,
            },
            state,
            lifetime: ForwardLifetime::WithConnection,
            origin: ForwardOrigin::App,
            bound_port: port,
            connections: 0,
            bytes_in: 0,
            bytes_out: 0,
            saved: false,
        };
        let states = super::forward_states(&[
            info("a", ForwardState::Active, Some(4000)),
            info("b", ForwardState::Stopped, None),
        ]);
        assert_eq!(states.len(), 2);
        assert_eq!(states[&ForwardId("a".into())].bound_port, Some(4000));
        assert_eq!(states[&ForwardId("b".into())].state, ForwardState::Stopped);
    }

    #[test]
    fn auto_prompt_only_for_user_started_new_prompts() {
        use labonair_ssh::{ForwardState as S, PendingPrompt, PromptKind, PromptRequestId};
        let prompt = |id: &str| {
            S::AwaitingInput(PendingPrompt {
                request_id: PromptRequestId::new(id),
                kind: PromptKind::Password,
                hop: None,
            })
        };
        assert!(super::should_auto_prompt(
            true,
            Some(&S::Starting),
            &prompt("a")
        ));
        assert!(super::should_auto_prompt(true, None, &prompt("a")));
        assert!(super::should_auto_prompt(
            true,
            Some(&prompt("a")),
            &prompt("b")
        ));
        assert!(!super::should_auto_prompt(
            true,
            Some(&prompt("a")),
            &prompt("a")
        ));
        assert!(!super::should_auto_prompt(
            false,
            Some(&S::Starting),
            &prompt("a")
        ));
        assert!(!super::should_auto_prompt(
            true,
            Some(&S::Starting),
            &S::Active
        ));
    }
}

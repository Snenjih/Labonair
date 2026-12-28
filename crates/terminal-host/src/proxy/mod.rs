// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! App-side proxies of the daemon's SSH / SFTP / transfer services (ADR 0006).
//!
//! [`DaemonServices`] implements the UI-free service traits (`SshConnectionService`,
//! `SshPtyService`, `SshRemoteCommandService`, `SshRemoteFileService`,
//! `SshForwardService`, `SftpSessionService`, `SftpBrowserService`,
//! `TransferService`) over the shared [`HostClient`], so app code does not
//! change. Daemon service events are re-emitted on the app's [`EventBus`] and
//! reach the existing `SshEventSourceAdapter` / `TransferEventSourceAdapter`.
//!
//! * Calls never block the client's reader: every request is answered
//!   out of order (an `SshConnect` waits minutes for a host-key decision).
//! * [`DaemonServices`] is the app's single entry to these services: new
//!   connections and forwards start the host when it is missing, every other
//!   call uses the running host and fails when there is none.
//! * Credentials are resolved from the app's own hosts database and secret
//!   store ([`snapshot::build`]) and sent with the connect request.
//!
//! GPUI-free. Unix only, like the client.

mod hosted;
pub mod snapshot;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine as _;
use labonair_errors::LabonairError;
use labonair_events::EventBus;
use labonair_sftp::{
    BoxFuture as SftpFuture, RemoteEntry, SftpBrowserService, SftpSessionHandle, SftpSessionService,
};
use labonair_ssh::{
    BoxFuture, ForwardId, ForwardInfo, ForwardOpenRequest, PromptAnswer, PromptRequestId,
    SharedSshEventSink, SshConnectRequest, SshConnectionService, SshExecOutput, SshForwardService,
    SshHostedAccess, SshPtyService, SshRemoteCommandService, SshRemoteFileService, SshSessionId,
};
use labonair_transfers::{TransferPromptId, TransferRequest, TransferResolution, TransferService};
use labonair_util::sync::lock;

use self::hosted::HostedSsh;
use crate::client::{ClientError, HostClient, SessionSink};
use crate::protocol::{
    RpcCall, RpcValue, SessionId, SshConnectParams, SshHostSnapshot, TransferConfig, WireColors,
    WireError, FORWARD_CHANGED, FORWARD_REMOVED, FORWARD_RESET,
};
use crate::spawn::{shared_client, shared_handle};

const NOT_CONNECTED: &str = "The background session host is not connected.";

/// Rows of the app's hosts database and secret store for one host.
/// The optional list is a one-off jump route replacing the stored chain.
pub type HostSnapshots =
    Arc<dyn Fn(&str, Option<&[String]>) -> Result<SshHostSnapshot, String> + Send + Sync>;

/// What the proxies need from the application, supplied by the composition root.
#[derive(Clone)]
pub struct ProxyContext {
    /// The app's event bus: daemon service events are re-emitted here.
    pub bus: EventBus,
    pub hosts: HostSnapshots,
    /// The transfer settings sent to the daemon after every connect.
    pub transfer_config: Arc<dyn Fn() -> TransferConfig + Send + Sync>,
    /// A host connected through the daemon (the app records its recents).
    pub connected: Arc<dyn Fn(&str) + Send + Sync>,
}

/// How the services reach the daemon (replaced in tests).
#[derive(Clone)]
pub struct DaemonAccess {
    /// The client of the daemon, connected or not. Never blocks.
    pub handle: Arc<dyn Fn() -> HostClient + Send + Sync>,
    /// Connect to the daemon; with `true` start it when missing. May block.
    pub connect: Arc<dyn Fn(bool) -> Result<HostClient, String> + Send + Sync>,
    /// `terminal.detachedScrollbackLines`, read per session.
    pub scrollback_lines: Arc<dyn Fn() -> u32 + Send + Sync>,
}

/// Daemon access on the shared connection of `data_dir`.
pub fn shared_access(
    data_dir: PathBuf,
    scrollback_lines: Arc<dyn Fn() -> u32 + Send + Sync>,
) -> DaemonAccess {
    DaemonAccess {
        handle: {
            let (data_dir, lines) = (data_dir.clone(), Arc::clone(&scrollback_lines));
            Arc::new(move || shared_handle(&data_dir, lines()))
        },
        connect: {
            let lines = Arc::clone(&scrollback_lines);
            Arc::new(move |start| shared_client(&data_dir, lines(), start))
        },
        scrollback_lines,
    }
}

/// All SSH, SFTP and transfer services of the app, over the host server. Cheap
/// to clone; all clones share the connection and the session table.
#[derive(Clone)]
pub struct DaemonServices {
    inner: Arc<Inner>,
}

struct Inner {
    access: DaemonAccess,
    /// Set once the app uses the daemon: a pane, a started host or a rejoined
    /// one. Until then calls on existing things fail without touching it.
    client: OnceLock<HostClient>,
    ctx: ProxyContext,
    /// By SSH session id (the app's tab id).
    sessions: Mutex<HashMap<String, Arc<HostedSsh>>>,
    forwards: Arc<ForwardCache>,
    /// Last forward auto-reconnect policy; re-sent whenever the connection is
    /// (re)established.
    policy: Mutex<Option<bool>>,
}

/// The daemon's forwards as last pushed to this client (origin `Daemon`).
struct ForwardCache {
    map: Mutex<HashMap<ForwardId, ForwardInfo>>,
    revision: tokio::sync::watch::Sender<u64>,
}

impl ForwardCache {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            map: Mutex::new(HashMap::new()),
            revision: tokio::sync::watch::channel(0).0,
        })
    }

    fn bump(&self) {
        self.revision.send_modify(|rev| *rev += 1);
    }

    /// Apply one forward bus event; `false` when `name` is not one.
    fn apply(&self, name: &str, payload: &serde_json::Value) -> bool {
        let changed = match name {
            FORWARD_RESET => {
                let mut map = lock(&self.map);
                let had = !map.is_empty();
                map.clear();
                had
            }
            FORWARD_CHANGED => {
                let Ok(mut info) = serde_json::from_value::<ForwardInfo>(payload.clone()) else {
                    return true;
                };
                info.origin = labonair_ssh::ForwardOrigin::Daemon;
                lock(&self.map)
                    .insert(info.spec.id.clone(), info.clone())
                    .as_ref()
                    != Some(&info)
            }
            FORWARD_REMOVED => payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|id| lock(&self.map).remove(&ForwardId(id.into())).is_some()),
            _ => return false,
        };
        if changed {
            self.bump();
        }
        true
    }
}

impl DaemonServices {
    /// Never connects.
    pub fn new(access: DaemonAccess, ctx: ProxyContext) -> Self {
        Self {
            inner: Arc::new(Inner {
                access,
                client: OnceLock::new(),
                ctx,
                sessions: Mutex::new(HashMap::new()),
                forwards: ForwardCache::new(),
                policy: Mutex::new(None),
            }),
        }
    }

    /// The daemon's client, from now on in use. Subscribes to the daemon's
    /// service events: the daemon replays its current state first (live SSH
    /// sessions, transfer jobs), then streams live events onto the app's bus.
    pub fn client(&self) -> &HostClient {
        self.inner.client.get_or_init(|| {
            let client = (self.inner.access.handle)();
            let services = self.clone();
            client.set_on_connect(Arc::new(move || services.send_policy()));
            let bus = self.inner.ctx.bus.clone();
            let cache = Arc::clone(&self.inner.forwards);
            client.subscribe_events(Arc::new(move |name, payload| {
                if !cache.apply(&name, &payload) {
                    let _ = bus.emit(&name, payload);
                }
            }));
            client
        })
    }

    fn in_use(&self) -> bool {
        self.inner.client.get().is_some()
    }

    fn engage(&self) {
        self.client();
        self.send_policy();
    }

    /// At startup: join a daemon that is already running (never start one) so
    /// its live SSH sessions and transfer jobs replay onto the event bus and
    /// show up in the transfers panel. Blocks briefly; call off the UI thread.
    pub fn attach_running_daemon(&self) {
        match (self.inner.access.connect)(false) {
            Ok(_) => self.engage(),
            Err(error) => tracing::debug!(%error, "no background session host to rejoin"),
        }
    }

    /// For something new (a session or a forward): the daemon is started when
    /// it is missing. Fails with the reason the host could not be used.
    async fn start(&self) -> Result<(), String> {
        let connect = Arc::clone(&self.inner.access.connect);
        let reason = match tokio::task::spawn_blocking(move || connect(true)).await {
            Ok(Ok(_)) => {
                self.engage();
                return Ok(());
            }
            Ok(Err(error)) => error,
            Err(error) => error.to_string(),
        };
        tracing::warn!(%reason, "background session host unavailable");
        Err(format!(
            "The background session host is unavailable: {reason}"
        ))
    }

    fn session(&self, ssh_id: &str) -> Option<Arc<HostedSsh>> {
        lock(&self.inner.sessions).get(ssh_id).cloned()
    }

    fn session_entry(&self, ssh_id: &str) -> Arc<HostedSsh> {
        let client = self.client();
        Arc::clone(
            lock(&self.inner.sessions)
                .entry(ssh_id.to_string())
                .or_insert_with(|| {
                    HostedSsh::new(
                        client.clone(),
                        self.inner.ctx.bus.clone(),
                        ssh_id.to_string(),
                    )
                }),
        )
    }

    /// Whether the daemon owns the SSH session `ssh_id` (as far as this app
    /// knows: it connected it or adopted it).
    pub fn owns(&self, ssh_id: &str) -> bool {
        lock(&self.inner.sessions).contains_key(ssh_id)
    }

    /// Reopen a dropped connection (the daemon may still be there). The
    /// forward policy follows from the connect hook.
    fn ensure_connected(&self) {
        if !self.client().is_connected() {
            let _ = self.client().observe();
        }
    }

    /// Fire-and-forget push of the stored policy; skipped without a connection
    /// (an incompatible daemon refuses it).
    fn send_policy(&self) {
        let Some(auto_reconnect) = *lock(&self.inner.policy) else {
            return;
        };
        let Some(client) = self.inner.client.get() else {
            return;
        };
        if !client.is_connected() {
            return;
        }
        let client = client.clone();
        std::thread::spawn(move || {
            let _ = client.rpc_blocking(
                RpcCall::SshForwardSetPolicy { auto_reconnect },
                std::time::Duration::from_secs(5),
            );
        });
    }

    async fn call(&self, call: RpcCall) -> Result<RpcValue, WireError> {
        if !self.in_use() {
            return Err(WireError::from_labonair(&LabonairError::NotConnected(
                NOT_CONNECTED.into(),
            )));
        }
        self.ensure_connected();
        self.client().rpc(call).await
    }

    async fn unit(&self, call: RpcCall) -> Result<(), WireError> {
        self.call(call).await.map(|_| ())
    }

    // ── Hosted terminal panes ────────────────────────────────────────────────

    /// A terminal pane will show the SSH session `ssh_id`: from now on its
    /// output, steal / loss notices go to `pane` (not to the connect call's
    /// sink). Call before connecting.
    pub fn bind_pane(
        &self,
        ssh_id: &str,
        pane_tag: &str,
        colors: Option<WireColors>,
        size: (u16, u16),
        pane: Arc<dyn SessionSink>,
    ) {
        self.session_entry(ssh_id)
            .bind_pane(pane, Some(pane_tag.to_string()), colors, size);
    }

    /// Show a session that is already alive in the daemon (restore after an
    /// app restart): register the pane for it. The caller attaches `wire` on
    /// [`Self::client`]. Never blocks.
    pub fn adopt(
        &self,
        ssh_id: &str,
        wire: SessionId,
        pane_tag: &str,
        size: (u16, u16),
        pane: Arc<dyn SessionSink>,
    ) {
        let hosted = self.session_entry(ssh_id);
        hosted.bind_pane(pane, Some(pane_tag.to_string()), None, size);
        hosted.reopen();
        hosted.set_wire(wire);
    }

    /// Drop the pane of `ssh_id` without touching its daemon session (the
    /// adopt did not succeed).
    pub fn forget_pane(&self, ssh_id: &str) {
        let Some(session) = lock(&self.inner.sessions).remove(ssh_id) else {
            return;
        };
        if let Some(wire) = session.clear_wire() {
            self.client().unregister(wire);
        }
    }

    /// The wire id of the daemon session behind `ssh_id`, once connected.
    pub fn wire_id(&self, ssh_id: &str) -> Option<SessionId> {
        self.session(ssh_id).and_then(|s| s.wire())
    }

    /// Whether the session's SSH connection was reported lost.
    pub fn is_lost(&self, ssh_id: &str) -> bool {
        self.session(ssh_id).is_some_and(|s| s.is_lost())
    }

    /// User input of the pane (the hot path: no RPC).
    pub fn input(&self, ssh_id: &str, bytes: &[u8]) {
        if let Some(wire) = self.wire_id(ssh_id) {
            self.client().input(wire, bytes);
        }
    }

    pub fn resize(&self, ssh_id: &str, cols: u16, rows: u16) {
        if let Some(session) = self.session(ssh_id) {
            session.set_size(cols, rows);
            if let Some(wire) = session.wire() {
                self.client().resize(wire, cols, rows);
            }
        }
    }

    /// Ask the daemon to make this pane's view the resize controller.
    pub fn request_resize_control(&self, ssh_id: &str) -> Result<(), String> {
        let wire = self
            .wire_id(ssh_id)
            .ok_or_else(|| "the session is not connected yet".to_string())?;
        self.client()
            .request_resize_control(wire)
            .map_err(|e| e.to_string())
    }

    /// Attach again after the pane was stolen or the host connection dropped.
    pub fn reattach(&self, ssh_id: &str) -> Result<(), ClientError> {
        let session = self.session(ssh_id).ok_or(ClientError::SessionGone)?;
        self.client().reach()?;
        let wire = session.wire().ok_or(ClientError::SessionGone)?;
        let (cols, rows) = session.size();
        self.client().resume(wire, cols, rows)
    }

    /// The tab was closed: end the session (acknowledge it when the connection
    /// was already lost) and forget it.
    pub fn close_pane(&self, ssh_id: &str) {
        let Some(session) = lock(&self.inner.sessions).remove(ssh_id) else {
            return;
        };
        let lost = session.is_lost();
        if let Some(wire) = session.clear_wire() {
            if lost {
                self.client().ack(wire);
            } else {
                self.client().kill(wire);
            }
        }
    }

    /// The app is quitting: leave the session running in the daemon.
    pub fn detach_pane(&self, ssh_id: &str) {
        if let Some(session) = self.session(ssh_id) {
            if let Some(wire) = session.clear_wire() {
                self.client().detach(wire);
            }
        }
    }
}

fn unexpected() -> WireError {
    WireError::plain("unexpected reply from the background session host")
}

fn typed(error: WireError) -> LabonairError {
    error.into_labonair()
}

fn plain(error: WireError) -> String {
    error.message
}

fn text(value: RpcValue) -> Result<String, WireError> {
    match value {
        RpcValue::Text(text) => Ok(text),
        _ => Err(unexpected()),
    }
}

impl SshConnectionService for DaemonServices {
    fn connect<'a>(
        &'a self,
        request: SshConnectRequest,
        events: SharedSshEventSink,
    ) -> BoxFuture<'a, Result<(), LabonairError>> {
        Box::pin(async move {
            self.start().await.map_err(LabonairError::NotConnected)?;
            let ssh_id = request.session_id.as_str().to_string();
            let host = (self.inner.ctx.hosts)(&request.host_id, request.route_override.as_deref())
                .map_err(LabonairError::Internal)?;
            let session = self.session_entry(&ssh_id);
            session.reopen();
            session.set_events(events);
            // Once per connect, from the app's current transfer settings.
            let _ = self
                .unit(RpcCall::TransferConfigure(
                    (self.inner.ctx.transfer_config)(),
                ))
                .await;
            // A pane's own size wins over the request's placeholder.
            let (pane_cols, pane_rows) = session.size();
            let params = SshConnectParams {
                session_id: ssh_id.clone(),
                host_id: request.host_id.clone(),
                password: request.password,
                passphrase: request.passphrase,
                initial_cols: Some(if session.has_pane() {
                    u32::from(pane_cols)
                } else {
                    request.initial_cols.unwrap_or(u32::from(pane_cols))
                }),
                initial_rows: Some(if session.has_pane() {
                    u32::from(pane_rows)
                } else {
                    request.initial_rows.unwrap_or(u32::from(pane_rows))
                }),
                blocks: request.blocks,
                connect_timeout_secs: request.connect_timeout_secs,
                keepalive_interval_secs: request.keepalive_interval_secs,
                keepalive_max_failures: request.keepalive_max_failures,
                route_override: request.route_override,
                host,
                pane_tag: session.pane_tag(),
                colors: session.colors(),
                scrollback: Some((self.inner.access.scrollback_lines)()).filter(|n| *n > 0),
                // Read now, per connection: the daemon may have been started
                // with a different (or no) agent.
                auth_sock: request
                    .auth_sock
                    .or_else(|| std::env::var("SSH_AUTH_SOCK").ok()),
                ..SshConnectParams::default()
            };
            let wire = match self.call(RpcCall::SshConnect(params)).await {
                Ok(RpcValue::SshConnected { session }) => session,
                Ok(_) => return Err(typed(unexpected())),
                Err(error) => {
                    // An unbound session (SFTP, agent tab) has nothing to keep.
                    if !session.has_pane() {
                        lock(&self.inner.sessions).remove(&ssh_id);
                    }
                    return Err(typed(error));
                }
            };
            if session.is_closed() {
                // The tab went away while the connect was running.
                self.client().kill(wire);
                lock(&self.inner.sessions).remove(&ssh_id);
                return Err(LabonairError::Internal("the session was closed".into()));
            }
            session.set_wire(wire);
            let (cols, rows) = session.size();
            let _ = self.client().attach(wire, cols, rows);
            (self.inner.ctx.connected)(&request.host_id);
            Ok(())
        })
    }

    fn disconnect<'a>(&'a self, session_id: SshSessionId) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let ssh_id = session_id.as_str();
            if let Some(session) = lock(&self.inner.sessions).remove(ssh_id) {
                session.clear_wire();
            }
            self.unit(RpcCall::SshDisconnect {
                session_id: ssh_id.to_string(),
            })
            .await
            .map_err(plain)
        })
    }

    fn answer_prompt<'a>(
        &'a self,
        session_id: SshSessionId,
        request_id: labonair_ssh::PromptRequestId,
        answer: labonair_ssh::PromptAnswer,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::SshAnswerPrompt {
                session_id: session_id.as_str().to_string(),
                prompt_request_id: request_id,
                answer,
            })
            .await
            .map_err(plain)
        })
    }

    fn trust_host<'a>(
        &'a self,
        session_id: SshSessionId,
        prompt_request_id: Option<labonair_ssh::PromptRequestId>,
        accepted: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::SshTrustHost {
                session_id: session_id.as_str().to_string(),
                prompt_request_id,
                accepted,
            })
            .await
            .map_err(plain)
        })
    }
}

impl SshPtyService for DaemonServices {
    fn write<'a>(
        &'a self,
        session_id: SshSessionId,
        data: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if let Some(wire) = self.wire_id(session_id.as_str()) {
                self.client().input(wire, data.as_bytes());
                return Ok(());
            }
            self.unit(RpcCall::SshPtyWrite {
                session_id: session_id.as_str().to_string(),
                data,
            })
            .await
            .map_err(plain)
        })
    }

    fn resize<'a>(
        &'a self,
        session_id: SshSessionId,
        cols: u32,
        rows: u32,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::SshPtyResize {
                session_id: session_id.as_str().to_string(),
                cols,
                rows,
            })
            .await
            .map_err(plain)
        })
    }
}

impl SshRemoteCommandService for DaemonServices {
    fn chown<'a>(
        &'a self,
        session_id: SshSessionId,
        path: String,
        owner: String,
        group: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::SshChown {
                session_id: session_id.as_str().to_string(),
                path,
                owner,
                group,
            })
            .await
            .map_err(plain)
        })
    }

    fn calculate_size<'a>(
        &'a self,
        session_id: SshSessionId,
        path: String,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            self.call(RpcCall::SshCalculateSize {
                session_id: session_id.as_str().to_string(),
                path,
            })
            .await
            .and_then(text)
            .map_err(plain)
        })
    }

    fn copy<'a>(
        &'a self,
        session_id: SshSessionId,
        from: String,
        to: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::SshCopy {
                session_id: session_id.as_str().to_string(),
                from,
                to,
            })
            .await
            .map_err(plain)
        })
    }
}

impl SshRemoteFileService for DaemonServices {
    fn prepare_remote_edit<'a>(
        &'a self,
        session_id: SshSessionId,
        remote_path: String,
        max_bytes: Option<u64>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            self.call(RpcCall::SshPrepareRemoteEdit {
                session_id: session_id.as_str().to_string(),
                remote_path,
                max_bytes,
            })
            .await
            .and_then(text)
            .map_err(plain)
        })
    }

    fn save_remote_edit<'a>(
        &'a self,
        session_id: SshSessionId,
        remote_path: String,
        local_temp_path: String,
        overwrite_changed: bool,
    ) -> BoxFuture<'a, Result<labonair_ssh::SshRemoteSave, String>> {
        Box::pin(async move {
            match self
                .call(RpcCall::SshSaveRemoteEdit {
                    session_id: session_id.as_str().to_string(),
                    remote_path,
                    local_temp_path,
                    overwrite_changed,
                })
                .await
                .map_err(plain)?
            {
                RpcValue::RemoteSave(outcome) => Ok(outcome),
                other => Err(format!("unexpected reply: {other:?}")),
            }
        })
    }

    fn cleanup_remote_edit_temp<'a>(
        &'a self,
        local_temp_path: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::SshCleanupRemoteEditTemp { local_temp_path })
                .await
                .map_err(plain)
        })
    }
}

impl DaemonServices {
    async fn forward_call(&self, call: RpcCall) -> Result<RpcValue, String> {
        self.call(call).await.map_err(plain)
    }

    async fn forward_unit(&self, call: RpcCall) -> Result<(), String> {
        self.forward_call(call).await.map(|_| ())
    }

    fn host_snapshot(&self, host_id: &str) -> Result<SshHostSnapshot, String> {
        (self.inner.ctx.hosts)(host_id, None)
    }
}

impl SshForwardService for DaemonServices {
    fn set_reconnect_policy(&self, enabled: bool) {
        *lock(&self.inner.policy) = Some(enabled);
        self.send_policy();
    }

    fn open<'a>(&'a self, request: ForwardOpenRequest) -> BoxFuture<'a, Result<ForwardId, String>> {
        Box::pin(async move {
            self.start().await?;
            let host = self.host_snapshot(&request.spec.host_id)?;
            match self
                .forward_call(RpcCall::SshForwardOpen { request, host })
                .await?
            {
                RpcValue::Text(id) => Ok(ForwardId(id)),
                _ => Err(unexpected().message),
            }
        })
    }

    fn close<'a>(&'a self, id: ForwardId) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.forward_unit(RpcCall::SshForwardClose { id }))
    }

    fn restart<'a>(&'a self, id: ForwardId) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.forward_unit(RpcCall::SshForwardRestart { id }))
    }

    fn answer_prompt<'a>(
        &'a self,
        id: ForwardId,
        request_id: PromptRequestId,
        answer: PromptAnswer,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.forward_unit(RpcCall::SshForwardAnswerPrompt {
            id,
            prompt_request_id: request_id,
            answer,
        }))
    }

    fn attach_host<'a>(&'a self, host_id: String) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.start().await?;
            let host = self.host_snapshot(&host_id)?;
            self.forward_unit(RpcCall::SshForwardAttachHost { host_id, host })
                .await
        })
    }

    fn detach_host<'a>(&'a self, host_id: String) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            // Without a daemon there is nothing attached to release.
            if !self.in_use() {
                return Ok(());
            }
            self.forward_unit(RpcCall::SshForwardDetachHost { host_id })
                .await
        })
    }

    /// From the event-updated cache; empty against a daemon without forwards.
    fn list(&self) -> Vec<ForwardInfo> {
        let mut all: Vec<_> = lock(&self.inner.forwards.map).values().cloned().collect();
        all.sort_by(|a, b| a.spec.id.cmp(&b.spec.id));
        all
    }

    fn revision(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.forwards.revision.subscribe()
    }
}

impl SftpSessionService for DaemonServices {
    fn open<'a>(
        &'a self,
        ssh_session: SshSessionId,
    ) -> SftpFuture<'a, Result<SftpSessionHandle, LabonairError>> {
        Box::pin(async move {
            self.call(RpcCall::SftpOpen {
                ssh_session: ssh_session.as_str().to_string(),
            })
            .await
            .map(|_| SftpSessionHandle::from_ssh_session(ssh_session))
            .map_err(typed)
        })
    }

    fn close<'a>(&'a self, session: SftpSessionHandle) -> SftpFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::SftpClose {
                session: session.as_str().to_string(),
            })
            .await
            .map_err(plain)
        })
    }
}

impl SftpBrowserService for DaemonServices {
    fn read_dir<'a>(
        &'a self,
        session: SftpSessionHandle,
        path: String,
    ) -> SftpFuture<'a, Result<Vec<RemoteEntry>, LabonairError>> {
        Box::pin(async move {
            match self
                .call(RpcCall::SftpReadDir {
                    session: session.as_str().to_string(),
                    path,
                })
                .await
            {
                Ok(RpcValue::Entries(entries)) => Ok(entries),
                Ok(_) => Err(typed(unexpected())),
                Err(error) => Err(typed(error)),
            }
        })
    }

    fn rename<'a>(
        &'a self,
        session: SftpSessionHandle,
        old_path: String,
        new_path: String,
    ) -> SftpFuture<'a, Result<(), LabonairError>> {
        Box::pin(async move {
            self.unit(RpcCall::SftpRename {
                session: session.as_str().to_string(),
                old_path,
                new_path,
            })
            .await
            .map_err(typed)
        })
    }

    fn delete<'a>(
        &'a self,
        session: SftpSessionHandle,
        paths: Vec<String>,
    ) -> SftpFuture<'a, Result<(), LabonairError>> {
        Box::pin(async move {
            self.unit(RpcCall::SftpDelete {
                session: session.as_str().to_string(),
                paths,
            })
            .await
            .map_err(typed)
        })
    }

    fn mkdir<'a>(
        &'a self,
        session: SftpSessionHandle,
        path: String,
        recursive: bool,
    ) -> SftpFuture<'a, Result<(), LabonairError>> {
        Box::pin(async move {
            self.unit(RpcCall::SftpMkdir {
                session: session.as_str().to_string(),
                path,
                recursive,
            })
            .await
            .map_err(typed)
        })
    }

    fn create_file<'a>(
        &'a self,
        session: SftpSessionHandle,
        path: String,
    ) -> SftpFuture<'a, Result<(), LabonairError>> {
        Box::pin(async move {
            self.unit(RpcCall::SftpCreateFile {
                session: session.as_str().to_string(),
                path,
            })
            .await
            .map_err(typed)
        })
    }

    fn chmod<'a>(
        &'a self,
        session: SftpSessionHandle,
        path: String,
        mode: u32,
    ) -> SftpFuture<'a, Result<(), LabonairError>> {
        Box::pin(async move {
            self.unit(RpcCall::SftpChmod {
                session: session.as_str().to_string(),
                path,
                mode,
            })
            .await
            .map_err(typed)
        })
    }
}

impl TransferService for DaemonServices {
    fn enqueue<'a>(
        &'a self,
        request: TransferRequest,
    ) -> labonair_transfers::BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            match self
                .call(RpcCall::TransferEnqueue {
                    session_id: request.session_id,
                    host_id: request.host_id,
                    src_path: request.src_path,
                    dest_path: request.dest_path,
                    direction: request.direction,
                })
                .await
            {
                Ok(RpcValue::JobId(id)) => Ok(id),
                Ok(_) => Err(unexpected().message),
                Err(error) => Err(error.message),
            }
        })
    }

    fn cancel<'a>(
        &'a self,
        job_id: String,
    ) -> labonair_transfers::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::TransferCancel { job_id })
                .await
                .map_err(plain)
        })
    }

    fn resolve<'a>(
        &'a self,
        job_id: String,
        resolution: TransferResolution,
    ) -> labonair_transfers::BoxFuture<'a, Result<(), String>> {
        self.resolve_prompt(job_id, resolution, None)
    }

    fn resolve_prompt<'a>(
        &'a self,
        job_id: String,
        resolution: TransferResolution,
        prompt_request_id: Option<TransferPromptId>,
    ) -> labonair_transfers::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::TransferResolve {
                job_id,
                resolution: resolution.into(),
                prompt_request_id,
            })
            .await
            .map_err(plain)
        })
    }

    fn recover_conflict<'a>(
        &'a self,
        job_id: String,
    ) -> labonair_transfers::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::TransferRecoverConflict { job_id })
                .await
                .map_err(plain)
        })
    }
}

impl SshHostedAccess for DaemonServices {
    fn is_hosted(&self, session_id: &str) -> bool {
        self.owns(session_id)
    }

    fn exec<'a>(
        &'a self,
        session_id: SshSessionId,
        command: String,
        stdin: Option<Vec<u8>>,
    ) -> BoxFuture<'a, Result<SshExecOutput, String>> {
        Box::pin(async move {
            let b64 = base64::engine::general_purpose::STANDARD;
            let reply = self
                .call(RpcCall::SshExec {
                    session_id: session_id.as_str().to_string(),
                    command,
                    stdin: stdin.map(|bytes| b64.encode(bytes)),
                })
                .await
                .map_err(plain)?;
            let RpcValue::Exec {
                stdout,
                stderr,
                exit_code,
            } = reply
            else {
                return Err(unexpected().message);
            };
            let decode = |text: String| b64.decode(text).map_err(|e| e.to_string());
            Ok(SshExecOutput {
                stdout: decode(stdout)?,
                stderr: decode(stderr)?,
                exit_code,
            })
        })
    }
}

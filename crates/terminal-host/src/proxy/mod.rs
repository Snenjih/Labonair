// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! App-side proxies of the daemon's SSH / SFTP / transfer services (ADR 0009).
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
//! * [`router::RoutedServices`] picks app or daemon per SSH connection when
//!   it is made and keeps a session -> host map so later calls, and transfer
//!   jobs (which belong to the host of their SSH session), follow it.
//! * Credentials are resolved from the app's own hosts database and secret
//!   store ([`snapshot::build`]) and sent with the connect request.
//!
//! GPUI-free. Unix only, like the client.

mod hosted;
pub mod router;
pub mod snapshot;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
use crate::client::{HostClient, SessionSink};
use crate::protocol::{
    RpcCall, RpcValue, SessionId, SshConnectParams, SshHostSnapshot, SshSessionInfo,
    TransferConfig, WireColors, WireError, FORWARDS_PROTO, FORWARD_CHANGED, FORWARD_REMOVED,
    FORWARD_RESET,
};
use crate::spawn::shared_client;

/// Bound for the few calls that are not async (restore on the UI thread).
const BLOCKING_TIMEOUT: Duration = Duration::from_secs(5);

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

/// The daemon's SSH / SFTP / transfer services as seen from the app. Cheap to
/// clone; all clones share the connection and the session table.
#[derive(Clone)]
pub struct DaemonServices {
    inner: Arc<Inner>,
}

struct Inner {
    client: HostClient,
    ctx: ProxyContext,
    /// By SSH session id (the app's tab id).
    sessions: Mutex<HashMap<String, Arc<HostedSsh>>>,
    forwards: Arc<ForwardCache>,
    /// Last forward auto-reconnect policy; re-sent whenever the connection is
    /// (re)established.
    policy: Mutex<Option<bool>>,
    /// `terminal.detachedScrollbackLines` as of the latest `shared()` call
    /// (made per connect with the live setting); sent per session.
    scrollback: AtomicU32,
}

/// The daemon's forwards as last pushed to this client (origin `Daemon`).
struct ForwardCache {
    map: Mutex<HashMap<ForwardId, ForwardInfo>>,
    revision: tokio::sync::watch::Sender<u64>,
    /// Extra change hooks (the router's merged revision).
    listeners: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
}

impl ForwardCache {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            map: Mutex::new(HashMap::new()),
            revision: tokio::sync::watch::channel(0).0,
            listeners: Mutex::new(Vec::new()),
        })
    }

    fn bump(&self) {
        self.revision.send_modify(|rev| *rev += 1);
        let listeners = lock(&self.listeners).clone();
        for listener in listeners {
            listener();
        }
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

static CONTEXT: Mutex<Option<ProxyContext>> = Mutex::new(None);
static SHARED: Mutex<Option<DaemonServices>> = Mutex::new(None);

/// Install the application context once, at composition. Needed before
/// [`DaemonServices::shared`].
pub fn install_context(ctx: ProxyContext) {
    *lock(&CONTEXT) = Some(ctx);
}

impl DaemonServices {
    /// Proxies over `client`. Subscribes to the daemon's service events: the
    /// daemon replays its current state first (live SSH sessions, transfer
    /// jobs), then streams live events onto `ctx.bus`.
    pub fn new(client: HostClient, ctx: ProxyContext) -> Self {
        let bus = ctx.bus.clone();
        let forwards = ForwardCache::new();
        let cache = Arc::clone(&forwards);
        client.subscribe_events(Arc::new(move |name, payload| {
            if !cache.apply(&name, &payload) {
                let _ = bus.emit(&name, payload);
            }
        }));
        Self {
            inner: Arc::new(Inner {
                client,
                ctx,
                sessions: Mutex::new(HashMap::new()),
                forwards,
                policy: Mutex::new(None),
                scrollback: AtomicU32::new(0),
            }),
        }
    }

    /// Identity of this proxy instance (the router links to each one once).
    pub(crate) fn instance_id(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }

    /// Call `hook` whenever the cached daemon forwards change.
    pub(crate) fn on_forwards_changed(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        lock(&self.inner.forwards.listeners).push(hook);
    }

    /// The process-wide instance, if one was created (never connects).
    pub fn peek() -> Option<Self> {
        lock(&SHARED).clone()
    }

    /// The process-wide instance on the shared daemon connection. With `start`
    /// a missing daemon is started; without it only a running one is used
    /// (restore). Blocks while the daemon starts: call off the UI thread or
    /// accept the bounded wait.
    pub fn shared(data_dir: &Path, scrollback_lines: u32, start: bool) -> Result<Self, String> {
        let client = shared_client(data_dir, scrollback_lines, start)?;
        let mut slot = lock(&SHARED);
        if let Some(existing) = slot.as_ref() {
            if existing.inner.client.data_dir() == client.data_dir() {
                existing
                    .inner
                    .scrollback
                    .store(scrollback_lines, Ordering::Relaxed);
                return Ok(existing.clone());
            }
        }
        let ctx = lock(&CONTEXT)
            .clone()
            .ok_or_else(|| "the session host proxies are not configured".to_string())?;
        let services = Self::new(client, ctx);
        services
            .inner
            .scrollback
            .store(scrollback_lines, Ordering::Relaxed);
        *slot = Some(services.clone());
        Ok(services)
    }

    pub fn client(&self) -> &HostClient {
        &self.inner.client
    }

    fn session(&self, ssh_id: &str) -> Option<Arc<HostedSsh>> {
        lock(&self.inner.sessions).get(ssh_id).cloned()
    }

    fn session_entry(&self, ssh_id: &str) -> Arc<HostedSsh> {
        Arc::clone(
            lock(&self.inner.sessions)
                .entry(ssh_id.to_string())
                .or_insert_with(|| {
                    HostedSsh::new(
                        self.inner.client.clone(),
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

    /// Reopen a dropped connection (the daemon may still be there) and give it
    /// the current forward policy again.
    fn ensure_connected(&self) {
        if !self.inner.client.is_connected() && self.inner.client.reconnect().is_ok() {
            self.send_policy();
        }
    }

    /// Fire-and-forget push of the stored policy; skipped without a connection
    /// or against a daemon that predates forwards.
    fn send_policy(&self) {
        let Some(auto_reconnect) = *lock(&self.inner.policy) else {
            return;
        };
        let client = &self.inner.client;
        if !client.is_connected() || client.daemon_proto_version() < FORWARDS_PROTO {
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
        self.ensure_connected();
        self.inner.client.rpc(call).await
    }

    async fn unit(&self, call: RpcCall) -> Result<(), WireError> {
        self.call(call).await.map(|_| ())
    }

    // ── Hosted terminal panes ────────────────────────────────────────────────

    /// Whether the daemon forwards program notifications itself (ADR 0031).
    pub fn forwards_notifications(&self) -> bool {
        self.inner.client.forwards_notifications()
    }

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
    /// app restart): register the pane and attach it.
    pub fn adopt(
        &self,
        ssh_id: &str,
        wire: SessionId,
        pane_tag: &str,
        size: (u16, u16),
        pane: Arc<dyn SessionSink>,
    ) -> Result<(), String> {
        let hosted = self.session_entry(ssh_id);
        hosted.bind_pane(pane, Some(pane_tag.to_string()), None, size);
        hosted.reopen();
        hosted.set_wire(wire);
        self.inner
            .client
            .attach(wire, size.0, size.1)
            .map_err(|e| e.to_string())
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
            self.inner.client.input(wire, bytes);
        }
    }

    pub fn resize(&self, ssh_id: &str, cols: u16, rows: u16) {
        if let Some(session) = self.session(ssh_id) {
            session.set_size(cols, rows);
            if let Some(wire) = session.wire() {
                self.inner.client.resize(wire, cols, rows);
            }
        }
    }

    /// Ask the daemon to make this pane's view the resize controller.
    pub fn request_resize_control(&self, ssh_id: &str) -> Result<(), String> {
        let wire = self
            .wire_id(ssh_id)
            .ok_or_else(|| "the session is not connected yet".to_string())?;
        self.inner
            .client
            .request_resize_control(wire)
            .map_err(|e| e.to_string())
    }

    /// Attach again after the pane was stolen or the host connection dropped.
    pub fn reattach(&self, ssh_id: &str) -> Result<(), String> {
        let session = self
            .session(ssh_id)
            .ok_or_else(|| "the session is gone".to_string())?;
        let wire = session
            .wire()
            .ok_or_else(|| "the session is not connected yet".to_string())?;
        self.inner.client.reconnect().map_err(|e| e.to_string())?;
        let (cols, rows) = session.size();
        self.inner
            .client
            .attach(wire, cols, rows)
            .map_err(|e| e.to_string())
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
                self.inner.client.ack(wire);
            } else {
                self.inner.client.kill(wire);
            }
        }
    }

    /// The app is quitting: leave the session running in the daemon.
    pub fn detach_pane(&self, ssh_id: &str) {
        if let Some(session) = self.session(ssh_id) {
            if let Some(wire) = session.clear_wire() {
                self.inner.client.detach(wire);
            }
        }
    }

    /// SSH sessions alive in the daemon (restore, recovery). Blocking.
    pub fn list_ssh_sessions_blocking(&self) -> Result<Vec<SshSessionInfo>, String> {
        match self
            .inner
            .client
            .rpc_blocking(RpcCall::ListSshSessions, BLOCKING_TIMEOUT)
        {
            Ok(RpcValue::SshSessions(sessions)) => Ok(sessions),
            Ok(_) => Err("unexpected reply".into()),
            Err(error) => Err(error.message),
        }
    }
}

const RESTART_FOR_FORWARDS: &str = "Restart the background host to use port forwards";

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
                scrollback: Some(self.inner.scrollback.load(Ordering::Relaxed)).filter(|n| *n > 0),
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
                self.inner.client.kill(wire);
                lock(&self.inner.sessions).remove(&ssh_id);
                return Err(LabonairError::Internal("the session was closed".into()));
            }
            session.set_wire(wire);
            let (cols, rows) = session.size();
            let _ = self.inner.client.attach(wire, cols, rows);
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
                self.inner.client.input(wire, data.as_bytes());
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
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.unit(RpcCall::SshSaveRemoteEdit {
                session_id: session_id.as_str().to_string(),
                remote_path,
                local_temp_path,
            })
            .await
            .map_err(plain)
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
    /// A forward call, refused against a daemon that predates forwards.
    async fn forward_call(&self, call: RpcCall) -> Result<RpcValue, String> {
        self.ensure_connected();
        if self.inner.client.daemon_proto_version() < FORWARDS_PROTO {
            return Err(RESTART_FOR_FORWARDS.into());
        }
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
            let host = self.host_snapshot(&host_id)?;
            self.forward_unit(RpcCall::SshForwardAttachHost { host_id, host })
                .await
        })
    }

    fn detach_host<'a>(&'a self, host_id: String) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.forward_unit(RpcCall::SshForwardDetachHost { host_id }))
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

    fn write_pty<'a>(
        &'a self,
        session_id: SshSessionId,
        data: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        SshPtyService::write(self, session_id, data)
    }

    fn agent_tap(&self, session_id: &str) -> Option<tokio::sync::broadcast::Receiver<String>> {
        self.session(session_id).map(|s| s.tap.subscribe())
    }
}

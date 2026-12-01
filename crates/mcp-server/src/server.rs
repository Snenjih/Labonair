// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use labonair_events::EventBus;
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{ServerCapabilities, ServerInfo},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
    Json, ServerHandler,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::osc133::Osc133Capture;
use labonair_mcp_core::{LocalTerminalAccess, SessionKind, TabOpResult};

use super::{host_blocks_agent_access, McpState, SessionGrant};

/// Writes `data` into the live interactive PTY of an SSH `session_id`,
/// byte-for-byte the same code path `ssh::pty::ssh_pty_write` uses — the
/// command lands visibly in the terminal pane the user is watching,
/// indistinguishable from the user typing it themselves.
async fn write_to_ssh_session(
    ssh: &labonair_ssh_transport::SshState,
    session_id: &str,
    data: String,
) -> Result<(), String> {
    if let Some(result) = labonair_ssh_transport::hosted::try_write(session_id, data.clone()).await
    {
        return result;
    }
    let session = labonair_ssh_transport::get_session_arc!(ssh, session_id);
    let write_half = {
        let guard = session.pty.lock().await;
        guard.as_ref().map(|p| p.write_half.clone())
    }
    .ok_or_else(|| "no pty channel open".to_string())?;
    write_half.data_bytes(data).await.map_err(|e| e.to_string())
}

/// Writes to either an SSH or local PTY session, based on the grant's kind —
/// the single dispatch point every action tool funnels through.
async fn write_to_grant(
    ssh: &labonair_ssh_transport::SshState,
    local_terminal: &dyn LocalTerminalAccess,
    grant: &SessionGrant,
    data: String,
) -> Result<(), String> {
    match grant.kind {
        SessionKind::Ssh => write_to_ssh_session(ssh, &grant.session_id, data).await,
        SessionKind::Local => local_terminal.write(&grant.session_id, data),
    }
}

/// Mirrors the host → credential → stored-secret resolution `ssh_connect`
/// performs (see `ssh/client.rs`), but only to answer "would connecting to
/// this host require an interactive prompt (passphrase/2FA/manual
/// password)?" — used to gate the `open_tab` tool, which has no UI to show
/// such a prompt on. An encrypted key with no stored passphrase is
/// indistinguishable here from an unencrypted key (both report `has_secret
/// == false`/no stored secret); either way, no stored secret means this
/// function refuses rather than risk hanging on a prompt nobody can answer.
async fn require_non_interactive_auth(
    hosts_db: &labonair_persistence::Database,
    secrets: &labonair_secrets::SecretsState,
    host_id: &str,
) -> Result<(), String> {
    let (auth_method, credential_id): (String, Option<String>) = {
        let conn = hosts_db.0.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT auth_method, credential_id FROM hosts WHERE id = ?1",
            rusqlite::params![host_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| format!("host '{host_id}' not found"))?
    };

    let auth_method = if let Some(cid) = &credential_id {
        let conn = hosts_db.0.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT cred_type FROM credentials WHERE id = ?1",
            rusqlite::params![cid],
            |r| r.get::<_, String>(0),
        )
        .map_err(|_| format!("credential '{cid}' not found"))?
    } else {
        auth_method
    };

    if auth_method == "none" {
        return Ok(());
    }

    let (service, account): (&str, &str) = match credential_id.as_deref() {
        Some(cid) => ("labonair-cred", cid),
        None => ("labonair-app", host_id),
    };
    let has_secret = labonair_secrets::get_password(secrets, service, account)?.is_some();
    if !has_secret {
        return Err(
            "this host requires interactive authentication (no stored password/passphrase found) — \
             connect to it manually in the app once, then retry"
                .to_string(),
        );
    }
    Ok(())
}

/// Re-checks a grant's live authorization at the moment a tool actually
/// executes — not just at grant time. Two things can make a previously-valid
/// grant stale without it ever being explicitly revoked: the bridge grant
/// itself (already handled by the caller via `grant_for_session`, which only
/// returns `granted: true` entries) and, for SSH grants, the host's "Block AI
/// Agent Access" flag being toggled on *after* the tab was granted.
fn ensure_grant_still_authorized(
    hosts_db: &labonair_persistence::Database,
    grant: &SessionGrant,
) -> Result<(), String> {
    if let Some(host_id) = &grant.host_id {
        if host_blocks_agent_access(hosts_db, host_id)? {
            return Err("this host now has AI agent access blocked in its settings".to_string());
        }
    }
    Ok(())
}

/// Emits the optional activity notification event — a no-op from Rust's
/// perspective either way (the frontend decides, based on the
/// `mcpNotifyOnActivity` preference, whether to actually surface a
/// notification; see `useMcpTabBridge.ts`). Only called for the four
/// *action* tools (not `list_sessions`/`read_output`, which are passive).
fn emit_activity(events: &EventBus, grant: &SessionGrant, action: &str, detail: String) {
    let _ = events.emit(
        "mcp_activity",
        serde_json::json!({ "label": grant.label, "action": action, "detail": detail }),
    );
}

#[derive(Deserialize, JsonSchema)]
struct EmptyParams {}

#[derive(Serialize, JsonSchema)]
struct SessionInfo {
    tab_id: String,
    session_id: String,
    label: String,
    kind: SessionKind,
}

#[derive(Serialize, JsonSchema)]
struct ListSessionsResult {
    sessions: Vec<SessionInfo>,
}

#[derive(Deserialize, JsonSchema)]
struct RunCommandParams {
    session_id: String,
    command: String,
    /// Defaults to 30000 (30s), capped by the app's configured maximum
    /// (Settings → Connections → AI Agent Bridge). If the command hasn't
    /// finished by then, returns whatever output has been captured so far
    /// with `still_running: true` instead of blocking indefinitely.
    timeout_ms: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
struct RunCommandResult {
    output: String,
    exit_code: Option<i32>,
    still_running: bool,
}

#[derive(Deserialize, JsonSchema)]
struct ReadOutputParams {
    session_id: String,
    /// How long to wait for new output before returning, in milliseconds.
    /// Defaults to 1000. This is a live peek, not scrollback history — it
    /// only ever returns output produced after this call starts.
    wait_ms: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
struct ReadOutputResult {
    output: String,
}

#[derive(Deserialize, JsonSchema)]
struct SendKeysParams {
    session_id: String,
    data: String,
}

#[derive(Deserialize, JsonSchema)]
struct OpenTabParams {
    host_id: String,
}

#[derive(Serialize, JsonSchema)]
struct OpenTabResult {
    tab_id: String,
    session_id: String,
}

#[derive(Deserialize, JsonSchema)]
struct CloseTabParams {
    session_id: String,
}

#[derive(Clone)]
pub struct LabonairMcpServer {
    tool_router: ToolRouter<Self>,
    access: super::McpServerAccess,
    mcp_state: McpState,
}

impl LabonairMcpServer {
    fn new(access: super::McpServerAccess, mcp_state: McpState) -> Self {
        Self {
            tool_router: Self::tool_router(),
            access,
            mcp_state,
        }
    }

    /// The live PTY output of an SSH session: the in-process transport's tap,
    /// or the client-side stream of a session the detached host owns.
    fn ssh_tap(
        &self,
        session_id: &str,
    ) -> Result<tokio::sync::broadcast::Receiver<String>, String> {
        if let Some(tap) = labonair_ssh_transport::hosted::agent_tap(session_id) {
            return Ok(tap);
        }
        let ssh_state = &self.access.ssh;
        let session = labonair_ssh_transport::get_session_arc!(ssh_state, session_id);
        Ok(session.agent_tap.subscribe())
    }
}

#[tool_router]
impl LabonairMcpServer {
    #[tool(
        description = "List terminal tabs (SSH or local) in the Labonair app that the user has explicitly granted this agent access to. Only tabs with agent access enabled appear here — if a tab you need isn't listed, ask the user to enable agent access for it, then call this again. The list always reflects the current grant state."
    )]
    async fn list_sessions(
        &self,
        _params: Parameters<EmptyParams>,
    ) -> Result<Json<ListSessionsResult>, String> {
        let map = self.mcp_state.grants.lock().map_err(|e| e.to_string())?;
        let sessions = map
            .values()
            .filter(|g| g.granted)
            .map(|g| SessionInfo {
                tab_id: g.tab_id.clone(),
                session_id: g.session_id.clone(),
                label: g.label.clone(),
                kind: g.kind,
            })
            .collect();
        Ok(Json(ListSessionsResult { sessions }))
    }

    #[tool(
        description = "Run a shell command in a terminal tab (SSH or local) the user has granted agent access to. The command is typed and executed visibly in the real terminal pane the user is watching — exactly as if they had typed it themselves, not a hidden background shell. Returns captured output and exit code once the shell prompt returns, or partial output with still_running=true if it exceeds timeout_ms (e.g. a long-running process, or one waiting for interactive input — use send_keys to interact with it, or read_output to check on it later)."
    )]
    async fn run_command(
        &self,
        Parameters(params): Parameters<RunCommandParams>,
    ) -> Result<Json<RunCommandResult>, String> {
        let grant = self
            .mcp_state
            .grant_for_session(&params.session_id)
            .ok_or_else(|| {
                "session not granted — call list_sessions to see currently granted tabs".to_string()
            })?;
        ensure_grant_still_authorized(&self.access.db, &grant)?;

        let lock = self.mcp_state.lock_for(&params.session_id);
        let _guard = lock.lock().await;
        self.mcp_state.touch(&grant.tab_id);

        let mut ssh_rx = None;
        let mut local_rx = None;
        match grant.kind {
            SessionKind::Ssh => {
                ssh_rx = Some(self.ssh_tap(&params.session_id)?);
            }
            SessionKind::Local => {
                local_rx = Some(self.access.local_terminal.subscribe(&grant.session_id)?);
            }
        }

        write_to_grant(
            &self.access.ssh,
            self.access.local_terminal.as_ref(),
            &grant,
            format!("{}\n", params.command),
        )
        .await?;
        emit_activity(
            &self.access.events,
            &grant,
            "run_command",
            params.command.clone(),
        );

        let requested = params.timeout_ms.unwrap_or(30_000);
        let capped = requested.min(self.mcp_state.max_command_timeout_ms());
        let deadline = std::time::Instant::now() + Duration::from_millis(capped);
        let mut capture = Osc133Capture::new();

        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Ok(Json(RunCommandResult {
                    output: capture.clean_output().to_string(),
                    exit_code: None,
                    still_running: true,
                }));
            }
            let recv = async {
                if let Some(rx) = ssh_rx.as_mut() {
                    rx.recv()
                        .await
                        .map(|s| s.into_bytes())
                        .map_err(|error| error.to_string())
                } else if let Some(rx) = local_rx.as_mut() {
                    rx.recv().await
                } else {
                    unreachable!("exactly one of ssh_rx/local_rx is always set")
                }
            };
            match tokio::time::timeout(remaining, recv).await {
                Ok(Ok(chunk)) => {
                    capture.feed(&chunk);
                    if let Some(code) = capture.finished() {
                        return Ok(Json(RunCommandResult {
                            output: capture.clean_output().to_string(),
                            exit_code: code,
                            still_running: false,
                        }));
                    }
                }
                Ok(Err(_)) => {
                    return Err(
                        "output stream interrupted (session closed, or capture fell behind) — the command may still be running in the visible terminal".to_string(),
                    );
                }
                Err(_elapsed) => {
                    return Ok(Json(RunCommandResult {
                        output: capture.clean_output().to_string(),
                        exit_code: None,
                        still_running: true,
                    }));
                }
            }
        }
    }

    #[tool(
        description = "Peek at live output from a granted tab (SSH or local) without running anything — useful for checking progress of a long-running command started via run_command (still_running=true). Waits up to wait_ms (default 1000) for new output to arrive. This is a live peek, not scrollback history: it never includes output produced before this call."
    )]
    async fn read_output(
        &self,
        Parameters(params): Parameters<ReadOutputParams>,
    ) -> Result<Json<ReadOutputResult>, String> {
        let grant = self
            .mcp_state
            .grant_for_session(&params.session_id)
            .ok_or_else(|| {
                "session not granted — call list_sessions to see currently granted tabs".to_string()
            })?;
        ensure_grant_still_authorized(&self.access.db, &grant)?;
        self.mcp_state.touch(&grant.tab_id);

        let mut ssh_rx = None;
        let mut local_rx = None;
        match grant.kind {
            SessionKind::Ssh => {
                ssh_rx = Some(self.ssh_tap(&params.session_id)?);
            }
            SessionKind::Local => {
                local_rx = Some(self.access.local_terminal.subscribe(&grant.session_id)?);
            }
        }

        let deadline =
            std::time::Instant::now() + Duration::from_millis(params.wait_ms.unwrap_or(1000));
        let mut capture = Osc133Capture::new();
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let recv = async {
                if let Some(rx) = ssh_rx.as_mut() {
                    rx.recv()
                        .await
                        .map(|s| s.into_bytes())
                        .map_err(|error| error.to_string())
                } else if let Some(rx) = local_rx.as_mut() {
                    rx.recv().await
                } else {
                    unreachable!("exactly one of ssh_rx/local_rx is always set")
                }
            };
            match tokio::time::timeout(remaining, recv).await {
                Ok(Ok(chunk)) => capture.feed(&chunk),
                _ => break,
            }
        }
        Ok(Json(ReadOutputResult {
            output: capture.clean_output().to_string(),
        }))
    }

    #[tool(
        description = "Send raw keystrokes to a granted tab (SSH or local) without waiting for a command-finished marker — use for interactive prompts (sudo password, y/n confirmations) or control characters (e.g. \"\\u0003\" for Ctrl+C to interrupt a stuck command started via run_command)."
    )]
    async fn send_keys(
        &self,
        Parameters(params): Parameters<SendKeysParams>,
    ) -> Result<String, String> {
        let grant = self
            .mcp_state
            .grant_for_session(&params.session_id)
            .ok_or_else(|| {
                "session not granted — call list_sessions to see currently granted tabs".to_string()
            })?;
        ensure_grant_still_authorized(&self.access.db, &grant)?;
        self.mcp_state.touch(&grant.tab_id);
        write_to_grant(
            &self.access.ssh,
            self.access.local_terminal.as_ref(),
            &grant,
            params.data.clone(),
        )
        .await?;
        emit_activity(&self.access.events, &grant, "send_keys", params.data);
        Ok("sent".to_string())
    }

    #[tool(
        description = "Open a new SSH terminal tab to a saved Labonair host, visible in the app, and automatically grant this agent access to it. Only works for hosts with a fully stored, non-interactive password or key (no 2FA/passphrase prompt), and hosts that don't have AI agent access blocked in their settings — otherwise returns an error."
    )]
    async fn open_tab(
        &self,
        Parameters(params): Parameters<OpenTabParams>,
    ) -> Result<Json<OpenTabResult>, String> {
        if host_blocks_agent_access(&self.access.db, &params.host_id)? {
            return Err("this host has AI agent access blocked in its settings".to_string());
        }
        require_non_interactive_auth(&self.access.db, &self.access.secrets, &params.host_id)
            .await?;

        let request_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = tokio::sync::oneshot::channel::<TabOpResult>();
        {
            let mut map = self
                .mcp_state
                .pending_tab_ops
                .lock()
                .map_err(|e| e.to_string())?;
            map.insert(request_id.clone(), tx);
        }
        self.access
            .events
            .emit(
                "mcp_open_tab_request",
                serde_json::json!({ "request_id": request_id, "host_id": params.host_id }),
            )
            .map_err(|e| e.to_string())?;

        let result = match tokio::time::timeout(Duration::from_secs(15), rx).await {
            Ok(Ok(r)) => r,
            _ => {
                let _ = self
                    .mcp_state
                    .pending_tab_ops
                    .lock()
                    .map(|mut m| m.remove(&request_id));
                return Err(
                    "timed out waiting for the app to open the tab (is Labonair running?)"
                        .to_string(),
                );
            }
        };
        if !result.ok {
            return Err(result
                .error
                .unwrap_or_else(|| "failed to open tab".to_string()));
        }
        let tab_id = result.tab_id.ok_or("missing tab_id in response")?;
        let session_id = result.session_id.ok_or("missing session_id in response")?;
        emit_activity(
            &self.access.events,
            &SessionGrant {
                tab_id: tab_id.clone(),
                label: format!("host {}", params.host_id),
                ..Default::default()
            },
            "open_tab",
            params.host_id,
        );
        Ok(Json(OpenTabResult { tab_id, session_id }))
    }

    #[tool(
        description = "Close an existing terminal tab (SSH or local) by session_id. Closes immediately without prompting the user for any unsaved-changes confirmation — only use this on tabs you are sure are safe to close."
    )]
    async fn close_tab(
        &self,
        Parameters(params): Parameters<CloseTabParams>,
    ) -> Result<String, String> {
        let grant = self
            .mcp_state
            .grant_for_session(&params.session_id)
            .ok_or_else(|| {
                "session not granted — call list_sessions to see currently granted tabs".to_string()
            })?;

        let request_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = tokio::sync::oneshot::channel::<TabOpResult>();
        {
            let mut map = self
                .mcp_state
                .pending_tab_ops
                .lock()
                .map_err(|e| e.to_string())?;
            map.insert(request_id.clone(), tx);
        }
        self.access
            .events
            .emit(
                "mcp_close_tab_request",
                serde_json::json!({ "request_id": request_id, "session_id": params.session_id }),
            )
            .map_err(|e| e.to_string())?;

        let result = match tokio::time::timeout(Duration::from_secs(10), rx).await {
            Ok(Ok(r)) => r,
            _ => {
                let _ = self
                    .mcp_state
                    .pending_tab_ops
                    .lock()
                    .map(|mut m| m.remove(&request_id));
                return Err("timed out waiting for the app to close the tab".to_string());
            }
        };
        if !result.ok {
            return Err(result
                .error
                .unwrap_or_else(|| "failed to close tab".to_string()));
        }
        emit_activity(
            &self.access.events,
            &grant,
            "close_tab",
            grant.label.clone(),
        );
        Ok("closed".to_string())
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for LabonairMcpServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build())
    }
}

/// Starts (or restarts) the MCP Streamable-HTTP server bound to
/// `127.0.0.1:<mcp_state.port>`, guarded by a bearer-token check on every
/// request. Idempotent — always stops any previously running instance first,
/// so re-enabling the bridge, changing the port, or regenerating the token
/// never leaves a stale listener behind. If the bind itself fails (e.g. the
/// port is already in use by something else), flips `McpState.enabled` back
/// to `false` and emits `mcp_server_error` — previously this silently left
/// `enabled` stuck `true` with no listener actually running.
pub fn ensure_started(access: super::McpServerAccess, mcp_state: McpState, token: String) {
    stop(&mcp_state);

    let ct = CancellationToken::new();
    {
        let mut slot = labonair_util::sync::lock(&mcp_state.server_shutdown);
        *slot = Some(ct.clone());
    }

    let port = mcp_state.port.load(Ordering::Relaxed);
    let token = Arc::new(token);

    tokio::spawn(async move {
        let factory_access = access.clone();
        let factory_state = mcp_state.clone();
        let server_ct = ct.child_token();

        let service: StreamableHttpService<LabonairMcpServer, LocalSessionManager> =
            StreamableHttpService::new(
                move || {
                    Ok(LabonairMcpServer::new(
                        factory_access.clone(),
                        factory_state.clone(),
                    ))
                },
                Default::default(),
                StreamableHttpServerConfig::default().with_cancellation_token(server_ct),
            );

        let expected_token = token;
        let router =
            axum::Router::new()
                .nest_service("/mcp", service)
                .layer(axum::middleware::from_fn(
                    move |req: axum::extract::Request, next: axum::middleware::Next| {
                        let expected = expected_token.clone();
                        async move {
                            // rmcp validates `Host` (loopback by default) but not
                            // `Origin`; browsers always send it (B-19b).
                            if let Some(status) = reject_status(req.headers(), &expected) {
                                return axum::response::Response::builder()
                                    .status(status)
                                    .body(axum::body::Body::empty())
                                    .unwrap();
                            }
                            next.run(req).await
                        }
                    },
                ));

        let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(e) => {
                log::error!("mcp: failed to bind 127.0.0.1:{port}: {e}");
                mcp_state.enabled.store(false, Ordering::Relaxed);
                let _ = access.events.emit(
                    "mcp_server_error",
                    serde_json::json!({ "message": format!("Failed to start on port {port}: {e}") }),
                );
                return;
            }
        };
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move { ct.cancelled_owned().await })
            .await;
    });
}

/// Constant-time byte comparison (length is not secret).
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn bearer_matches(header: Option<&str>, token: &str) -> bool {
    header
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|v| ct_eq(v.as_bytes(), token.as_bytes()))
}

fn reject_status(headers: &axum::http::HeaderMap, token: &str) -> Option<axum::http::StatusCode> {
    use axum::http::{header, StatusCode};
    let get = |name| headers.get(name).and_then(|v| v.to_str().ok());
    if headers.contains_key(header::ORIGIN) && !get(header::ORIGIN).is_some_and(origin_is_loopback)
    {
        return Some(StatusCode::FORBIDDEN);
    }
    (!bearer_matches(get(header::AUTHORIZATION), token)).then_some(StatusCode::UNAUTHORIZED)
}

/// `Origin` values from loopback hosts only (any port); `null` is rejected.
fn origin_is_loopback(origin: &str) -> bool {
    let Some(rest) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

/// Cancels any currently running MCP server task. Safe to call even if
/// nothing is running.
pub fn stop(mcp_state: &McpState) {
    if let Ok(mut slot) = mcp_state.server_shutdown.lock() {
        if let Some(ct) = slot.take() {
            ct.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_requires_exact_token() {
        assert!(bearer_matches(Some("Bearer s3cret"), "s3cret"));
        assert!(!bearer_matches(Some("Bearer s3cre"), "s3cret"));
        assert!(!bearer_matches(Some("s3cret"), "s3cret"));
        assert!(!bearer_matches(None, "s3cret"));
    }

    #[test]
    fn only_loopback_origins_pass() {
        for ok in [
            "http://localhost:3000",
            "http://127.0.0.1",
            "http://[::1]:80",
        ] {
            assert!(origin_is_loopback(ok), "{ok}");
        }
        for bad in [
            "https://evil.com",
            "http://localhost.evil.com",
            "null",
            "http://127.0.0.1.evil.com:1",
        ] {
            assert!(!origin_is_loopback(bad), "{bad}");
        }
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

pub mod contract;
pub mod osc133;
pub mod server;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use labonair_events::EventBus;
use labonair_mcp_core::{SessionKind, TabOpResult};

/// Explicit capability access required by the MCP HTTP server. This is built
/// at the composition boundary so MCP tools do not retain the aggregate
/// aggregate application state just to reach terminal, SSH, persistence,
/// secrets, or events.
#[derive(Clone)]
pub struct McpServerAccess {
    pub(crate) ssh: labonair_ssh_transport::SshState,
    pub(crate) local_terminal: Arc<dyn labonair_mcp_core::LocalTerminalAccess>,
    pub(crate) db: labonair_persistence::Database,
    pub(crate) secrets: Arc<labonair_secrets::SecretsState>,
    pub(crate) events: EventBus,
}

impl McpServerAccess {
    pub fn new(
        ssh: labonair_ssh_transport::SshState,
        local_terminal: Arc<dyn labonair_mcp_core::LocalTerminalAccess>,
        db: labonair_persistence::Database,
        secrets: Arc<labonair_secrets::SecretsState>,
        events: EventBus,
    ) -> Self {
        Self {
            ssh,
            local_terminal,
            db,
            secrets,
            events,
        }
    }
}

pub(crate) const MCP_SERVICE: &str = "labonair-mcp";
pub(crate) const MCP_TOKEN_ACCOUNT: &str = "bearer-token";

const DEFAULT_PORT: u16 = 47823;
const DEFAULT_MAX_COMMAND_TIMEOUT_MS: u64 = 300_000;
const AUTO_REVOKE_SWEEP_INTERVAL: Duration = Duration::from_secs(60);

/// Revoke MCP grants when the Hosts capability blocks agent access for a host.
/// This is the host-specific integration owned by the MCP server; host
/// persistence and lifecycle remain entirely inside `labonair-hosts`.
pub fn revoke_agent_access(
    state: &McpState,
    events: &EventBus,
    event: labonair_hosts::store::HostEvent,
) -> Result<(), labonair_errors::LabonairError> {
    let labonair_hosts::store::HostEvent::AgentAccessBlocked { host_id } = event;
    let expired: Vec<String> = {
        let grants = state
            .grants
            .lock()
            .map_err(|error| labonair_errors::LabonairError::Internal(error.to_string()))?;
        grants
            .values()
            .filter(|grant| grant.host_id.as_deref() == Some(host_id.as_str()))
            .map(|grant| grant.tab_id.clone())
            .collect()
    };
    if expired.is_empty() {
        return Ok(());
    }

    let mut grants = state
        .grants
        .lock()
        .map_err(|error| labonair_errors::LabonairError::Internal(error.to_string()))?;
    for tab_id in &expired {
        grants.remove(tab_id);
    }
    drop(grants);

    for tab_id in expired {
        events
            .emit("mcp_grant_expired", serde_json::json!({ "tab_id": tab_id }))
            .map_err(labonair_errors::LabonairError::Internal)?;
    }
    Ok(())
}

/// One granted (or previously-granted) tab, keyed by the frontend's numeric
/// tab id (stringified) in `McpState::grants` — deliberately *not* keyed by
/// `session_id`, since an SSH tab can rebind to a new `session_id` across a
/// jump-host reconnect while remaining the same tab the user granted access
/// to. The frontend re-pushes this (same `tab_id`, new `session_id`) on every
/// reconnect so a grant never silently goes stale.
#[derive(Clone, Default, serde::Serialize)]
pub struct SessionGrant {
    pub tab_id: String,
    pub session_id: String,
    pub granted: bool,
    pub label: String,
    pub kind: SessionKind,
    /// `Some` only for SSH grants — used to re-check the host's "Block AI
    /// Agent Access" flag live at tool-execution time, not just at grant
    /// time (see `host_blocks_agent_access`).
    pub host_id: Option<String>,
}

#[derive(Clone)]
pub struct McpState {
    pub enabled: Arc<AtomicBool>,
    pub port: Arc<AtomicU16>,
    pub max_command_timeout_ms: Arc<AtomicU64>,
    pub auto_revoke_minutes: Arc<AtomicU32>,
    pub grants: Arc<Mutex<HashMap<String, SessionGrant>>>,
    command_locks: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    pending_tab_ops: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<TabOpResult>>>>,
    server_shutdown: Arc<Mutex<Option<tokio_util::sync::CancellationToken>>>,
    /// Last grant/activity timestamp per `tab_id`, swept by
    /// `spawn_auto_revoke_sweeper` — absent entirely from the map means "no
    /// activity recorded yet" (treated as due for revocation the same as any
    /// other stale entry once `auto_revoke_minutes` is nonzero).
    last_used: Arc<Mutex<HashMap<String, Instant>>>,
}

impl Default for McpState {
    fn default() -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(false)),
            port: Arc::new(AtomicU16::new(DEFAULT_PORT)),
            max_command_timeout_ms: Arc::new(AtomicU64::new(DEFAULT_MAX_COMMAND_TIMEOUT_MS)),
            auto_revoke_minutes: Arc::new(AtomicU32::new(0)),
            grants: Arc::new(Mutex::new(HashMap::new())),
            command_locks: Arc::new(Mutex::new(HashMap::new())),
            pending_tab_ops: Arc::new(Mutex::new(HashMap::new())),
            server_shutdown: Arc::new(Mutex::new(None)),
            last_used: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl McpState {
    /// Per-`session_id` mutex serializing `run_command` calls against a
    /// single tab — lazily created on first use.
    fn lock_for(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = labonair_util::sync::lock(&self.command_locks);
        map.entry(session_id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    fn grant_for_session(&self, session_id: &str) -> Option<SessionGrant> {
        let map = labonair_util::sync::lock(&self.grants);
        map.values()
            .find(|g| g.session_id == session_id && g.granted)
            .cloned()
    }

    /// Records activity for `tab_id` so the auto-revoke sweep doesn't
    /// consider it stale. Called on grant and on every tool call that
    /// touches a session.
    fn touch(&self, tab_id: &str) {
        labonair_util::sync::lock(&self.last_used).insert(tab_id.to_string(), Instant::now());
    }

    fn max_command_timeout_ms(&self) -> u64 {
        self.max_command_timeout_ms.load(Ordering::Relaxed)
    }
}

/// Looks up a host's current "Block AI Agent Access" flag directly (not from
/// a possibly-stale `SessionGrant`), so a flag flipped on *after* a tab was
/// already granted still takes effect on the very next tool call. A missing
/// row, lock failure, or query error denies access rather than treating an
/// uncertain policy lookup as permission.
pub(crate) fn host_blocks_agent_access(
    hosts_db: &labonair_persistence::Database,
    host_id: &str,
) -> Result<bool, String> {
    labonair_hosts::store::host_blocks_agent_access(hosts_db, host_id)
}

#[derive(serde::Serialize)]
pub struct McpStatus {
    pub enabled: bool,
    pub port: u16,
    pub token: Option<String>,
    pub max_command_timeout_secs: u64,
    pub auto_revoke_minutes: u32,
}

fn generate_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn build_status(state: &McpState, token: Option<String>) -> McpStatus {
    McpStatus {
        enabled: state.enabled.load(Ordering::Relaxed),
        port: state.port.load(Ordering::Relaxed),
        token,
        max_command_timeout_secs: state.max_command_timeout_ms.load(Ordering::Relaxed) / 1000,
        auto_revoke_minutes: state.auto_revoke_minutes.load(Ordering::Relaxed),
    }
}

pub async fn mcp_get_status(
    state: &McpState,
    secrets: &labonair_secrets::SecretsState,
) -> Result<McpStatus, String> {
    let token = labonair_secrets::get_password(secrets, MCP_SERVICE, MCP_TOKEN_ACCOUNT)?;
    Ok(build_status(state, token))
}

/// Enables or disables the MCP bridge. Enabling generates a bearer token on
/// first use (persisted via the app's own secrets store, not SQLite — same
/// rule the rest of the app follows for credentials) and starts the
/// Streamable-HTTP listener; disabling stops it **and revokes every
/// currently-granted tab** — a disabled bridge must expose zero sessions,
/// not just refuse new connections. Idempotent either way.
pub async fn mcp_set_enabled(
    enabled: bool,
    access: McpServerAccess,
    state: &McpState,
) -> Result<McpStatus, String> {
    if enabled {
        let existing =
            labonair_secrets::get_password(&access.secrets, MCP_SERVICE, MCP_TOKEN_ACCOUNT)?;
        let token = match existing {
            Some(t) => t,
            None => {
                let t = generate_token();
                labonair_secrets::store_password(
                    &access.secrets,
                    MCP_SERVICE,
                    MCP_TOKEN_ACCOUNT,
                    &t,
                )?;
                t
            }
        };
        state.enabled.store(true, Ordering::Relaxed);
        server::ensure_started(access, state.clone(), token.clone());
        Ok(build_status(state, Some(token)))
    } else {
        state.enabled.store(false, Ordering::Relaxed);
        server::stop(state);
        state.grants.lock().map_err(|e| e.to_string())?.clear();
        Ok(build_status(state, None))
    }
}

/// Regenerates the bearer token (invalidating any previously configured
/// `claude mcp add` setup) and, if the bridge is currently enabled, restarts
/// the listener so the new token takes effect immediately.
pub async fn mcp_regenerate_token(
    access: McpServerAccess,
    state: &McpState,
) -> Result<McpStatus, String> {
    let token = generate_token();
    labonair_secrets::store_password(&access.secrets, MCP_SERVICE, MCP_TOKEN_ACCOUNT, &token)?;
    if state.enabled.load(Ordering::Relaxed) {
        server::ensure_started(access, state.clone(), token.clone());
    }
    Ok(build_status(state, Some(token)))
}

/// Changes the port the bridge listens on. If currently enabled, restarts
/// the listener immediately so the change takes effect without requiring a
/// separate disable/enable cycle.
pub async fn mcp_set_port(
    port: u16,
    access: McpServerAccess,
    state: &McpState,
) -> Result<McpStatus, String> {
    state.port.store(port, Ordering::Relaxed);
    if state.enabled.load(Ordering::Relaxed) {
        let token =
            labonair_secrets::get_password(&access.secrets, MCP_SERVICE, MCP_TOKEN_ACCOUNT)?
                .unwrap_or_default();
        server::ensure_started(access, state.clone(), token.clone());
        return Ok(build_status(state, Some(token)));
    }
    Ok(build_status(state, None))
}

pub async fn mcp_set_max_command_timeout_secs(secs: u64, state: &McpState) -> Result<(), String> {
    state
        .max_command_timeout_ms
        .store(secs.saturating_mul(1000), Ordering::Relaxed);
    Ok(())
}

pub async fn mcp_set_auto_revoke_minutes(minutes: u32, state: &McpState) -> Result<(), String> {
    state.auto_revoke_minutes.store(minutes, Ordering::Relaxed);
    Ok(())
}

/// Frontend-driven grant/revoke for one tab. Called on every toggle change
/// *and* on every SSH reconnect (with the same `tab_id`, new `session_id`) so
/// a grant never silently goes stale across a jump-host rebind. Refuses to
/// grant an SSH tab whose host has "Block AI Agent Access" enabled.
#[allow(clippy::too_many_arguments)]
pub async fn mcp_set_session_grant(
    tab_id: String,
    session_id: String,
    granted: bool,
    label: String,
    kind: SessionKind,
    host_id: Option<String>,
    hosts_db: &labonair_persistence::Database,
    state: &McpState,
) -> Result<(), String> {
    if granted {
        if let Some(hid) = &host_id {
            if host_blocks_agent_access(hosts_db, hid)? {
                return Err("this host has AI agent access blocked in its settings".to_string());
            }
        }
        let mut map = state.grants.lock().map_err(|e| e.to_string())?;
        map.insert(
            tab_id.clone(),
            SessionGrant {
                tab_id: tab_id.clone(),
                session_id,
                granted,
                label,
                kind,
                host_id,
            },
        );
        drop(map);
        state.touch(&tab_id);
    } else {
        let mut map = state.grants.lock().map_err(|e| e.to_string())?;
        map.remove(&tab_id);
    }
    Ok(())
}

/// Completes a pending `open_tab`/`close_tab` request the frontend was asked
/// to perform via the `mcp_open_tab_request`/`mcp_close_tab_request` events —
/// see `server.rs`'s `open_tab`/`close_tab` tool implementations.
pub async fn mcp_tab_op_response(
    request_id: String,
    result: TabOpResult,
    state: &McpState,
) -> Result<(), String> {
    let sender = {
        state
            .pending_tab_ops
            .lock()
            .map_err(|e| e.to_string())?
            .remove(&request_id)
    };
    if let Some(tx) = sender {
        let _ = tx.send(result);
    }
    Ok(())
}

/// Background sweep, started once at app startup regardless of whether the
/// bridge is currently enabled (cheap no-op when `auto_revoke_minutes == 0`
/// or there are no grants). Revokes any tab whose last grant/activity
/// timestamp is older than the configured window and notifies the frontend
/// via `mcp_grant_expired` so its local mirror (badge, context-menu checkbox)
/// clears without waiting for the user to notice.
pub fn spawn_auto_revoke_sweeper(events: EventBus, state: McpState) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(AUTO_REVOKE_SWEEP_INTERVAL).await;
            let minutes = state.auto_revoke_minutes.load(Ordering::Relaxed);
            if minutes == 0 {
                continue;
            }
            let cutoff = Duration::from_secs(minutes as u64 * 60);
            let now = Instant::now();
            let expired: Vec<String> = {
                let last_used = labonair_util::sync::lock(&state.last_used);
                last_used
                    .iter()
                    .filter(|(_, t)| now.duration_since(**t) > cutoff)
                    .map(|(k, _)| k.clone())
                    .collect()
            };
            if expired.is_empty() {
                continue;
            }
            {
                let mut grants = labonair_util::sync::lock(&state.grants);
                let mut last_used = labonair_util::sync::lock(&state.last_used);
                for tab_id in &expired {
                    grants.remove(tab_id);
                    last_used.remove(tab_id);
                }
            }
            for tab_id in expired {
                let _ = events.emit("mcp_grant_expired", serde_json::json!({ "tab_id": tab_id }));
            }
        }
    });
}

#[cfg(test)]
mod access_policy_tests {
    use super::host_blocks_agent_access;
    use labonair_persistence::{initialize_in_memory_database, Database};
    use std::sync::{Arc, Mutex};

    fn database() -> Database {
        Database(Arc::new(Mutex::new(
            initialize_in_memory_database().expect("in-memory schema"),
        )))
    }

    #[test]
    fn host_policy_allows_only_a_present_unblocked_host() {
        let db = database();
        {
            let conn = db.0.lock().expect("database lock");
            conn.execute(
                "INSERT INTO hosts (id, name, host_address, port, username, auth_method, created_at, block_agent_access) VALUES ('allowed', 'Allowed', 'localhost', 22, 'user', 'none', 0, 0)",
                [],
            )
            .expect("insert host");
            conn.execute(
                "INSERT INTO hosts (id, name, host_address, port, username, auth_method, created_at, block_agent_access) VALUES ('blocked', 'Blocked', 'localhost', 22, 'user', 'none', 0, 1)",
                [],
            )
            .expect("insert blocked host");
        }
        assert_eq!(host_blocks_agent_access(&db, "allowed"), Ok(false));
        assert_eq!(host_blocks_agent_access(&db, "blocked"), Ok(true));
        assert!(host_blocks_agent_access(&db, "missing").is_err());
    }

    #[test]
    fn host_policy_denies_on_database_query_or_lock_failure() {
        let db = database();
        db.0.lock()
            .expect("database lock")
            .execute_batch("DROP TABLE hosts")
            .expect("drop hosts table");
        assert!(host_blocks_agent_access(&db, "anything").is_err());

        let poisoned = database();
        let inner = Arc::clone(&poisoned.0);
        let _ = std::thread::spawn(move || {
            let _guard = inner.lock().expect("database lock");
            panic!("poison test mutex");
        })
        .join();
        assert!(host_blocks_agent_access(&poisoned, "anything").is_err());
    }
}

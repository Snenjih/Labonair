// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Concrete transport adapters for the UI-free SSH capability contracts.

use super::{client, config_parser, forwards::ForwardRegistry, pty, sftp as remote};
use labonair_errors::LabonairError;
use labonair_events::{EventBus, EventChannel, RawEvent};
use labonair_ssh::{
    BoxFuture, ForwardId, ForwardInfo, ForwardOpenRequest, ImportConflict, PromptAnswer,
    PromptRequestId, SharedSshEventSink, SshConfigEntry, SshConfigService, SshConnectRequest,
    SshConnectionEvent, SshConnectionService, SshConnectionTester, SshEventReceiver,
    SshEventSource, SshExecOutput, SshExecService, SshForwardService, SshPtyService,
    SshRemoteCommandService, SshRemoteFileService, SshSessionEvent, SshSessionId, SshTestResult,
};
use serde::Deserialize;

#[derive(Clone)]
pub struct SshConnectionServiceAdapter {
    state: super::SshState,
    trust: super::TrustState,
    prompts: super::prompts::PromptBroker,
    hosts_db: labonair_persistence::Database,
    secrets: std::sync::Arc<labonair_secrets::SecretsState>,
    events: EventBus,
}

impl SshConnectionServiceAdapter {
    pub fn new(
        state: super::SshState,
        trust: super::TrustState,
        prompts: super::prompts::PromptBroker,
        hosts_db: labonair_persistence::Database,
        secrets: std::sync::Arc<labonair_secrets::SecretsState>,
        events: EventBus,
    ) -> Self {
        Self {
            state,
            trust,
            prompts,
            hosts_db,
            secrets,
            events,
        }
    }
}

#[derive(Clone)]
pub struct SshConnectionTesterAdapter {
    trust: super::TrustState,
    hosts_db: labonair_persistence::Database,
    secrets: std::sync::Arc<labonair_secrets::SecretsState>,
    events: EventBus,
}

impl SshConnectionTesterAdapter {
    pub fn new(
        trust: super::TrustState,
        hosts_db: labonair_persistence::Database,
        secrets: std::sync::Arc<labonair_secrets::SecretsState>,
        events: EventBus,
    ) -> Self {
        Self {
            trust,
            hosts_db,
            secrets,
            events,
        }
    }
}

#[derive(Clone)]
pub struct SshConfigServiceAdapter {
    hosts_db: labonair_persistence::Database,
}

impl SshConfigServiceAdapter {
    pub fn new(hosts_db: labonair_persistence::Database) -> Self {
        Self { hosts_db }
    }
}

/// Port-forward capability over the shared [`ForwardRegistry`].
#[derive(Clone)]
pub struct SshForwardServiceAdapter {
    registry: ForwardRegistry,
}

impl SshForwardServiceAdapter {
    pub fn new(registry: ForwardRegistry) -> Self {
        Self { registry }
    }

    pub fn set_reconnect_policy(&self, policy: super::forwards::ReconnectPolicy) {
        self.registry.set_reconnect_policy(policy);
    }
}

/// Narrow adapter for PTY I/O. It deliberately owns only the SSH session
/// registry because writing and resizing an existing session do not require
/// host, trust, database, or secret state.
#[derive(Clone)]
pub struct SshPtyServiceAdapter {
    state: super::SshState,
}

impl SshPtyServiceAdapter {
    pub fn new(state: super::SshState) -> Self {
        Self { state }
    }
}

/// Narrow adapter for remote file operations that need connection-loss
/// reporting. It retains only `SshState` + the event bus, not the aggregate
/// composition bundle.
#[derive(Clone)]
pub struct SshRemoteServiceAdapter {
    state: super::SshState,
    events: EventBus,
}

impl SshRemoteServiceAdapter {
    pub fn new(state: super::SshState, events: EventBus) -> Self {
        Self { state, events }
    }
}

/// One-shot remote command execution over an existing session.
#[derive(Clone)]
pub struct SshExecServiceAdapter {
    state: super::SshState,
    events: EventBus,
}

impl SshExecServiceAdapter {
    pub fn new(state: super::SshState, events: EventBus) -> Self {
        Self { state, events }
    }
}

impl SshExecService for SshExecServiceAdapter {
    fn exec<'a>(
        &'a self,
        session_id: SshSessionId,
        command: String,
        stdin: Option<Vec<u8>>,
    ) -> BoxFuture<'a, Result<SshExecOutput, String>> {
        Box::pin(async move {
            super::exec::ssh_exec_raw(
                &self.state,
                &self.events,
                session_id.as_str(),
                command,
                stdin,
            )
            .await
        })
    }
}

/// Shell-composed adapter that translates the raw `EventBus` transport stream
/// into the narrow SSH connection-event contract.
#[derive(Clone)]
pub struct SshEventSourceAdapter {
    events: EventBus,
}

impl SshEventSourceAdapter {
    pub fn new(events: EventBus) -> Self {
        Self { events }
    }
}

struct SshEventReceiverAdapter {
    receiver: tokio::sync::broadcast::Receiver<RawEvent>,
}

#[derive(Deserialize)]
struct ConnectLogPayload {
    session_id: String,
    message: String,
}

#[derive(Deserialize)]
struct KnownHostsWarningPayload {
    session_id: String,
    #[serde(default)]
    prompt_request_id: Option<labonair_ssh::PromptRequestId>,
    fingerprint: String,
    #[serde(default)]
    sha256: Option<String>,
    host: String,
    is_mismatch: bool,
}

#[derive(Deserialize)]
struct AuthRequiredPayload {
    session_id: String,
    prompt_message: String,
    is_2fa: bool,
}

#[derive(Deserialize)]
struct SessionPayload {
    session_id: String,
    #[serde(default)]
    default_path: Option<String>,
}

fn decode_connection_event(raw: &RawEvent) -> Option<SshConnectionEvent> {
    match raw.name.as_str() {
        "ssh_connect_log" => serde_json::from_value::<ConnectLogPayload>(raw.payload.clone())
            .ok()
            .map(|payload| SshConnectionEvent::ConnectLog {
                session_id: payload.session_id,
                message: payload.message,
            }),
        "known_hosts_warning" => {
            serde_json::from_value::<KnownHostsWarningPayload>(raw.payload.clone())
                .ok()
                .map(|payload| SshConnectionEvent::KnownHostsWarning {
                    session_id: payload.session_id,
                    prompt_request_id: payload.prompt_request_id,
                    fingerprint: payload.fingerprint,
                    sha256: payload.sha256,
                    host: payload.host,
                    is_mismatch: payload.is_mismatch,
                })
        }
        "hop_prompt" => {
            #[derive(Deserialize)]
            struct HopPromptPayload {
                session_id: String,
                pending: labonair_ssh::PendingPrompt,
            }
            serde_json::from_value::<HopPromptPayload>(raw.payload.clone())
                .ok()
                .map(|p| SshConnectionEvent::HopPrompt {
                    session_id: p.session_id,
                    pending: p.pending,
                })
        }
        "auth_required" => serde_json::from_value::<AuthRequiredPayload>(raw.payload.clone())
            .ok()
            .map(|payload| SshConnectionEvent::AuthRequired {
                session_id: payload.session_id,
                prompt_message: payload.prompt_message,
                is_2fa: payload.is_2fa,
            }),
        "passphrase_required" => serde_json::from_value::<SessionPayload>(raw.payload.clone())
            .ok()
            .map(|payload| SshConnectionEvent::PassphraseRequired {
                session_id: payload.session_id,
            }),
        "session_established" => serde_json::from_value::<SessionPayload>(raw.payload.clone())
            .ok()
            .map(|payload| SshConnectionEvent::SessionEstablished {
                session_id: payload.session_id,
                default_path: payload.default_path,
            }),
        "ssh_connection_lost" => serde_json::from_value::<SessionPayload>(raw.payload.clone())
            .ok()
            .map(|payload| SshConnectionEvent::ConnectionLost {
                session_id: payload.session_id,
            }),
        _ => None,
    }
}

impl SshEventReceiver for SshEventReceiverAdapter {
    fn recv<'a>(&'a mut self) -> BoxFuture<'a, Option<SshConnectionEvent>> {
        Box::pin(async move {
            loop {
                match self.receiver.recv().await {
                    Ok(raw) => {
                        let event = decode_connection_event(&raw);
                        if event.is_some() {
                            return event;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!("SSH event source lagged; resyncing ({skipped} events)");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }
            }
        })
    }
}

impl SshEventSource for SshEventSourceAdapter {
    fn subscribe(&self) -> Box<dyn SshEventReceiver> {
        Box::new(SshEventReceiverAdapter {
            receiver: self.events.subscribe(),
        })
    }
}

impl From<config_parser::SshConfigEntry> for SshConfigEntry {
    fn from(entry: config_parser::SshConfigEntry) -> Self {
        Self {
            alias: entry.alias,
            host_address: entry.host_address,
            port: entry.port,
            username: entry.username,
            auth_method: entry.auth_method,
            private_key_path: entry.private_key_path,
            proxy_jump: entry.proxy_jump,
            forwards: entry.forwards,
        }
    }
}

impl From<SshConfigEntry> for config_parser::SshConfigEntry {
    fn from(entry: SshConfigEntry) -> Self {
        Self {
            alias: entry.alias,
            host_address: entry.host_address,
            port: entry.port,
            username: entry.username,
            auth_method: entry.auth_method,
            private_key_path: entry.private_key_path,
            proxy_jump: entry.proxy_jump,
            forwards: entry.forwards,
        }
    }
}

impl From<config_parser::ImportConflict> for ImportConflict {
    fn from(conflict: config_parser::ImportConflict) -> Self {
        match conflict {
            config_parser::ImportConflict::Skip => Self::Skip,
            config_parser::ImportConflict::Overwrite => Self::Overwrite,
            config_parser::ImportConflict::Rename => Self::Rename,
        }
    }
}

impl From<ImportConflict> for config_parser::ImportConflict {
    fn from(conflict: ImportConflict) -> Self {
        match conflict {
            ImportConflict::Skip => Self::Skip,
            ImportConflict::Overwrite => Self::Overwrite,
            ImportConflict::Rename => Self::Rename,
        }
    }
}

impl SshConnectionService for SshConnectionServiceAdapter {
    fn connect<'a>(
        &'a self,
        request: SshConnectRequest,
        events: SharedSshEventSink,
    ) -> BoxFuture<'a, Result<(), LabonairError>> {
        let state = self.state.clone();
        let trust = self.trust.clone();
        let hosts_db = self.hosts_db.clone();
        let secrets = self.secrets.clone();
        let event_bus = self.events.clone();
        let prompts = super::prompts::HopPrompts {
            broker: self.prompts.clone(),
            sink: std::sync::Arc::new(super::prompts::EventBusPromptSink(event_bus.clone())),
        };
        Box::pin(async move {
            let session_id = request.session_id.into();
            let on_event = EventChannel::new(move |event: pty::SshPtyEvent| match event {
                pty::SshPtyEvent::Data { data } => events.send(SshSessionEvent::Output { data }),
            });
            let auth_sock = request.auth_sock;
            client::with_agent_sock(
                auth_sock,
                client::ssh_connect(
                    client::SavedHostConnect {
                        session_id,
                        host_id: request.host_id,
                        passphrase: request.passphrase,
                        password_override: request.password,
                        initial_cols: request.initial_cols,
                        initial_rows: request.initial_rows,
                        blocks: request.blocks,
                        connect_timeout_secs: request.connect_timeout_secs,
                        default_keepalive_interval_secs: request.keepalive_interval_secs,
                        default_keepalive_max_failures: request.keepalive_max_failures,
                        prompts: Some(prompts),
                        route_override: request.route_override,
                    },
                    on_event,
                    &client::ConnectServices {
                        state: &state,
                        trust_state: &trust,
                        hosts_db: &hosts_db,
                        secrets: &secrets,
                        events: event_bus,
                    },
                ),
            )
            .await
        })
    }

    fn disconnect<'a>(&'a self, session_id: SshSessionId) -> BoxFuture<'a, Result<(), String>> {
        let state = self.state.clone();
        Box::pin(async move { client::ssh_disconnect(session_id.into(), &state).await })
    }

    fn trust_host<'a>(
        &'a self,
        session_id: SshSessionId,
        _prompt_request_id: Option<labonair_ssh::PromptRequestId>,
        accepted: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        let trust = self.trust.clone();
        Box::pin(async move { client::ssh_trust_host(session_id.into(), accepted, &trust).await })
    }

    fn answer_prompt<'a>(
        &'a self,
        _session_id: SshSessionId,
        request_id: labonair_ssh::PromptRequestId,
        answer: labonair_ssh::PromptAnswer,
    ) -> BoxFuture<'a, Result<(), String>> {
        let delivered = self.prompts.answer(&request_id, answer);
        Box::pin(async move {
            if delivered {
                Ok(())
            } else {
                Err("no pending prompt for this request".to_string())
            }
        })
    }
}

impl SshPtyService for SshPtyServiceAdapter {
    fn write<'a>(
        &'a self,
        session_id: SshSessionId,
        data: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        let state = self.state.clone();
        Box::pin(async move { pty::ssh_pty_write(session_id.into(), data, &state).await })
    }

    fn resize<'a>(
        &'a self,
        session_id: SshSessionId,
        cols: u32,
        rows: u32,
    ) -> BoxFuture<'a, Result<(), String>> {
        let state = self.state.clone();
        Box::pin(async move { pty::ssh_pty_resize(session_id.into(), cols, rows, &state).await })
    }
}

impl SshRemoteCommandService for SshRemoteServiceAdapter {
    fn chown<'a>(
        &'a self,
        session_id: SshSessionId,
        path: String,
        owner: String,
        group: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            remote::sftp_chown(session_id.into(), path, owner, group, &state, events)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn calculate_size<'a>(
        &'a self,
        session_id: SshSessionId,
        path: String,
    ) -> BoxFuture<'a, Result<String, String>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            remote::sftp_calculate_size(session_id.into(), path, &state, events)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn copy<'a>(
        &'a self,
        session_id: SshSessionId,
        from: String,
        to: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            remote::sftp_copy(session_id.into(), from, to, &state, events)
                .await
                .map_err(|error| error.to_string())
        })
    }
}

impl SshRemoteFileService for SshRemoteServiceAdapter {
    fn prepare_remote_edit<'a>(
        &'a self,
        session_id: SshSessionId,
        remote_path: String,
        max_bytes: Option<u64>,
    ) -> BoxFuture<'a, Result<String, String>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            remote::prepare_remote_edit(
                session_id.into(),
                remote_path,
                max_bytes,
                &state,
                events.clone(),
            )
            .await
            .map_err(|error| error.to_string())
        })
    }

    fn save_remote_edit<'a>(
        &'a self,
        session_id: SshSessionId,
        remote_path: String,
        local_temp_path: String,
        overwrite_changed: bool,
    ) -> BoxFuture<'a, Result<labonair_ssh::SshRemoteSave, String>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            remote::save_remote_edit(
                session_id.into(),
                remote_path,
                local_temp_path,
                overwrite_changed,
                &state,
                events,
            )
            .await
            .map_err(|error| error.to_string())
        })
    }

    fn cleanup_remote_edit_temp<'a>(
        &'a self,
        local_temp_path: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            remote::cleanup_remote_edit_temp(local_temp_path)
                .await
                .map_err(|error| error.to_string())
        })
    }
}

impl SshConnectionTester for SshConnectionTesterAdapter {
    fn test<'a>(
        &'a self,
        host_id: String,
        passphrase: Option<String>,
        password_override: Option<String>,
        connect_timeout_secs: Option<u64>,
    ) -> BoxFuture<'a, Result<SshTestResult, LabonairError>> {
        let trust = self.trust.clone();
        let hosts_db = self.hosts_db.clone();
        let secrets = self.secrets.clone();
        let events = self.events.clone();
        Box::pin(async move {
            client::ssh_test_connection(
                client::TestConnectionRequest {
                    host_id,
                    passphrase,
                    password_override,
                    connect_timeout_secs,
                },
                &trust,
                &hosts_db,
                &secrets,
                events,
            )
            .await
            .map(|result| match result {
                client::TestConnectionResult::Success => SshTestResult::Success,
                client::TestConnectionResult::UnknownHostKey {
                    fingerprint,
                    sha256,
                } => SshTestResult::UnknownHostKey {
                    fingerprint,
                    sha256,
                },
                client::TestConnectionResult::HostKeyChanged {
                    fingerprint,
                    sha256,
                } => SshTestResult::HostKeyChanged {
                    fingerprint,
                    sha256,
                },
            })
        })
    }
}

impl SshConfigService for SshConfigServiceAdapter {
    fn parse<'a>(&'a self) -> BoxFuture<'a, Result<Vec<SshConfigEntry>, String>> {
        Box::pin(async move {
            config_parser::parse_ssh_config_cmd()
                .await
                .map(|entries| entries.into_iter().map(Into::into).collect())
        })
    }

    fn import<'a>(
        &'a self,
        entries: Vec<SshConfigEntry>,
        conflict: ImportConflict,
    ) -> BoxFuture<'a, Result<Vec<String>, String>> {
        let hosts_db = self.hosts_db.clone();
        Box::pin(async move {
            let entries = entries.into_iter().map(Into::into).collect();
            config_parser::import_ssh_config_entries(entries, conflict.into(), &hosts_db).await
        })
    }

    fn export<'a>(&'a self, host_ids: Vec<String>) -> BoxFuture<'a, Result<String, String>> {
        let hosts_db = self.hosts_db.clone();
        Box::pin(async move { config_parser::export_ssh_config(host_ids, &hosts_db).await })
    }

    fn write_export<'a>(
        &'a self,
        block: String,
        append: bool,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move { config_parser::write_ssh_config_export(block, append).await })
    }
}

impl SshForwardService for SshForwardServiceAdapter {
    fn set_reconnect_policy(&self, enabled: bool) {
        self.registry
            .set_reconnect_policy(super::forwards::ReconnectPolicy {
                enabled,
                ..Default::default()
            });
    }

    fn open<'a>(&'a self, request: ForwardOpenRequest) -> BoxFuture<'a, Result<ForwardId, String>> {
        Box::pin(self.registry.open(request))
    }

    fn close<'a>(&'a self, id: ForwardId) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.registry.close(id))
    }

    fn restart<'a>(&'a self, id: ForwardId) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.registry.restart(id))
    }

    fn answer_prompt<'a>(
        &'a self,
        id: ForwardId,
        request_id: PromptRequestId,
        answer: PromptAnswer,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move { self.registry.answer_prompt(id, request_id, answer) })
    }

    fn attach_host<'a>(&'a self, host_id: String) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.registry.attach_host(host_id))
    }

    fn detach_host<'a>(&'a self, host_id: String) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.registry.detach_host(host_id))
    }

    fn list(&self) -> Vec<ForwardInfo> {
        self.registry.list()
    }

    fn revision(&self) -> tokio::sync::watch::Receiver<u64> {
        self.registry.revision()
    }
}

#[cfg(test)]
mod forward_adapter_tests {
    use super::*;
    use crate::forwards::{ForwardPrompts, ForwardSession, HostSessionFactory};
    use std::sync::Arc;

    struct NoHosts;

    impl HostSessionFactory for NoHosts {
        fn connect<'a>(
            &'a self,
            _: &'a str,
            _: ForwardPrompts,
        ) -> BoxFuture<'a, Result<Arc<dyn ForwardSession>, String>> {
            Box::pin(async { Err("no hosts".into()) })
        }

        fn saved(&self, _: &str) -> Vec<labonair_forwards::SavedForward> {
            Vec::new()
        }
    }

    #[tokio::test]
    async fn adapter_delegates_to_registry() {
        let adapter = SshForwardServiceAdapter::new(ForwardRegistry::new(Arc::new(NoHosts)));
        assert!(adapter.list().is_empty());
        assert!(adapter.attach_host("h".into()).await.is_ok());
        assert!(adapter.detach_host("h".into()).await.is_ok());
        assert!(adapter.close(ForwardId("nope".into())).await.is_err());
    }
}

#[cfg(test)]
mod host_key_payload_tests {
    use super::*;

    #[test]
    fn known_hosts_warning_without_sha256_still_decodes() {
        let raw = RawEvent {
            name: "known_hosts_warning".into(),
            payload: serde_json::json!({
                "session_id": "s", "fingerprint": "aa:bb", "host": "h", "is_mismatch": false
            }),
        };
        match decode_connection_event(&raw) {
            Some(SshConnectionEvent::KnownHostsWarning {
                fingerprint,
                sha256,
                ..
            }) => {
                assert_eq!(fingerprint, "aa:bb");
                assert_eq!(sha256, None);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! UI-free transfer capability contracts and lifecycle registry.
//!
//! The transfer module owns job identity, lifecycle state, progress, conflict
//! state, and history. Transport workers implement [`TransferService`], while
//! UI consumers receive immutable [`TransferSnapshot`] values from
//! [`TransferRegistry`]. No backend, GPUI, or SFTP implementation details are
//! allowed here.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, Mutex};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Identifies one particular conflict or file-error decision. The host
/// replaces it whenever a parked decision changes owner.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TransferPromptId(String);

impl TransferPromptId {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Upload,
    Download,
}

impl TransferDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Queued,
    Running,
    Paused,
    Cancelled,
    Completed,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransferJob {
    pub id: String,
    pub session_id: String,
    pub host_id: String,
    pub src_path: String,
    pub dest_path: String,
    pub direction: TransferDirection,
    pub status: TransferStatus,
    pub bytes_total: u64,
    pub bytes_transferred: u64,
    pub speed_bps: f64,
    #[serde(default)]
    pub skipped_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRequest {
    pub session_id: String,
    pub host_id: String,
    pub src_path: String,
    pub dest_path: String,
    pub direction: TransferDirection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferResolution {
    Overwrite,
    Skip,
    SkipAll,
    Rename(String),
    Abort,
}

impl TransferResolution {
    pub fn all_policy(&self) -> Option<Self> {
        match self {
            Self::Overwrite => Some(Self::Overwrite),
            Self::Skip => Some(Self::Skip),
            Self::SkipAll => Some(Self::SkipAll),
            Self::Rename(_) | Self::Abort => None,
        }
    }
}

/// Operations exposed by the transport worker to feature consumers.
pub trait TransferService: Send + Sync {
    fn enqueue<'a>(&'a self, request: TransferRequest) -> BoxFuture<'a, Result<String, String>>;

    fn cancel<'a>(&'a self, job_id: String) -> BoxFuture<'a, Result<(), String>>;

    fn resolve<'a>(
        &'a self,
        job_id: String,
        resolution: TransferResolution,
    ) -> BoxFuture<'a, Result<(), String>>;

    /// Claim a parked conflict that has no live decision owner. Local
    /// services already deliver actionable events to their single UI, so the
    /// default is only used by adapters that do not support remote takeover.
    fn recover_conflict<'a>(&'a self, _job_id: String) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Err("this transfer service cannot take over conflicts".into()) })
    }

    /// Resolve one identified prompt. The default ignores the request ID;
    /// hosted implementations validate it at their boundary.
    fn resolve_prompt<'a>(
        &'a self,
        job_id: String,
        resolution: TransferResolution,
        _prompt_request_id: Option<TransferPromptId>,
    ) -> BoxFuture<'a, Result<(), String>> {
        self.resolve(job_id, resolution)
    }
}

/// A transfer queue together with its lifecycle events. Consumers that must
/// observe a job to its end use this instead of wiring both halves themselves.
#[derive(Clone)]
pub struct TransferHandle {
    service: Arc<dyn TransferService>,
    events: Arc<dyn TransferEventSource>,
}

impl TransferHandle {
    pub fn new(service: Arc<dyn TransferService>, events: Arc<dyn TransferEventSource>) -> Self {
        Self { service, events }
    }

    pub fn service(&self) -> &Arc<dyn TransferService> {
        &self.service
    }

    pub fn events(&self) -> &Arc<dyn TransferEventSource> {
        &self.events
    }

    /// Enqueues `request` and resolves when its job reaches a terminal state.
    /// Subscribes before enqueueing so the terminal event cannot be missed.
    pub async fn enqueue_and_wait(&self, request: TransferRequest) -> Result<(), String> {
        let mut receiver = self.events.subscribe();
        let job_id = self.service.enqueue(request).await?;
        loop {
            match receiver.recv().await {
                Ok(TransferEvent::Progress(job)) if job.id == job_id => match job.status {
                    TransferStatus::Completed => return Ok(()),
                    TransferStatus::Failed(error) => return Err(error),
                    TransferStatus::Cancelled => return Err("the transfer was cancelled".into()),
                    TransferStatus::Queued | TransferStatus::Running | TransferStatus::Paused => {}
                },
                Ok(_) => {}
                Err(TransferEventError::Lagged(_)) => {
                    return Err("transfer progress events were lost".into())
                }
                Err(TransferEventError::Closed) => {
                    return Err("the transfer event stream closed".into())
                }
            }
        }
    }
}

impl TransferService for TransferHandle {
    fn enqueue<'a>(&'a self, request: TransferRequest) -> BoxFuture<'a, Result<String, String>> {
        self.service.enqueue(request)
    }

    fn cancel<'a>(&'a self, job_id: String) -> BoxFuture<'a, Result<(), String>> {
        self.service.cancel(job_id)
    }

    fn resolve<'a>(
        &'a self,
        job_id: String,
        resolution: TransferResolution,
    ) -> BoxFuture<'a, Result<(), String>> {
        self.service.resolve(job_id, resolution)
    }

    fn recover_conflict<'a>(&'a self, job_id: String) -> BoxFuture<'a, Result<(), String>> {
        self.service.recover_conflict(job_id)
    }

    fn resolve_prompt<'a>(
        &'a self,
        job_id: String,
        resolution: TransferResolution,
        prompt_request_id: Option<TransferPromptId>,
    ) -> BoxFuture<'a, Result<(), String>> {
        self.service
            .resolve_prompt(job_id, resolution, prompt_request_id)
    }
}

/// Messages sent to a transport-backed transfer worker.
#[derive(Debug)]
pub enum WorkerMessage {
    Enqueue(TransferJob),
    Cancel(String),
    ResolveConflict {
        job_id: String,
        resolution: TransferResolution,
    },
    SessionReconnected(String),
}

pub type ConflictMap = Arc<Mutex<HashMap<String, oneshot::Sender<TransferResolution>>>>;

#[derive(Debug, Clone, Serialize)]
pub struct TransferStepPayload {
    pub job_id: String,
    pub ts: i64,
    pub message: String,
}

/// Shared queue state owned by Transfers and consumed by its transport
/// adapter. The concrete worker remains free to depend on SSH/SFTP internals.
#[derive(Clone)]
pub struct TransferWorkerState {
    pub sender: mpsc::Sender<WorkerMessage>,
    pub conflicts: ConflictMap,
    pub settings: Arc<TransferSettings>,
}

pub struct TransferSettings {
    pub max_concurrent: AtomicUsize,
    pub chunk_size: AtomicUsize,
    pub default_conflict_resolution: std::sync::Mutex<String>,
    pub on_folder_file_error: std::sync::Mutex<String>,
}

impl Default for TransferSettings {
    fn default() -> Self {
        Self {
            max_concurrent: AtomicUsize::new(2),
            chunk_size: AtomicUsize::new(65536),
            default_conflict_resolution: std::sync::Mutex::new("ask".to_string()),
            on_folder_file_error: std::sync::Mutex::new("ask".to_string()),
        }
    }
}

/// Error returned by a typed transfer event stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferEventError {
    Lagged(u64),
    Closed,
}

/// Backend-independent source of worker lifecycle events.
pub trait TransferEventSource: Send + Sync {
    fn subscribe(&self) -> Box<dyn TransferEventReceiver>;
}

pub trait TransferEventReceiver: Send {
    fn recv<'a>(&'a mut self) -> BoxFuture<'a, Result<TransferEvent, TransferEventError>>;
}

/// An event source whose stream is already closed, for consumers that run
/// without a transfer backend.
pub struct ClosedTransferEvents;

impl TransferEventSource for ClosedTransferEvents {
    fn subscribe(&self) -> Box<dyn TransferEventReceiver> {
        Box::new(ClosedTransferEvents)
    }
}

impl TransferEventReceiver for ClosedTransferEvents {
    fn recv<'a>(&'a mut self) -> BoxFuture<'a, Result<TransferEvent, TransferEventError>> {
        Box::pin(async { Err(TransferEventError::Closed) })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransferEvent {
    Progress(TransferJob),
    Step {
        job_id: String,
        timestamp: i64,
        message: String,
    },
    Conflict {
        job_id: String,
        source_path: String,
        destination_path: String,
        actionable: bool,
        recoverable: bool,
        prompt_request_id: Option<TransferPromptId>,
    },
    FileError {
        job_id: String,
        path: String,
        error: String,
        actionable: bool,
        recoverable: bool,
        prompt_request_id: Option<TransferPromptId>,
    },
}

impl TransferEvent {
    /// Decode the SSH event-bus wire shape at the capability boundary.
    pub fn from_raw(name: &str, payload: &serde_json::Value) -> Option<Self> {
        match name {
            "transfer_progress" => serde_json::from_value::<TransferJob>(payload.clone())
                .ok()
                .map(Self::Progress),
            "transfer_step" => Some(Self::Step {
                job_id: payload.get("job_id")?.as_str()?.to_string(),
                timestamp: payload.get("ts").and_then(|v| v.as_i64()).unwrap_or(0),
                message: payload.get("message")?.as_str()?.to_string(),
            }),
            "file_conflict" => Some(Self::Conflict {
                job_id: payload.get("job_id")?.as_str()?.to_string(),
                source_path: payload.get("src_path")?.as_str()?.to_string(),
                destination_path: payload.get("dest_path")?.as_str()?.to_string(),
                actionable: payload
                    .get("actionable")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true),
                recoverable: payload
                    .get("recoverable")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                prompt_request_id: payload
                    .get("prompt_request_id")
                    .and_then(serde_json::Value::as_str)
                    .map(|value| TransferPromptId::new(value.to_string())),
            }),
            "file_error" => Some(Self::FileError {
                job_id: payload.get("job_id")?.as_str()?.to_string(),
                path: payload.get("path")?.as_str()?.to_string(),
                error: payload.get("error")?.as_str()?.to_string(),
                actionable: payload
                    .get("actionable")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true),
                recoverable: payload
                    .get("recoverable")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                prompt_request_id: payload
                    .get("prompt_request_id")
                    .and_then(serde_json::Value::as_str)
                    .map(|value| TransferPromptId::new(value.to_string())),
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferConflict {
    pub source_path: String,
    pub destination_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferFileError {
    pub path: String,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TransferSnapshot {
    pub job: TransferJob,
    pub steps: Vec<TransferStep>,
    pub conflict: Option<TransferConflict>,
    pub file_error: Option<TransferFileError>,
    pub prompt_request_id: Option<TransferPromptId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferStep {
    pub timestamp: i64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveRequest {
    pub job_id: String,
    pub resolution: TransferResolution,
    pub prompt_request_id: Option<TransferPromptId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryUpdate {
    None,
    Completed {
        session_id: String,
        direction: TransferDirection,
    },
    Resolve(Vec<ResolveRequest>),
}

struct Record {
    job: TransferJob,
    steps: Vec<TransferStep>,
    conflict: Option<TransferConflict>,
    file_error: Option<TransferFileError>,
    prompt_request_id: Option<TransferPromptId>,
}

/// The single owner of transfer lifecycle state.
#[derive(Default)]
pub struct TransferRegistry {
    records: Vec<Record>,
    sticky: std::collections::HashMap<String, TransferResolution>,
}

impl TransferRegistry {
    pub fn apply(&mut self, event: TransferEvent) -> RegistryUpdate {
        match event {
            TransferEvent::Progress(job) => {
                let completed = matches!(job.status, TransferStatus::Completed);
                let completion = (job.session_id.clone(), job.direction);
                if let Some(record) = self.records.iter_mut().find(|r| r.job.id == job.id) {
                    record.job = job;
                    if !matches!(record.job.status, TransferStatus::Queued) {
                        record.conflict = None;
                        record.file_error = None;
                        record.prompt_request_id = None;
                    }
                } else {
                    self.records.insert(
                        0,
                        Record {
                            job,
                            steps: Vec::new(),
                            conflict: None,
                            file_error: None,
                            prompt_request_id: None,
                        },
                    );
                }
                if completed {
                    RegistryUpdate::Completed {
                        session_id: completion.0,
                        direction: completion.1,
                    }
                } else {
                    RegistryUpdate::None
                }
            }
            TransferEvent::Step {
                job_id,
                timestamp,
                message,
            } => {
                if let Some(record) = self.records.iter_mut().find(|r| r.job.id == job_id) {
                    record.steps.push(TransferStep { timestamp, message });
                }
                RegistryUpdate::None
            }
            TransferEvent::Conflict {
                job_id,
                source_path,
                destination_path,
                actionable: _,
                recoverable: _,
                prompt_request_id,
            } => {
                let Some(record) = self.records.iter_mut().find(|r| r.job.id == job_id) else {
                    return RegistryUpdate::None;
                };
                if let Some(policy) = self
                    .sticky
                    .get(&record.job.session_id)
                    .filter(|policy| {
                        matches!(
                            policy,
                            TransferResolution::Overwrite | TransferResolution::Skip
                        )
                    })
                    .cloned()
                {
                    return RegistryUpdate::Resolve(vec![ResolveRequest {
                        job_id,
                        resolution: policy,
                        prompt_request_id,
                    }]);
                }
                record.conflict = Some(TransferConflict {
                    source_path,
                    destination_path,
                });
                record.file_error = None;
                record.prompt_request_id = prompt_request_id;
                record.job.status = TransferStatus::Paused;
                RegistryUpdate::None
            }
            TransferEvent::FileError {
                job_id,
                path,
                error,
                actionable: _,
                recoverable: _,
                prompt_request_id,
            } => {
                if let Some(policy) = self
                    .sticky
                    .get(&self.session_of(&job_id).unwrap_or_default())
                    .filter(|policy| matches!(policy, TransferResolution::SkipAll))
                    .cloned()
                {
                    return RegistryUpdate::Resolve(vec![ResolveRequest {
                        job_id,
                        resolution: policy,
                        prompt_request_id,
                    }]);
                }
                if let Some(record) = self.records.iter_mut().find(|r| r.job.id == job_id) {
                    record.file_error = Some(TransferFileError { path, error });
                    record.conflict = None;
                    record.prompt_request_id = prompt_request_id;
                    record.job.status = TransferStatus::Paused;
                }
                RegistryUpdate::None
            }
        }
    }

    pub fn resolve(&mut self, job_id: &str, resolution: TransferResolution) -> RegistryUpdate {
        let Some(record) = self.records.iter_mut().find(|r| r.job.id == job_id) else {
            return RegistryUpdate::None;
        };
        let session_id = record.job.session_id.clone();
        let mut requests = vec![ResolveRequest {
            job_id: job_id.to_string(),
            resolution: resolution.clone(),
            prompt_request_id: record.prompt_request_id.clone(),
        }];
        if let Some(policy) = resolution.all_policy() {
            self.sticky.insert(session_id.clone(), policy.clone());
            let siblings: Vec<String> = if matches!(
                policy,
                TransferResolution::Overwrite | TransferResolution::Skip
            ) {
                self.records
                    .iter()
                    .filter(|r| {
                        r.job.session_id == session_id && r.job.id != job_id && r.conflict.is_some()
                    })
                    .map(|r| r.job.id.clone())
                    .collect()
            } else {
                Vec::new()
            };
            requests.extend(siblings.into_iter().map(|sibling| {
                ResolveRequest {
                    prompt_request_id: self
                        .records
                        .iter()
                        .find(|record| record.job.id == sibling)
                        .and_then(|record| record.prompt_request_id.clone()),
                    job_id: sibling,
                    resolution: policy.clone(),
                }
            }));
        }
        for request in &requests {
            if let Some(record) = self.records.iter_mut().find(|r| r.job.id == request.job_id) {
                record.conflict = None;
                record.file_error = None;
                record.prompt_request_id = None;
                record.job.status = TransferStatus::Running;
            }
        }
        RegistryUpdate::Resolve(requests)
    }

    pub fn snapshot(&self) -> Vec<TransferSnapshot> {
        self.records
            .iter()
            .map(|record| TransferSnapshot {
                job: record.job.clone(),
                steps: record.steps.clone(),
                conflict: record.conflict.clone(),
                file_error: record.file_error.clone(),
                prompt_request_id: record.prompt_request_id.clone(),
            })
            .collect()
    }

    pub fn active_count(&self) -> usize {
        self.records
            .iter()
            .filter(|record| {
                matches!(
                    record.job.status,
                    TransferStatus::Queued | TransferStatus::Running
                )
            })
            .count()
    }

    fn session_of(&self, job_id: &str) -> Option<String> {
        self.records
            .iter()
            .find(|record| record.job.id == job_id)
            .map(|record| record.job.session_id.clone())
    }

    pub fn clear_completed(&mut self) {
        self.records.retain(|record| {
            !matches!(
                record.job.status,
                TransferStatus::Completed | TransferStatus::Cancelled | TransferStatus::Failed(_)
            )
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, status: TransferStatus) -> TransferJob {
        TransferJob {
            id: id.into(),
            session_id: "session".into(),
            host_id: "host-1".into(),
            src_path: "/source".into(),
            dest_path: "/destination".into(),
            direction: TransferDirection::Upload,
            status,
            bytes_total: 10,
            bytes_transferred: 0,
            speed_bps: 0.0,
            skipped_count: 0,
        }
    }

    #[test]
    fn progress_is_retained_and_completion_is_reported() {
        let mut registry = TransferRegistry::default();
        assert_eq!(
            registry.apply(TransferEvent::Progress(job("a", TransferStatus::Queued))),
            RegistryUpdate::None
        );
        assert_eq!(registry.active_count(), 1);
        assert_eq!(
            registry.apply(TransferEvent::Progress(job("a", TransferStatus::Completed))),
            RegistryUpdate::Completed {
                session_id: "session".into(),
                direction: TransferDirection::Upload,
            }
        );
    }

    #[test]
    fn all_resolution_fans_out_to_paused_siblings() {
        let mut registry = TransferRegistry::default();
        for id in ["a", "b"] {
            registry.apply(TransferEvent::Progress(job(id, TransferStatus::Running)));
            registry.apply(TransferEvent::Conflict {
                job_id: id.into(),
                source_path: "/source".into(),
                destination_path: "/destination".into(),
                actionable: true,
                recoverable: false,
                prompt_request_id: None,
            });
        }
        let RegistryUpdate::Resolve(requests) = registry.resolve("a", TransferResolution::Skip)
        else {
            panic!("expected conflict resolution requests");
        };
        assert_eq!(requests.len(), 2);
        assert_eq!(registry.active_count(), 2);
    }

    #[test]
    fn skip_all_is_scoped_to_file_errors_not_conflicts() {
        let mut registry = TransferRegistry::default();
        for id in ["a", "b"] {
            registry.apply(TransferEvent::Progress(job(id, TransferStatus::Running)));
            registry.apply(TransferEvent::FileError {
                job_id: id.into(),
                path: "/file".into(),
                error: "read failed".into(),
                actionable: true,
                recoverable: false,
                prompt_request_id: None,
            });
        }

        let RegistryUpdate::Resolve(requests) = registry.resolve("a", TransferResolution::SkipAll)
        else {
            panic!("expected file-error resolution request");
        };
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].resolution, TransferResolution::SkipAll);

        let update = registry.apply(TransferEvent::FileError {
            job_id: "b".into(),
            path: "/next-file".into(),
            error: "read failed".into(),
            actionable: true,
            recoverable: false,
            prompt_request_id: None,
        });
        assert_eq!(
            update,
            RegistryUpdate::Resolve(vec![ResolveRequest {
                job_id: "b".into(),
                resolution: TransferResolution::SkipAll,
                prompt_request_id: None,
            }])
        );
    }

    #[test]
    fn raw_event_decoder_rejects_unknown_names() {
        assert!(TransferEvent::from_raw("unknown", &serde_json::json!({})).is_none());
    }

    #[test]
    fn decision_request_ids_survive_registry_and_resolution() {
        let request_id = TransferPromptId::new("request-1".into());
        let event = TransferEvent::from_raw(
            "file_conflict",
            &serde_json::json!({
                "job_id": "a",
                "src_path": "/source",
                "dest_path": "/destination",
                "actionable": true,
                "recoverable": false,
                "prompt_request_id": request_id.as_str(),
            }),
        )
        .expect("conflict event");
        let mut registry = TransferRegistry::default();
        registry.apply(TransferEvent::Progress(job("a", TransferStatus::Running)));
        assert_eq!(registry.apply(event), RegistryUpdate::None);
        assert_eq!(
            registry.snapshot()[0].prompt_request_id,
            Some(request_id.clone())
        );

        let RegistryUpdate::Resolve(requests) = registry.resolve("a", TransferResolution::Skip)
        else {
            panic!("expected conflict resolution request");
        };
        assert_eq!(requests[0].prompt_request_id, Some(request_id));
    }

    struct ScriptedTransfers {
        events: Vec<TransferEvent>,
    }

    struct ScriptedReceiver(std::collections::VecDeque<TransferEvent>);

    impl TransferEventReceiver for ScriptedReceiver {
        fn recv<'a>(&'a mut self) -> BoxFuture<'a, Result<TransferEvent, TransferEventError>> {
            let next = self.0.pop_front().ok_or(TransferEventError::Closed);
            Box::pin(async move { next })
        }
    }

    impl TransferEventSource for ScriptedTransfers {
        fn subscribe(&self) -> Box<dyn TransferEventReceiver> {
            Box::new(ScriptedReceiver(self.events.clone().into()))
        }
    }

    impl TransferService for ScriptedTransfers {
        fn enqueue<'a>(&'a self, _: TransferRequest) -> BoxFuture<'a, Result<String, String>> {
            Box::pin(async { Ok("job-1".to_string()) })
        }

        fn cancel<'a>(&'a self, _: String) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn resolve<'a>(
            &'a self,
            _: String,
            _: TransferResolution,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn enqueue_and_wait_outcome(events: Vec<TransferEvent>) -> Result<(), String> {
        let transfers = Arc::new(ScriptedTransfers { events });
        let handle = TransferHandle::new(transfers.clone(), transfers);
        let request = TransferRequest {
            session_id: "session".into(),
            host_id: "host-1".into(),
            src_path: "/a".into(),
            dest_path: "/b".into(),
            direction: TransferDirection::Download,
        };
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(handle.enqueue_and_wait(request))
    }

    #[test]
    fn enqueue_and_wait_waits_for_its_own_job_to_complete() {
        let outcome = enqueue_and_wait_outcome(vec![
            TransferEvent::Progress(job("other", TransferStatus::Failed("not mine".into()))),
            TransferEvent::Progress(job("job-1", TransferStatus::Running)),
            TransferEvent::Progress(job("job-1", TransferStatus::Completed)),
        ]);
        assert_eq!(outcome, Ok(()));
    }

    #[test]
    fn enqueue_and_wait_reports_failure_cancel_and_closed_stream() {
        assert_eq!(
            enqueue_and_wait_outcome(vec![TransferEvent::Progress(job(
                "job-1",
                TransferStatus::Failed("boom".into())
            ))]),
            Err("boom".to_string())
        );
        assert!(enqueue_and_wait_outcome(vec![TransferEvent::Progress(job(
            "job-1",
            TransferStatus::Cancelled
        ))])
        .is_err_and(|e| e.contains("cancelled")));
        assert!(enqueue_and_wait_outcome(Vec::new()).is_err_and(|e| e.contains("closed")));
    }
}

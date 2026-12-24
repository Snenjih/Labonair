// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Isolated user scripting runtime. Product integrations are registered by
//! their owners and are deliberately absent from this core crate.

pub mod command_provider;
mod handles;
pub mod host_calls;
mod lab_api;
mod require;
use handles::*;
pub use require::resolve_module_path;
use require::*;

use mlua::{Lua, LuaSerdeExt, StdLib, Value, VmState};
use serde_json::Value as JsonValue;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const LUA_MEMORY_LIMIT: usize = 256 * 1024 * 1024;
pub const LOAD_BUDGET: Duration = Duration::from_secs(2);
pub const EVENT_BUDGET: Duration = Duration::from_secs(5);
pub const ACTION_BUDGET: Duration = Duration::from_secs(30);
pub const SCRIPT_API_VERSION: &str = "1";
static NEXT_CALLBACK_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_HOST_CALL_ID: AtomicU64 = AtomicU64::new(1);
const HOST_CALL_QUEUE_CAPACITY: usize = 64;
const HOST_CALL_MAX_BYTES: usize = 64 * 1024;
#[cfg(not(test))]
const HOST_CALL_RETURN_RESERVE: Duration = Duration::from_millis(25);
// Tests assert that a timed-out host call returns to Lua before the callback
// interrupt fires; a loaded CI runner can deschedule the thread far longer than
// the production reserve.
#[cfg(test)]
const HOST_CALL_RETURN_RESERVE: Duration = Duration::from_millis(750);
const HOST_CALL_PENDING: u8 = 0;
const HOST_CALL_RUNNING: u8 = 1;
const HOST_CALL_CANCELLED: u8 = 2;
const HOST_CALL_COMPLETE: u8 = 3;
const SCRIPT_FS_MAX_BYTES: usize = 1024 * 1024;
const SCRIPT_FS_MAX_ENTRIES: usize = 1_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptContribution {
    pub settings: BTreeMap<String, JsonValue>,
    pub setting_lines: BTreeMap<String, usize>,
    pub bindings: Vec<JsonValue>,
    pub actions: Vec<ScriptAction>,
    pub events: Vec<ScriptEvent>,
    pub timers: Vec<ScriptTimer>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptAction {
    pub name: String,
    pub title: String,
    pub description: String,
    pub category: String,
    pub keywords: Vec<String>,
    pub args: JsonValue,
    pub contexts: Vec<String>,
    pub callback_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptEvent {
    pub name: String,
    pub callback_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptTimer {
    pub seconds: f64,
    pub repeat: bool,
    pub callback_id: String,
}

struct ActiveScript {
    lua: Lua,
    contribution: ScriptContribution,
    active_callbacks: Arc<Mutex<std::collections::BTreeSet<String>>>,
    due_timers: Vec<(Instant, usize)>,
    disabled_callbacks: std::collections::BTreeSet<String>,
    callback_failures: BTreeMap<String, u8>,
    host_deadline: Arc<Mutex<Option<Instant>>>,
    callback_failures_tx: SyncSender<ScriptCallbackFailure>,
}

struct EvaluatedScript {
    contribution: ScriptContribution,
    lua: Lua,
    active_callbacks: Arc<Mutex<std::collections::BTreeSet<String>>>,
    host_deadline: Arc<Mutex<Option<Instant>>>,
}

impl ScriptContribution {
    /// Converts dotted setting paths into the canonical typed settings tree.
    pub fn settings_content(
        &self,
    ) -> Result<labonair_settings_content::SettingsContent, ScriptError> {
        let mut accepted = JsonValue::Object(Default::default());
        for (path, value) in &self.settings {
            let parts: Vec<_> = path.split('.').collect();
            if parts.len() < 2
                || parts.iter().any(|part| part.is_empty())
                || !matches!(
                    parts[0],
                    "general"
                        | "appearance"
                        | "automation"
                        | "terminal"
                        | "editor"
                        | "fileManager"
                        | "workspace"
                        | "connections"
                )
            {
                tracing::warn!(
                    path,
                    line = self.setting_lines.get(path).copied().unwrap_or_default(),
                    "ignoring unknown or malformed script setting path"
                );
                continue;
            }
            let mut candidate = JsonValue::Object(Default::default());
            if insert_path(&mut candidate, &parts, value.clone()).is_err() {
                tracing::warn!(
                    path,
                    line = self.setting_lines.get(path).copied().unwrap_or_default(),
                    "ignoring malformed script setting path"
                );
                continue;
            }
            let input = serde_json::to_string(&candidate)
                .map_err(|_| ScriptError::InvalidSetting("<serialization>".into()))?;
            let (_, errors) = labonair_settings_content::parse(&input);
            if let Some(error) = errors.first() {
                tracing::warn!(
                    path,
                    line = self.setting_lines.get(path).copied().unwrap_or_default(),
                    area = error.area,
                    "ignoring invalid script setting value"
                );
                continue;
            }
            insert_path(&mut accepted, &parts, value.clone())
                .map_err(|()| ScriptError::InvalidSetting(path.clone()))?;
        }
        let input = serde_json::to_string(&accepted)
            .map_err(|_| ScriptError::InvalidSetting("<serialization>".into()))?;
        let (content, errors) = labonair_settings_content::parse(&input);
        if errors.is_empty() {
            Ok(content)
        } else {
            Err(ScriptError::InvalidSetting(errors[0].area.into()))
        }
    }
}

fn insert_path(root: &mut JsonValue, parts: &[&str], value: JsonValue) -> Result<(), ()> {
    let Some((head, tail)) = parts.split_first() else {
        return Err(());
    };
    let object = root.as_object_mut().ok_or(())?;
    if tail.is_empty() {
        object.insert((*head).to_owned(), value);
        return Ok(());
    }
    let child = object
        .entry((*head).to_owned())
        .or_insert_with(|| JsonValue::Object(Default::default()));
    if !child.is_object() {
        return Err(());
    }
    insert_path(child, tail, value)
}

#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    #[error("scripting worker is unavailable")]
    WorkerUnavailable,
    #[error("could not start scripting worker: {0}")]
    WorkerStart(String),
    #[error("script evaluation failed: {0}")]
    Evaluation(String),
    #[error("scripting worker queue is full")]
    QueueFull,
    #[error("could not resolve required module `{0}` inside the user config directory")]
    ModuleOutsideConfig(String),
    #[error("invalid script setting `{0}`")]
    InvalidSetting(String),
    #[error("script host-call receiver is unavailable")]
    HostReceiverUnavailable,
}

/// A bounded request from trusted `init.lua` code to an application owner.
/// Requests contain plain data, never GPUI or feature-owned entities.
pub struct ScriptHostRequest {
    pub id: u64,
    /// Origin used by owner command routing and authorization checks.
    pub origin: String,
    pub method: String,
    pub params: JsonValue,
    pub cancel: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    reply: SyncSender<Result<JsonValue, String>>,
}

impl ScriptHostRequest {
    #[cfg(test)]
    fn for_test(method: &str) -> (Self, Receiver<Result<JsonValue, String>>) {
        let (reply, result) = mpsc::sync_channel(1);
        let request = Self {
            id: 1,
            origin: "lua".into(),
            method: method.into(),
            params: JsonValue::Null,
            cancel: Arc::new(AtomicBool::new(false)),
            state: Arc::new(AtomicU8::new(HOST_CALL_RUNNING)),
            reply,
        };
        (request, result)
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.load(Ordering::Acquire) == HOST_CALL_CANCELLED
    }

    /// Claims a pending operation. A timed-out request cannot start afterward.
    pub fn try_begin(&self) -> bool {
        self.state
            .compare_exchange(
                HOST_CALL_PENDING,
                HOST_CALL_RUNNING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    /// Cancels pending or running work when the Lua callback budget expires.
    pub fn cancel(&self) {
        loop {
            let state = self.state.load(Ordering::Acquire);
            if matches!(state, HOST_CALL_CANCELLED | HOST_CALL_COMPLETE) {
                return;
            }
            if self
                .state
                .compare_exchange(
                    state,
                    HOST_CALL_CANCELLED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                return;
            }
        }
    }

    pub fn respond(self, result: Result<JsonValue, String>) {
        if self.state.load(Ordering::Acquire) == HOST_CALL_RUNNING {
            let result = result
                .and_then(|value| {
                    let encoded = serde_json::to_vec(&value)
                        .map_err(|error| format!("could not encode host result: {error}"))?;
                    if encoded.len() > HOST_CALL_MAX_BYTES {
                        return Err("result exceeds 65536 bytes".into());
                    }
                    Ok(value)
                })
                .map_err(|error| {
                    if error.len() > HOST_CALL_MAX_BYTES {
                        "script host-call error exceeds 64 KiB".into()
                    } else {
                        error
                    }
                });
            if self
                .state
                .compare_exchange(
                    HOST_CALL_RUNNING,
                    HOST_CALL_COMPLETE,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                let _ = self.reply.send(result);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptCallbackFailure {
    pub callback_id: String,
    pub message: String,
}

enum WorkerMessage {
    Reload(String, Sender<Result<ScriptContribution, ScriptError>>),
    Invoke(String, JsonValue, Sender<Result<JsonValue, ScriptError>>),
    Event(String, JsonValue),
    Stop,
}

/// A dedicated thread owns all Luau states. Callers only exchange source and
/// plain Rust contribution data with it.
pub struct ScriptWorker {
    sender: SyncSender<WorkerMessage>,
    current: Arc<Mutex<ScriptContribution>>,
    host_requests: Arc<Mutex<Receiver<ScriptHostRequest>>>,
    callback_failures: Arc<Mutex<Receiver<ScriptCallbackFailure>>>,
}

impl Clone for ScriptWorker {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            current: Arc::clone(&self.current),
            host_requests: Arc::clone(&self.host_requests),
            callback_failures: Arc::clone(&self.callback_failures),
        }
    }
}

impl ScriptWorker {
    pub fn spawn(config_dir: PathBuf) -> Result<Self, ScriptError> {
        let (sender, receiver) = mpsc::sync_channel(256);
        let (host_sender, host_receiver) = mpsc::sync_channel(HOST_CALL_QUEUE_CAPACITY);
        let (failure_sender, failure_receiver) = mpsc::sync_channel(64);
        let current = Arc::new(Mutex::new(ScriptContribution::default()));
        let worker_current = Arc::clone(&current);
        std::thread::Builder::new()
            .name("labonair-luau".into())
            .spawn(move || {
                worker_loop(
                    config_dir,
                    receiver,
                    worker_current,
                    host_sender,
                    failure_sender,
                )
            })
            .map_err(|error| ScriptError::WorkerStart(error.to_string()))?;
        Ok(Self {
            sender,
            current,
            host_requests: Arc::new(Mutex::new(host_receiver)),
            callback_failures: Arc::new(Mutex::new(failure_receiver)),
        })
    }

    /// Schedules a transactional reload and returns its completion receiver.
    pub fn reload(
        &self,
        source: String,
    ) -> Result<Receiver<Result<ScriptContribution, ScriptError>>, ScriptError> {
        let (reply, result) = mpsc::channel();
        self.sender
            .try_send(WorkerMessage::Reload(source, reply))
            .map_err(map_send_error)?;
        Ok(result)
    }

    /// Queue a worker-owned action callback without blocking the caller.
    pub fn invoke(
        &self,
        callback_id: impl Into<String>,
        args: JsonValue,
    ) -> Result<Receiver<Result<JsonValue, ScriptError>>, ScriptError> {
        let (reply, result) = mpsc::channel();
        self.sender
            .try_send(WorkerMessage::Invoke(callback_id.into(), args, reply))
            .map_err(map_send_error)?;
        Ok(result)
    }

    /// Best-effort, bounded event delivery to the worker.
    pub fn publish_event(
        &self,
        name: impl Into<String>,
        event: JsonValue,
    ) -> Result<(), ScriptError> {
        self.sender
            .try_send(WorkerMessage::Event(name.into(), event))
            .map_err(map_send_error)
    }

    /// Poll one pending host call without blocking the caller.
    pub fn try_recv_host_request(&self) -> Result<Option<ScriptHostRequest>, ScriptError> {
        let receiver = self
            .host_requests
            .lock()
            .map_err(|_| ScriptError::HostReceiverUnavailable)?;
        match receiver.try_recv() {
            Ok(request) => Ok(Some(request)),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => Ok(None),
        }
    }

    pub fn try_recv_callback_failure(&self) -> Result<Option<ScriptCallbackFailure>, ScriptError> {
        let receiver = self
            .callback_failures
            .lock()
            .map_err(|_| ScriptError::WorkerUnavailable)?;
        match receiver.try_recv() {
            Ok(failure) => Ok(Some(failure)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(ScriptError::WorkerUnavailable),
        }
    }

    /// Snapshot of the last successfully committed contributions.
    pub fn snapshot(&self) -> Result<ScriptContribution, ScriptError> {
        self.current
            .lock()
            .map(|current| current.clone())
            .map_err(|_| ScriptError::WorkerUnavailable)
    }
}

fn map_send_error<T>(error: TrySendError<T>) -> ScriptError {
    match error {
        TrySendError::Full(_) => ScriptError::QueueFull,
        TrySendError::Disconnected(_) => ScriptError::WorkerUnavailable,
    }
}

impl Drop for ScriptWorker {
    fn drop(&mut self) {
        // The worker loop owns one Arc in addition to the public handles.
        if Arc::strong_count(&self.current) == 2 {
            let _ = self.sender.send(WorkerMessage::Stop);
        }
    }
}

fn worker_loop(
    config_dir: PathBuf,
    receiver: Receiver<WorkerMessage>,
    current: Arc<Mutex<ScriptContribution>>,
    host_sender: SyncSender<ScriptHostRequest>,
    callback_failures_tx: SyncSender<ScriptCallbackFailure>,
) {
    let mut active: Option<ActiveScript> = None;
    loop {
        let timeout = active
            .as_ref()
            .and_then(|runtime| runtime.due_timers.iter().map(|(at, _)| *at).min())
            .map(|at| at.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::from_secs(3600));
        let message = match receiver.recv_timeout(timeout) {
            Ok(message) => message,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                fire_due_timers(&mut active);
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        match message {
            WorkerMessage::Reload(source, reply) => {
                let result =
                    evaluate_runtime(&config_dir, &source, &host_sender).and_then(|evaluated| {
                        let EvaluatedScript {
                            contribution,
                            lua,
                            active_callbacks,
                            host_deadline,
                        } = evaluated;
                        contribution.settings_content()?;
                        let due_timers = contribution
                            .timers
                            .iter()
                            .enumerate()
                            .map(|(index, timer)| {
                                (
                                    Instant::now() + Duration::from_secs_f64(timer.seconds),
                                    index,
                                )
                            })
                            .collect();
                        active = Some(ActiveScript {
                            lua,
                            contribution: contribution.clone(),
                            active_callbacks,
                            due_timers,
                            disabled_callbacks: Default::default(),
                            callback_failures: Default::default(),
                            host_deadline,
                            callback_failures_tx: callback_failures_tx.clone(),
                        });
                        Ok(contribution)
                    });
                if let Ok(ref contribution) = result {
                    if let Ok(mut state) = current.lock() {
                        *state = contribution.clone();
                    }
                }
                let _ = reply.send(result);
            }
            WorkerMessage::Invoke(callback_id, args, reply) => {
                let result = active
                    .as_mut()
                    .ok_or(ScriptError::WorkerUnavailable)
                    .and_then(|runtime| {
                        invoke_callback(
                            runtime,
                            &callback_id,
                            &serde_json::json!({"origin": "command"}),
                            &args,
                            ACTION_BUDGET,
                        )
                    });
                let _ = reply.send(result);
            }
            WorkerMessage::Event(name, event) => {
                if let Some(runtime) = active.as_mut() {
                    let ids = runtime
                        .contribution
                        .events
                        .iter()
                        .filter(|subscription| subscription.name == name)
                        .map(|subscription| subscription.callback_id.clone())
                        .collect::<Vec<_>>();
                    for callback_id in ids {
                        let _ = invoke_callback(
                            runtime,
                            &callback_id,
                            &serde_json::json!({"origin": "event", "type": name}),
                            &event,
                            EVENT_BUDGET,
                        );
                    }
                }
            }
            WorkerMessage::Stop => break,
        }
    }
}

fn invoke_callback(
    runtime: &mut ActiveScript,
    callback_id: &str,
    context: &JsonValue,
    args: &JsonValue,
    budget: Duration,
) -> Result<JsonValue, ScriptError> {
    if runtime.disabled_callbacks.contains(callback_id) {
        return Err(ScriptError::Evaluation(
            "callback is disabled until reload".into(),
        ));
    }
    if !runtime
        .active_callbacks
        .lock()
        .map_err(|_| ScriptError::WorkerUnavailable)?
        .contains(callback_id)
    {
        return Ok(JsonValue::Null);
    }
    let deadline = Instant::now() + budget;
    *runtime
        .host_deadline
        .lock()
        .map_err(|_| ScriptError::WorkerUnavailable)? = Some(deadline);
    // Replace the loader's interrupt callback with a bounded callback budget.
    runtime.lua.set_interrupt(move |_| {
        if Instant::now() >= deadline {
            Err(mlua::Error::runtime(
                "script callback exceeded its time budget",
            ))
        } else {
            Ok(VmState::Continue)
        }
    });
    let result = (|| {
        let callbacks: mlua::Table = runtime.lua.globals().get("__lab_callbacks")?;
        let callback: mlua::Function = callbacks.get(callback_id)?;
        let context = runtime.lua.to_value(context)?;
        let args = runtime.lua.to_value(args)?;
        let result: Value = callback.call((context, args))?;
        runtime
            .lua
            .from_value(result)
            .map_err(mlua::Error::external)
    })()
    .map_err(|error| ScriptError::Evaluation(error.to_string()));
    if let Ok(mut active_deadline) = runtime.host_deadline.lock() {
        *active_deadline = None;
    }
    if result.is_err() {
        let failures = runtime
            .callback_failures
            .entry(callback_id.to_owned())
            .or_default();
        *failures = failures.saturating_add(1);
        if *failures >= 3 {
            let first_disable = runtime.disabled_callbacks.insert(callback_id.to_owned());
            tracing::warn!(callback_id, "script callback disabled after three failures");
            if first_disable {
                let message = result
                    .as_ref()
                    .err()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "callback failed repeatedly".into());
                let _ = runtime
                    .callback_failures_tx
                    .try_send(ScriptCallbackFailure {
                        callback_id: callback_id.to_owned(),
                        message: message.chars().take(4096).collect(),
                    });
            }
        }
    }
    result
}

fn fire_due_timers(runtime: &mut Option<ActiveScript>) {
    let Some(runtime) = runtime.as_mut() else {
        return;
    };
    let now = Instant::now();
    let due = runtime
        .due_timers
        .iter()
        .filter(|(at, _)| *at <= now)
        .map(|(_, index)| *index)
        .collect::<Vec<_>>();
    runtime.due_timers.retain(|(at, _)| *at > now);
    for index in due {
        let Some(timer) = runtime.contribution.timers.get(index).cloned() else {
            continue;
        };
        let _ = invoke_callback(
            runtime,
            &timer.callback_id,
            &serde_json::json!({"origin": "timer"}),
            &JsonValue::Null,
            EVENT_BUDGET,
        );
        if timer.repeat
            && !runtime.disabled_callbacks.contains(&timer.callback_id)
            && runtime
                .active_callbacks
                .lock()
                .is_ok_and(|active| active.contains(&timer.callback_id))
        {
            runtime.due_timers.push((
                Instant::now() + Duration::from_secs_f64(timer.seconds),
                index,
            ));
        }
    }
}

fn register_callback(callbacks: &mlua::Table, callback: mlua::Function) -> mlua::Result<String> {
    let callback_id = format!(
        "callback-{}",
        NEXT_CALLBACK_ID.fetch_add(1, Ordering::Relaxed)
    );
    callbacks.set(callback_id.as_str(), callback)?;
    Ok(callback_id)
}

fn callback_handle(
    lua: &Lua,
    active_callbacks: Arc<Mutex<std::collections::BTreeSet<String>>>,
    callback_id: String,
) -> mlua::Result<mlua::Table> {
    let handle = lua.create_table()?;
    handle.set(
        "cancel",
        lua.create_function(move |_, ()| {
            active_callbacks
                .lock()
                .map_err(|_| mlua::Error::runtime("script callback lock poisoned"))?
                .remove(&callback_id);
            Ok(())
        })?,
    )?;
    Ok(handle)
}

#[cfg(test)]
fn evaluate(config_dir: &Path, source: &str) -> Result<ScriptContribution, ScriptError> {
    evaluate_runtime_for_test(config_dir, source).map(|evaluated| evaluated.contribution)
}

#[cfg(test)]
fn evaluate_runtime_for_test(
    config_dir: &Path,
    source: &str,
) -> Result<EvaluatedScript, ScriptError> {
    let (host_sender, _host_receiver) = mpsc::sync_channel(HOST_CALL_QUEUE_CAPACITY);
    evaluate_runtime(config_dir, source, &host_sender)
}

fn evaluate_runtime(
    config_dir: &Path,
    source: &str,
    host_sender: &SyncSender<ScriptHostRequest>,
) -> Result<EvaluatedScript, ScriptError> {
    let lua = Lua::new_with(StdLib::ALL_SAFE, Default::default())
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lua.sandbox(true)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lua.set_memory_limit(LUA_MEMORY_LIMIT)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;

    let deadline = Arc::new(Mutex::new(Instant::now() + LOAD_BUDGET));
    let interrupt_deadline = Arc::clone(&deadline);
    lua.set_interrupt(move |_| {
        let expired = interrupt_deadline
            .lock()
            .map(|deadline| Instant::now() >= *deadline)
            .unwrap_or(true);
        if expired {
            Err(mlua::Error::runtime("script load exceeded its time budget"))
        } else {
            Ok(VmState::Continue)
        }
    });

    let contribution = Arc::new(Mutex::new(ScriptContribution::default()));
    let active_callbacks = Arc::new(Mutex::new(std::collections::BTreeSet::new()));
    let callback_table = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lua.globals()
        .set("__lab_callbacks", callback_table.clone())
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let lab = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let host_deadline: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    lab_api::install(
        &lua,
        &lab,
        host_sender,
        &host_deadline,
        &contribution,
        &callback_table,
        &active_callbacks,
    )?;
    lua.globals()
        .set("lab", lab)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    install_confined_require(&lua, config_dir)?;
    *deadline
        .lock()
        .map_err(|_| ScriptError::WorkerUnavailable)? = Instant::now() + LOAD_BUDGET;
    lua.load(source)
        .set_name("init.lua")
        .exec()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let contribution = contribution
        .lock()
        .map(|contribution| contribution.clone())
        .map_err(|_| ScriptError::WorkerUnavailable)?;
    Ok(EvaluatedScript {
        contribution,
        lua,
        active_callbacks,
        host_deadline,
    })
}

#[cfg(test)]
mod tests;

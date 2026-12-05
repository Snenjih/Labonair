// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Isolated user scripting runtime. Product integrations are registered by
//! their owners and are deliberately absent from this core crate.

use mlua::{Lua, LuaSerdeExt, StdLib, Value, VmState};
use serde_json::Value as JsonValue;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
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
const HOST_CALL_RETURN_RESERVE: Duration = Duration::from_millis(25);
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
    state: Arc<AtomicU8>,
    reply: SyncSender<Result<JsonValue, String>>,
}

impl ScriptHostRequest {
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
                        return Err("script host-call result exceeds 64 KiB".into());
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
    let invoke_deadline = Arc::clone(&host_deadline);
    let invoke_sender = host_sender.clone();
    let exec_deadline = Arc::clone(&host_deadline);
    let exec_sender = host_sender.clone();
    lab.set(
        "invoke",
        lua.create_function(
            move |lua, (command, args, target): (String, Option<Value>, Option<Value>)| {
                if command.trim().is_empty() || command.len() > 128 {
                    return Ok((
                        None,
                        Some("command name must be 1 to 128 characters".to_owned()),
                    ));
                }
                let args = match args {
                    Some(value) => lua.from_value(value)?,
                    None => JsonValue::Object(Default::default()),
                };
                if !args.is_object() {
                    return Ok((None, Some("command arguments must be a table".to_owned())));
                }
                let target = match target {
                    Some(value) => lua.from_value(value)?,
                    None => JsonValue::Object(Default::default()),
                };
                if !target.is_object() {
                    return Ok((None, Some("command target must be a table".to_owned())));
                }
                let params = serde_json::json!({
                    "command": command,
                    "args": args,
                    "target": target,
                });
                if serde_json::to_vec(&params)
                    .map_err(mlua::Error::external)?
                    .len()
                    > HOST_CALL_MAX_BYTES
                {
                    return Ok((None, Some("host-call arguments exceed 64 KiB".to_owned())));
                }
                let deadline = invoke_deadline
                    .lock()
                    .map_err(|_| mlua::Error::runtime("script host deadline lock poisoned"))?
                    .ok_or_else(|| {
                        mlua::Error::runtime("host calls are only available in callbacks")
                    })?;
                let remaining = deadline
                    .saturating_duration_since(Instant::now())
                    .saturating_sub(HOST_CALL_RETURN_RESERVE);
                if remaining.is_zero() {
                    return Ok((None, Some("script callback time budget expired".to_owned())));
                }
                let (reply, result) = mpsc::sync_channel(1);
                let state = Arc::new(AtomicU8::new(HOST_CALL_PENDING));
                let request = ScriptHostRequest {
                    id: NEXT_HOST_CALL_ID.fetch_add(1, Ordering::Relaxed),
                    origin: "lua".into(),
                    method: "command.invoke".into(),
                    params,
                    state: Arc::clone(&state),
                    reply,
                };
                match invoke_sender.try_send(request) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => {
                        return Ok((None, Some("script host-call queue is full".to_owned())))
                    }
                    Err(TrySendError::Disconnected(_)) => {
                        return Ok((None, Some("script host is unavailable".to_owned())))
                    }
                }
                match result.recv_timeout(remaining) {
                    Ok(Ok(value)) => Ok((Some(lua.to_value(&value)?), None)),
                    Ok(Err(error)) => Ok((None, Some(error))),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        cancel_host_call(&state);
                        Ok((None, Some("script host call timed out".to_owned())))
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        cancel_host_call(&state);
                        Ok((None, Some("script host call was cancelled".to_owned())))
                    }
                }
            },
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set(
        "exec",
        lua.create_function(move |lua, (argv, options): (Value, Option<Value>)| {
            let argv: JsonValue = lua.from_value(argv)?;
            let Some(argv) = argv.as_array() else {
                return Ok((None, Some("lab.exec expects an argv array".to_owned())));
            };
            if argv.is_empty()
                || argv.len() > 256
                || argv
                    .iter()
                    .any(|arg| arg.as_str().is_none_or(|value| value.len() > 32 * 1024))
            {
                return Ok((
                    None,
                    Some("argv must contain 1 to 256 strings, each at most 32 KiB".to_owned()),
                ));
            }
            let options: JsonValue = match options {
                Some(value) => lua.from_value(value)?,
                None => serde_json::json!({}),
            };
            let Some(options) = options.as_object() else {
                return Ok((None, Some("lab.exec options must be an object".to_owned())));
            };
            if options
                .keys()
                .any(|key| !["cwd", "timeout"].contains(&key.as_str()))
            {
                return Ok((
                    None,
                    Some("lab.exec options accept only cwd and timeout".to_owned()),
                ));
            }
            let timeout = match options.get("timeout") {
                None => 10.0,
                Some(value) => match value.as_f64() {
                    Some(timeout) => timeout,
                    None => {
                        return Ok((None, Some("lab.exec timeout must be a number".to_owned())))
                    }
                },
            };
            if !timeout.is_finite() || !(0.1..=25.0).contains(&timeout) {
                return Ok((
                    None,
                    Some("lab.exec timeout must be between 0.1 and 25 seconds".to_owned()),
                ));
            }
            let params = serde_json::json!({
                "argv": argv,
                "cwd": options.get("cwd").cloned().unwrap_or(JsonValue::Null),
                "timeout_ms": (timeout * 1000.0) as u64,
            });
            host_request("process.exec", params, &exec_sender, &exec_deadline, lua)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let pane_module = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let pane_list_sender = host_sender.clone();
    let pane_list_deadline = Arc::clone(&host_deadline);
    let pane_handle_sender = host_sender.clone();
    let pane_handle_deadline = Arc::clone(&host_deadline);
    pane_module
        .set(
            "list",
            lua.create_function(move |lua, ()| {
                let (value, error) = host_request(
                    "workspace.list",
                    serde_json::json!({"kind":"pane"}),
                    &pane_list_sender,
                    &pane_list_deadline,
                    lua,
                )?;
                let Some(value) = value else {
                    return Ok((Value::Nil, error));
                };
                let rows: Vec<JsonValue> = lua.from_value(value)?;
                let handles = lua.create_table()?;
                for (index, row) in rows.iter().enumerate() {
                    handles.set(
                        index + 1,
                        create_pane_handle(lua, row, &pane_handle_sender, &pane_handle_deadline)?,
                    )?;
                }
                Ok((Value::Table(handles), None))
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let pane_current_sender = host_sender.clone();
    let pane_current_deadline = Arc::clone(&host_deadline);
    let current_handle_sender = host_sender.clone();
    let current_handle_deadline = Arc::clone(&host_deadline);
    pane_module
        .set(
            "current",
            lua.create_function(move |lua, ()| {
                let (value, error) = host_request(
                    "workspace.list",
                    serde_json::json!({"kind":"pane"}),
                    &pane_current_sender,
                    &pane_current_deadline,
                    lua,
                )?;
                let Some(value) = value else {
                    return Ok((Value::Nil, error));
                };
                let rows: Vec<JsonValue> = lua.from_value(value)?;
                let row = rows.iter().find(|row| row["focused"] == true);
                match row {
                    Some(row) => Ok((
                        Value::Table(create_pane_handle(
                            lua,
                            row,
                            &current_handle_sender,
                            &current_handle_deadline,
                        )?),
                        None,
                    )),
                    None => Ok((Value::Nil, Some("there is no focused pane".into()))),
                }
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("pane", pane_module)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let notify_sender = host_sender.clone();
    let notify_deadline = Arc::clone(&host_deadline);
    lab.set(
        "notify",
        lua.create_function(move |lua, value: Value| {
            let args: JsonValue = lua.from_value(value)?;
            let Some(object) = args.as_object() else {
                return Ok((None, Some("lab.notify expects an object".into())));
            };
            if object
                .keys()
                .any(|key| !["title", "body", "level"].contains(&key.as_str()))
            {
                return Ok((
                    None,
                    Some("lab.notify accepts only title, body, and level".into()),
                ));
            }
            command_request(
                lua,
                &notify_sender,
                &notify_deadline,
                "notification::Push",
                args,
                JsonValue::Object(Default::default()),
            )
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let tab_module = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let tab_list_sender = host_sender.clone();
    let tab_list_deadline = Arc::clone(&host_deadline);
    let tab_handle_sender = host_sender.clone();
    let tab_handle_deadline = Arc::clone(&host_deadline);
    tab_module
        .set(
            "list",
            lua.create_function(move |lua, ()| {
                let (value, error) = host_request(
                    "workspace.list",
                    serde_json::json!({"kind":"tab"}),
                    &tab_list_sender,
                    &tab_list_deadline,
                    lua,
                )?;
                let Some(value) = value else {
                    return Ok((Value::Nil, error));
                };
                let rows: Vec<JsonValue> = lua.from_value(value)?;
                let handles = lua.create_table()?;
                for (index, row) in rows.iter().enumerate() {
                    handles.set(
                        index + 1,
                        create_tab_handle(lua, row, &tab_handle_sender, &tab_handle_deadline)?,
                    )?;
                }
                Ok((Value::Table(handles), None))
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let new_tab_sender = host_sender.clone();
    let new_tab_deadline = Arc::clone(&host_deadline);
    tab_module
        .set(
            "new",
            lua.create_function(move |lua, options: Option<Value>| {
                let options: JsonValue = match options {
                    Some(options) => lua.from_value(options)?,
                    None => serde_json::json!({}),
                };
                if !options.is_object()
                    || options.as_object().is_some_and(|object| {
                        object
                            .keys()
                            .any(|key| !["cwd", "argv", "label"].contains(&key.as_str()))
                    })
                {
                    return Ok((None, Some("tab.new options are invalid".into())));
                }
                command_request(
                    lua,
                    &new_tab_sender,
                    &new_tab_deadline,
                    "tab::NewTerminal",
                    options,
                    JsonValue::Object(Default::default()),
                )
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("tab", tab_module)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    {
        let (name, kind) = ("space", "space");
        let module = lua
            .create_table()
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
        let list_sender = host_sender.clone();
        let list_deadline = Arc::clone(&host_deadline);
        module
            .set(
                "list",
                lua.create_function(move |lua, ()| {
                    host_request(
                        "workspace.list",
                        serde_json::json!({"kind":kind}),
                        &list_sender,
                        &list_deadline,
                        lua,
                    )
                })
                .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
            )
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
        lab.set(name, module)
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    }
    let action_contributions = Arc::clone(&contribution);
    let action_callbacks = callback_table.clone();
    let action_active = Arc::clone(&active_callbacks);
    lab.set(
        "action",
        lua.create_function(move |lua, definition: Value| {
            let Value::Table(definition) = definition else {
                return Err(mlua::Error::runtime("lab.action expects a table"));
            };
            let name: String = definition.get("name")?;
            let title: String = definition
                .get("title")
                .or_else(|_| definition.get("name"))?;
            let run: mlua::Function = definition.get("run")?;
            if !name.starts_with("user::") || name.len() <= "user::".len() {
                return Err(mlua::Error::runtime(
                    "lab.action name must use the user:: namespace",
                ));
            }
            let description = definition
                .get::<Option<String>>("description")?
                .unwrap_or_default();
            let category = definition
                .get::<Option<String>>("category")?
                .unwrap_or_else(|| "User".into());
            let keywords = definition
                .get::<Option<Vec<String>>>("keywords")?
                .unwrap_or_default();
            let contexts = definition
                .get::<Option<Vec<String>>>("contexts")?
                .unwrap_or_default();
            let args = match definition.get::<Option<Value>>("args")? {
                Some(value) => lua.from_value(value)?,
                None => JsonValue::Null,
            };
            if !args.is_null() && !args.is_object() {
                return Err(mlua::Error::runtime("lab.action args must be an object"));
            }
            let callback_id = register_callback(&action_callbacks, run)?;
            action_active
                .lock()
                .map_err(|_| mlua::Error::runtime("script callback lock poisoned"))?
                .insert(callback_id.clone());
            let action = ScriptAction {
                name: name.clone(),
                title,
                description,
                category,
                keywords,
                args,
                contexts,
                callback_id,
            };
            let mut contributions = action_contributions
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?;
            if contributions
                .actions
                .iter()
                .any(|existing| existing.name == name)
            {
                return Err(mlua::Error::runtime(format!(
                    "duplicate script action `{name}`"
                )));
            }
            contributions.actions.push(action);
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;

    let event_contributions = Arc::clone(&contribution);
    let event_callbacks = callback_table.clone();
    let event_active = Arc::clone(&active_callbacks);
    lab.set(
        "on",
        lua.create_function(move |lua, (name, callback): (String, mlua::Function)| {
            if name.trim().is_empty() {
                return Err(mlua::Error::runtime("lab.on requires an event name"));
            }
            if !labonair_automation_core::catalog()
                .iter()
                .any(|descriptor| descriptor.name == name)
            {
                return Err(mlua::Error::runtime(format!(
                    "unknown automation event `{name}`"
                )));
            }
            let callback_id = register_callback(&event_callbacks, callback)?;
            event_active
                .lock()
                .map_err(|_| mlua::Error::runtime("script callback lock poisoned"))?
                .insert(callback_id.clone());
            event_contributions
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                .events
                .push(ScriptEvent {
                    name,
                    callback_id: callback_id.clone(),
                });
            callback_handle(lua, event_active.clone(), callback_id)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;

    for (name, repeat) in [("after", false), ("every", true)] {
        let timer_contributions = Arc::clone(&contribution);
        let timer_callbacks = callback_table.clone();
        let timer_active = Arc::clone(&active_callbacks);
        lab.set(
            name,
            lua.create_function(move |lua, (seconds, callback): (f64, mlua::Function)| {
                if !seconds.is_finite() || !(0.1..=86_400.0).contains(&seconds) {
                    return Err(mlua::Error::runtime(
                        "timer interval must be between 0.1 and 86400 seconds",
                    ));
                }
                let callback_id = register_callback(&timer_callbacks, callback)?;
                timer_active
                    .lock()
                    .map_err(|_| mlua::Error::runtime("script callback lock poisoned"))?
                    .insert(callback_id.clone());
                timer_contributions
                    .lock()
                    .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                    .timers
                    .push(ScriptTimer {
                        seconds,
                        repeat,
                        callback_id: callback_id.clone(),
                    });
                callback_handle(lua, timer_active.clone(), callback_id)
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    }
    lab.set("version", SCRIPT_API_VERSION)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set(
        "platform",
        if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else {
            "unknown"
        },
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set(
        "has",
        lua.create_function(|_, name: String| {
            Ok(matches!(
                name.as_str(),
                "settings"
                    | "keymap"
                    | "require"
                    | "actions"
                    | "events"
                    | "timers"
                    | "invoke"
                    | "exec"
                    | "fs"
                    | "pane"
                    | "tab"
                    | "space"
                    | "notify"
            ))
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let json = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    json.set(
        "encode",
        lua.create_function(|lua, (value, options): (Value, Option<Value>)| {
            let value: JsonValue = lua.from_value(value)?;
            let pretty = options
                .and_then(|options| match options {
                    Value::Table(options) => options.get::<bool>("indent").ok(),
                    _ => None,
                })
                .unwrap_or(false);
            if pretty {
                serde_json::to_string_pretty(&value).map_err(mlua::Error::external)
            } else {
                serde_json::to_string(&value).map_err(mlua::Error::external)
            }
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    json.set(
        "decode",
        lua.create_function(|lua, input: String| {
            let value: JsonValue = serde_json::from_str(&input).map_err(mlua::Error::external)?;
            lua.to_value(&value)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("json", json)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let fs = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    fs.set(
        "read",
        lua.create_function(|_, path: String| {
            let path = resolve_script_path(&path)?;
            let metadata = std::fs::metadata(&path).map_err(mlua::Error::external)?;
            if !metadata.is_file() {
                return Err(mlua::Error::runtime("lab.fs.read requires a regular file"));
            }
            if metadata.len() > SCRIPT_FS_MAX_BYTES as u64 {
                return Err(mlua::Error::runtime("file exceeds 1 MiB read limit"));
            }
            let bytes = std::fs::read(path).map_err(mlua::Error::external)?;
            String::from_utf8(bytes).map_err(mlua::Error::external)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    fs.set(
        "write",
        lua.create_function(|_, (path, text): (String, String)| {
            if text.len() > SCRIPT_FS_MAX_BYTES {
                return Err(mlua::Error::runtime("file exceeds 1 MiB write limit"));
            }
            let path = resolve_script_path(&path)?;
            std::fs::write(path, text).map_err(mlua::Error::external)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    fs.set(
        "exists",
        lua.create_function(|_, path: String| {
            let path = resolve_script_path(&path)?;
            Ok(path.exists())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    fs.set(
        "list",
        lua.create_function(|lua, path: String| {
            let path = resolve_script_path(&path)?;
            let mut entries = std::fs::read_dir(path)
                .map_err(mlua::Error::external)?
                .take(SCRIPT_FS_MAX_ENTRIES + 1)
                .map(|entry| {
                    let entry = entry.map_err(mlua::Error::external)?;
                    Ok(serde_json::json!({
                        "name": entry.file_name().to_string_lossy(),
                        "directory": entry.file_type().map_err(mlua::Error::external)?.is_dir(),
                    }))
                })
                .collect::<Result<Vec<_>, mlua::Error>>()?;
            if entries.len() > SCRIPT_FS_MAX_ENTRIES {
                return Err(mlua::Error::runtime("directory exceeds 1000 entry limit"));
            }
            entries.sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));
            lua.to_value(&entries)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("fs", fs)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let log = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    log.set(
        "info",
        lua.create_function(|_, message: String| {
            tracing::info!(target: "labonair::user_script", "{message}");
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    log.set(
        "warn",
        lua.create_function(|_, message: String| {
            tracing::warn!(target: "labonair::user_script", "{message}");
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    log.set(
        "error",
        lua.create_function(|_, message: String| {
            tracing::error!(target: "labonair::user_script", "{message}");
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("log", log)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let settings = Arc::clone(&contribution);
    lab.set(
        "set",
        lua.create_function(move |lua, (path, value): (String, Value)| {
            let value: JsonValue = lua.from_value(value)?;
            let line = lua.inspect_stack(1, |frame| frame.current_line()).flatten();
            let mut settings = settings
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?;
            if let Some(line) = line {
                settings.setting_lines.insert(path.clone(), line);
            }
            settings.settings.insert(path, value);
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let staged_settings = Arc::clone(&contribution);
    lab.set(
        "get",
        lua.create_function(move |lua, path: String| {
            let value = staged_settings
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                .settings
                .get(&path)
                .cloned();
            match value {
                Some(value) => lua.to_value(&value),
                None => Ok(Value::Nil),
            }
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let bindings = Arc::clone(&contribution);
    lab.set(
        "bind",
        lua.create_function(
            move |lua, (key, command, args): (String, String, Option<Value>)| {
                if key.trim().is_empty() || command.trim().is_empty() {
                    return Err(mlua::Error::runtime(
                        "lab.bind requires a non-empty key and command",
                    ));
                }
                let args = match args {
                    Some(value) => lua.from_value(value)?,
                    None => JsonValue::Null,
                };
                if !args.is_null() && !args.is_object() {
                    return Err(mlua::Error::runtime(
                        "lab.bind arguments must be a table/object",
                    ));
                }
                let line = lua.inspect_stack(1, |frame| frame.current_line()).flatten();
                let value =
                    serde_json::json!({"key": key, "command": command, "args": args, "line": line});
                bindings
                    .lock()
                    .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                    .bindings
                    .push(value);
                Ok(())
            },
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let unbindings = Arc::clone(&contribution);
    lab.set(
        "unbind",
        lua.create_function(move |lua, key: String| {
            if key.trim().is_empty() {
                return Err(mlua::Error::runtime("key binding cannot be empty"));
            }
            let line = lua.inspect_stack(1, |frame| frame.current_line()).flatten();
            unbindings
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                .bindings
                .push(serde_json::json!({"key": key, "command": null, "line": line}));
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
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

fn call_pane_command(
    lua: &Lua,
    sender: &SyncSender<ScriptHostRequest>,
    deadline: &Arc<Mutex<Option<Instant>>>,
    pane: &str,
    command: &str,
    args: JsonValue,
) -> mlua::Result<(Option<Value>, Option<String>)> {
    command_request(
        lua,
        sender,
        deadline,
        command,
        args,
        serde_json::json!({"pane": pane}),
    )
}

fn command_request(
    lua: &Lua,
    sender: &SyncSender<ScriptHostRequest>,
    deadline: &Arc<Mutex<Option<Instant>>>,
    command: &str,
    args: JsonValue,
    target: JsonValue,
) -> mlua::Result<(Option<Value>, Option<String>)> {
    host_request(
        "command.invoke",
        serde_json::json!({"command": command, "args": args, "target": target}),
        sender,
        deadline,
        lua,
    )
}

fn create_pane_handle(
    lua: &Lua,
    row: &JsonValue,
    sender: &SyncSender<ScriptHostRequest>,
    deadline: &Arc<Mutex<Option<Instant>>>,
) -> mlua::Result<mlua::Table> {
    let pane = row
        .get("id")
        .and_then(JsonValue::as_str)
        .filter(|id| id.starts_with("pane:") && id.len() <= 256)
        .ok_or_else(|| mlua::Error::runtime("workspace returned an invalid pane id"))?
        .to_owned();
    let Value::Table(handle) = lua.to_value(row)? else {
        return Err(mlua::Error::runtime(
            "workspace pane metadata is not an object",
        ));
    };

    for (name, command) in [("focus", "pane::Focus"), ("close", "pane::Close")] {
        let command_sender = sender.clone();
        let command_deadline = Arc::clone(deadline);
        let pane = pane.clone();
        handle.set(
            name,
            lua.create_function(move |lua, _this: Value| {
                call_pane_command(
                    lua,
                    &command_sender,
                    &command_deadline,
                    &pane,
                    command,
                    JsonValue::Object(Default::default()),
                )
            })?,
        )?;
    }

    let zoom_sender = sender.clone();
    let zoom_deadline = Arc::clone(deadline);
    let pane_id = pane.clone();
    handle.set(
        "zoom",
        lua.create_function(move |lua, (_this, on): (Value, Option<bool>)| {
            let args = on
                .map(|on| serde_json::json!({"on": on}))
                .unwrap_or_else(|| serde_json::json!({}));
            call_pane_command(
                lua,
                &zoom_sender,
                &zoom_deadline,
                &pane_id,
                "pane::Zoom",
                args,
            )
        })?,
    )?;

    let send_sender = sender.clone();
    let send_deadline = Arc::clone(deadline);
    let pane_id = pane.clone();
    handle.set(
        "send",
        lua.create_function(move |lua, (_this, text): (Value, String)| {
            if text.len() > HOST_CALL_MAX_BYTES {
                return Ok((None, Some("terminal input exceeds 64 KiB".into())));
            }
            call_pane_command(
                lua,
                &send_sender,
                &send_deadline,
                &pane_id,
                "pane::SendText",
                serde_json::json!({"text": text}),
            )
        })?,
    )?;

    let key_sender = sender.clone();
    let key_deadline = Arc::clone(deadline);
    let pane_id = pane.clone();
    handle.set(
        "send_key",
        lua.create_function(move |lua, (_this, key): (Value, String)| {
            if key.is_empty() || key.len() > 128 {
                return Ok((
                    None,
                    Some("terminal key must be 1 to 128 characters".into()),
                ));
            }
            call_pane_command(
                lua,
                &key_sender,
                &key_deadline,
                &pane_id,
                "pane::SendKey",
                serde_json::json!({"key": key}),
            )
        })?,
    )?;

    let capture_sender = sender.clone();
    let capture_deadline = Arc::clone(deadline);
    let pane_id = pane;
    handle.set(
        "capture",
        lua.create_function(move |lua, (_this, lines): (Value, Option<u64>)| {
            let mut args = serde_json::Map::new();
            if let Some(lines) = lines {
                args.insert("lines".into(), serde_json::json!(lines));
            }
            call_pane_command(
                lua,
                &capture_sender,
                &capture_deadline,
                &pane_id,
                "pane::Capture",
                JsonValue::Object(args),
            )
        })?,
    )?;
    Ok(handle)
}

fn create_tab_handle(
    lua: &Lua,
    row: &JsonValue,
    sender: &SyncSender<ScriptHostRequest>,
    deadline: &Arc<Mutex<Option<Instant>>>,
) -> mlua::Result<mlua::Table> {
    let tab = row
        .get("id")
        .and_then(JsonValue::as_str)
        .filter(|id| id.starts_with("tab:") && id.len() <= 256)
        .ok_or_else(|| mlua::Error::runtime("workspace returned an invalid tab id"))?
        .to_owned();
    let Value::Table(handle) = lua.to_value(row)? else {
        return Err(mlua::Error::runtime(
            "workspace tab metadata is not an object",
        ));
    };
    for (name, command) in [("focus", "tab::Focus"), ("close", "tab::Close")] {
        let command_sender = sender.clone();
        let command_deadline = Arc::clone(deadline);
        let tab = tab.clone();
        handle.set(
            name,
            lua.create_function(move |lua, _this: Value| {
                command_request(
                    lua,
                    &command_sender,
                    &command_deadline,
                    command,
                    JsonValue::Object(Default::default()),
                    serde_json::json!({"tab": tab}),
                )
            })?,
        )?;
    }
    let rename_sender = sender.clone();
    let rename_deadline = Arc::clone(deadline);
    handle.set(
        "rename",
        lua.create_function(move |lua, (_this, label): (Value, String)| {
            if label.len() > 256 {
                return Ok((None, Some("tab label exceeds 256 characters".into())));
            }
            command_request(
                lua,
                &rename_sender,
                &rename_deadline,
                "tab::Rename",
                serde_json::json!({"label": label}),
                serde_json::json!({"tab": tab}),
            )
        })?,
    )?;
    Ok(handle)
}

fn cancel_host_call(state: &AtomicU8) {
    loop {
        let current = state.load(Ordering::Acquire);
        if matches!(current, HOST_CALL_CANCELLED | HOST_CALL_COMPLETE) {
            return;
        }
        if state
            .compare_exchange(
                current,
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

fn host_request(
    method: &str,
    params: JsonValue,
    sender: &SyncSender<ScriptHostRequest>,
    callback_deadline: &Arc<Mutex<Option<Instant>>>,
    lua: &Lua,
) -> mlua::Result<(Option<Value>, Option<String>)> {
    if serde_json::to_vec(&params)
        .map_err(mlua::Error::external)?
        .len()
        > HOST_CALL_MAX_BYTES
    {
        return Ok((None, Some("host-call arguments exceed 64 KiB".into())));
    }
    let deadline = callback_deadline
        .lock()
        .map_err(|_| mlua::Error::runtime("script host deadline lock poisoned"))?
        .ok_or_else(|| mlua::Error::runtime("host calls are only available in callbacks"))?;
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .saturating_sub(HOST_CALL_RETURN_RESERVE);
    if remaining.is_zero() {
        return Ok((None, Some("script callback time budget expired".into())));
    }
    let (reply, result) = mpsc::sync_channel(1);
    let state = Arc::new(AtomicU8::new(HOST_CALL_PENDING));
    let request = ScriptHostRequest {
        id: NEXT_HOST_CALL_ID.fetch_add(1, Ordering::Relaxed),
        origin: "lua".into(),
        method: method.into(),
        params,
        state: Arc::clone(&state),
        reply,
    };
    match sender.try_send(request) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            return Ok((None, Some("script host-call queue is full".into())))
        }
        Err(TrySendError::Disconnected(_)) => {
            return Ok((None, Some("script host is unavailable".into())))
        }
    }
    match result.recv_timeout(remaining) {
        Ok(Ok(value)) => Ok((Some(lua.to_value(&value)?), None)),
        Ok(Err(error)) => Ok((None, Some(error))),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            cancel_host_call(&state);
            Ok((None, Some("script host call timed out".into())))
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            cancel_host_call(&state);
            Ok((None, Some("script host call was cancelled".into())))
        }
    }
}

fn resolve_script_path(path: &str) -> Result<PathBuf, mlua::Error> {
    if path.is_empty() || path.len() > 4096 {
        return Err(mlua::Error::runtime("script path must be 1 to 4096 bytes"));
    }
    let path = PathBuf::from(path);
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map_err(mlua::Error::external)?
            .join(path)
    };
    if path.exists() {
        return path.canonicalize().map_err(mlua::Error::external);
    }
    let parent = path
        .parent()
        .ok_or_else(|| mlua::Error::runtime("script path has no parent directory"))?
        .canonicalize()
        .map_err(mlua::Error::external)?;
    let name = path
        .file_name()
        .ok_or_else(|| mlua::Error::runtime("script path has no file name"))?;
    Ok(parent.join(name))
}

fn install_confined_require(lua: &Lua, config_dir: &Path) -> Result<(), ScriptError> {
    let root = config_dir.canonicalize().map_err(|error| {
        ScriptError::Evaluation(format!("could not resolve config directory: {error}"))
    })?;
    let cache = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lua.globals()
        .set("__lab_require_cache", cache)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let require = lua
        .create_function(move |lua, module: String| {
            let cache: mlua::Table = lua.globals().get("__lab_require_cache")?;
            if let Some(value) = cache.get::<Option<Value>>(module.as_str())? {
                return Ok(value);
            }
            let path = resolve_module_path(&root, &module).map_err(|_| {
                mlua::Error::runtime(format!("module outside config directory: {module}"))
            })?;
            let source = std::fs::read_to_string(&path).map_err(mlua::Error::external)?;
            let value = lua
                .load(&source)
                .set_name(path.to_string_lossy())
                .eval::<Value>()?;
            cache.set(module, value.clone())?;
            Ok(value)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lua.globals()
        .set("require", require)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))
}

pub fn resolve_module_path(root: &Path, module: &str) -> Result<PathBuf, ScriptError> {
    let relative = PathBuf::from(module.replace('.', "/"));
    if relative.is_absolute()
        || relative.components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(ScriptError::ModuleOutsideConfig(module.into()));
    }
    let mut candidates = vec![root.join("lua").join(&relative), root.join(&relative)];
    for candidate in &mut candidates {
        candidate.set_extension("luau");
        if let Ok(path) = candidate.canonicalize() {
            if path.starts_with(root) && path.is_file() {
                return Ok(path);
            }
        }
        candidate.set_extension("lua");
        if let Ok(path) = candidate.canonicalize() {
            if path.starts_with(root) && path.is_file() {
                return Ok(path);
            }
        }
    }
    Err(ScriptError::ModuleOutsideConfig(module.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("labonair-lua-{}-{sequence}", std::process::id()));
        std::fs::create_dir_all(path.join("lua")).expect("create temp config");
        // `resolve_module_path` takes a resolved root; macOS temp dirs sit
        // behind a symlink.
        path.canonicalize().expect("resolve temp config")
    }

    #[test]
    fn loads_typed_contributions_and_keeps_failed_reload_transactional() {
        let root = temp_config();
        let worker = ScriptWorker::spawn(root.clone()).expect("start worker");
        drop(worker.clone());
        let first = worker
            .reload("lab.set('terminal.terminalFontSize', 15); lab.bind('ctrl-b c', 'tab::NewTerminal')".into())
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load result")
            .expect("successful load");
        assert_eq!(
            first.settings["terminal.terminalFontSize"],
            serde_json::json!(15)
        );
        assert_eq!(first.bindings.len(), 1);
        let content = first
            .settings_content()
            .expect("typed settings contribution");
        assert_eq!(content.terminal.terminal_font_size, Some(15));
        let failure = worker
            .reload("lab.set('general.restoreWindowState', false); error('broken reload')".into())
            .expect("queue reload")
            .recv_timeout(Duration::from_secs(5))
            .expect("reload result");
        assert!(failure.is_err());
        assert_eq!(worker.snapshot().expect("snapshot after failure"), first);
        let invalid_settings = worker
            .reload("lab.set('terminal.terminalFontSize', 'large')".into())
            .expect("queue invalid settings")
            .recv_timeout(Duration::from_secs(5))
            .expect("invalid setting is skipped");
        let invalid_settings = invalid_settings.expect("load continues after invalid setting");
        assert_eq!(
            invalid_settings
                .settings_content()
                .expect("typed setting is skipped")
                .terminal
                .terminal_font_size,
            None
        );
        std::fs::remove_dir_all(root).expect("remove temp config");
    }

    #[test]
    fn staged_setting_get_and_script_unbind_are_available() {
        let root = temp_config();
        let contribution = evaluate(
            &root,
            "assert(type(lab.version) == 'string'); assert(type(lab.platform) == 'string'); assert(lab.has('settings')); assert(not lab.has('statusbar')); local encoded = lab.json.encode({answer = 42}, {indent = true}); assert(string.find(encoded, '\\n') ~= nil); local value = lab.json.decode(encoded); assert(value.answer == 42); lab.set('terminal.terminalFontSize', 15); assert(lab.get('terminal.terminalFontSize') == 15); assert(lab.get('terminal.unknown') == nil); lab.unbind('ctrl-d')",
        )
        .expect("evaluate API calls");
        assert_eq!(contribution.settings["terminal.terminalFontSize"], 15);
        assert_eq!(contribution.setting_lines["terminal.terminalFontSize"], 1);
        assert_eq!(
            contribution.bindings,
            vec![serde_json::json!({"key":"ctrl-d","command":null,"line":1})]
        );
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn action_callbacks_stay_in_the_worker_and_return_json_results() {
        let root = temp_config();
        let worker = ScriptWorker::spawn(root.clone()).expect("worker");
        let contribution = worker
            .reload(
                "lab.action{name='user::Answer', title='Answer', run=function(ctx, args) return {answer=args.value + 1} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
        let action = contribution.actions.first().expect("action metadata");
        assert_eq!(action.name, "user::Answer");
        let result = worker
            .invoke(action.callback_id.clone(), serde_json::json!({"value": 41}))
            .expect("queue callback")
            .recv_timeout(Duration::from_secs(5))
            .expect("callback response")
            .expect("callback succeeds");
        assert_eq!(result, serde_json::json!({"answer": 42}));
        drop(worker);
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn lab_invoke_uses_a_bounded_host_request_and_returns_its_result() {
        let root = temp_config();
        let worker = ScriptWorker::spawn(root.clone()).expect("worker");
        let contribution = worker
            .reload(
                "lab.action{name='user::Call', run=function() local value, err = lab.invoke('tab::NewTerminal', {label='build'}, {pane='pane:1234'}); return {value=value, error=err} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
        assert!(!worker.snapshot().expect("snapshot").actions.is_empty());
        let callback = worker
            .invoke(contribution.actions[0].callback_id.clone(), JsonValue::Null)
            .expect("queue callback");
        let deadline = Instant::now() + Duration::from_secs(2);
        let request = loop {
            if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
                break request;
            }
            assert!(Instant::now() < deadline, "host request was not published");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(request.method, "command.invoke");
        assert_eq!(request.origin, "lua");
        assert_eq!(
            request.params,
            serde_json::json!({
                "command": "tab::NewTerminal",
                "args": {"label": "build"},
                "target": {"pane": "pane:1234"}
            })
        );
        assert!(request.try_begin());
        request.respond(Ok(serde_json::json!({"created": true})));
        let result = callback
            .recv_timeout(Duration::from_secs(2))
            .expect("callback response")
            .expect("callback succeeds");
        assert_eq!(result, serde_json::json!({"value": {"created": true}}));
        drop(worker);
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn script_notifications_dispatch_through_the_notifications_command_owner() {
        let root = temp_config();
        let worker = ScriptWorker::spawn(root.clone()).expect("worker");
        let contribution = worker
            .reload(
                "lab.action{name='user::Notify', run=function() local result, err = lab.notify{title='Done', body='Complete', level='info'}; return {result=result, error=err} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
        let callback = worker
            .invoke(contribution.actions[0].callback_id.clone(), JsonValue::Null)
            .expect("queue action");
        let deadline = Instant::now() + Duration::from_secs(2);
        let request = loop {
            if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
                break request;
            }
            assert!(Instant::now() < deadline, "notification request");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(
            request.params,
            serde_json::json!({
                "command":"notification::Push",
                "args":{"title":"Done","body":"Complete","level":"info"},
                "target":{}
            })
        );
        assert!(request.try_begin());
        request.respond(Ok(serde_json::json!({"shown":true})));
        let result = callback
            .recv_timeout(Duration::from_secs(2))
            .expect("action response")
            .expect("action succeeds");
        assert_eq!(result, serde_json::json!({"result":{"shown":true}}));
        drop(worker);
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn pane_handles_use_public_ids_and_owner_routed_commands() {
        let root = temp_config();
        let worker = ScriptWorker::spawn(root.clone()).expect("worker");
        let contribution = worker
            .reload(
                "lab.action{name='user::Pane', run=function() local pane, err = lab.pane.current(); if not pane then return {error=err} end; local result, send_err = pane:send('echo ready'); return {id=pane.id, sent=result, error=send_err} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
        let callback = worker
            .invoke(contribution.actions[0].callback_id.clone(), JsonValue::Null)
            .expect("queue action");
        let deadline = Instant::now() + Duration::from_secs(2);
        let list_request = loop {
            if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
                break request;
            }
            assert!(Instant::now() < deadline, "workspace list request");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(list_request.method, "workspace.list");
        assert_eq!(list_request.params, serde_json::json!({"kind":"pane"}));
        assert!(list_request.try_begin());
        list_request.respond(Ok(serde_json::json!([
            {"id":"pane:1234","focused":true,"kind":"local"}
        ])));

        let command_request = loop {
            if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
                break request;
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(command_request.method, "command.invoke");
        assert_eq!(
            command_request.params,
            serde_json::json!({
                "command":"pane::SendText",
                "args":{"text":"echo ready"},
                "target":{"pane":"pane:1234"}
            })
        );
        assert!(command_request.try_begin());
        command_request.respond(Ok(serde_json::json!({"sent":true})));
        let result = callback
            .recv_timeout(Duration::from_secs(2))
            .expect("action response")
            .expect("action succeeds");
        assert_eq!(
            result,
            serde_json::json!({"id":"pane:1234","sent":{"sent":true}})
        );
        drop(worker);
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn tab_handles_route_rename_with_stable_public_target() {
        let root = temp_config();
        let worker = ScriptWorker::spawn(root.clone()).expect("worker");
        let contribution = worker
            .reload(
                "lab.action{name='user::Tab', run=function() local tabs, err = lab.tab.list(); if not tabs then return {error=err} end; local result, rename_err = tabs[1]:rename('Build'); return {id=tabs[1].id, renamed=result, error=rename_err} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
        let callback = worker
            .invoke(contribution.actions[0].callback_id.clone(), JsonValue::Null)
            .expect("queue action");
        let deadline = Instant::now() + Duration::from_secs(2);
        let list_request = loop {
            if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
                break request;
            }
            assert!(Instant::now() < deadline, "tab list request");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(list_request.method, "workspace.list");
        assert!(list_request.try_begin());
        list_request.respond(Ok(serde_json::json!([
            {"id":"tab:5678","active":true,"label":"Terminal"}
        ])));
        let deadline = Instant::now() + Duration::from_secs(2);
        let rename_request = loop {
            if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
                break request;
            }
            assert!(Instant::now() < deadline, "tab rename request");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(
            rename_request.params,
            serde_json::json!({
                "command":"tab::Rename",
                "args":{"label":"Build"},
                "target":{"tab":"tab:5678"}
            })
        );
        assert!(rename_request.try_begin());
        rename_request.respond(Ok(serde_json::json!({"renamed":true})));
        let result = callback
            .recv_timeout(Duration::from_secs(2))
            .expect("action response")
            .expect("action succeeds");
        assert_eq!(
            result,
            serde_json::json!({"id":"tab:5678","renamed":{"renamed":true}})
        );
        drop(worker);
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn lab_invoke_cancels_a_host_request_when_the_callback_budget_expires() {
        let root = temp_config();
        let (host_sender, host_receiver) = mpsc::sync_channel(HOST_CALL_QUEUE_CAPACITY);
        let EvaluatedScript {
            contribution,
            lua,
            active_callbacks,
            host_deadline,
        } = evaluate_runtime(
            &root,
            "lab.action{name='user::Call', run=function() local value, err = lab.invoke('tab::NewTerminal', {}); return {value=value, error=err} end}",
            &host_sender,
        )
        .expect("load action");
        let action_id = contribution.actions[0].callback_id.clone();
        let (failure_tx, _failure_rx) = mpsc::sync_channel(4);
        let mut active = ActiveScript {
            lua,
            contribution,
            active_callbacks,
            due_timers: Vec::new(),
            disabled_callbacks: Default::default(),
            callback_failures: Default::default(),
            host_deadline,
            callback_failures_tx: failure_tx,
        };
        let result = invoke_callback(
            &mut active,
            &action_id,
            &JsonValue::Null,
            &JsonValue::Null,
            Duration::from_millis(100),
        )
        .expect("host timeout is returned to Lua");
        assert_eq!(
            result,
            serde_json::json!({"error": "script host call timed out"})
        );
        let request = host_receiver
            .try_recv()
            .expect("request was queued before timeout");
        assert!(request.is_cancelled());
        assert!(!request.try_begin());
        request.respond(Ok(serde_json::json!({"late": true})));
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn lab_exec_uses_argv_and_cancels_the_running_host_request_on_budget_timeout() {
        let root = temp_config();
        let (host_sender, host_receiver) = mpsc::sync_channel(HOST_CALL_QUEUE_CAPACITY);
        let EvaluatedScript {
            contribution,
            lua,
            active_callbacks,
            host_deadline,
        } = evaluate_runtime(
            &root,
            "lab.action{name='user::Exec', run=function() local result, err = lab.exec({'git', 'status', '--short'}, {cwd='/tmp', timeout=2}); return {result=result, error=err} end}",
            &host_sender,
        )
        .expect("load action");
        let callback_id = contribution.actions[0].callback_id.clone();
        let (failure_tx, _failure_rx) = mpsc::sync_channel(4);
        let mut active = ActiveScript {
            lua,
            contribution,
            active_callbacks,
            due_timers: Vec::new(),
            disabled_callbacks: Default::default(),
            callback_failures: Default::default(),
            host_deadline,
            callback_failures_tx: failure_tx,
        };
        let (request_sender, request_receiver) = mpsc::sync_channel(1);
        let host_worker = std::thread::spawn(move || {
            let request = host_receiver
                .recv_timeout(Duration::from_secs(2))
                .expect("exec host request");
            assert!(request.try_begin());
            request_sender
                .send(request)
                .expect("return request to test");
        });
        let result = invoke_callback(
            &mut active,
            &callback_id,
            &JsonValue::Null,
            &JsonValue::Null,
            Duration::from_millis(100),
        )
        .expect("callback budget result");
        host_worker.join().expect("host worker");
        let request = request_receiver
            .recv_timeout(Duration::from_secs(2))
            .expect("request retained");
        assert_eq!(request.method, "process.exec");
        assert_eq!(request.origin, "lua");
        assert_eq!(
            request.params,
            serde_json::json!({
                "argv":["git","status","--short"],
                "cwd":"/tmp",
                "timeout_ms":2000
            })
        );
        assert_eq!(result["error"], "script host call timed out");
        assert!(request.is_cancelled());
        drop(request);
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn failed_reload_keeps_the_last_callback_generation() {
        let root = temp_config();
        let worker = ScriptWorker::spawn(root.clone()).expect("worker");
        let initial = worker
            .reload(
                "lab.action{name='user::Stable', run=function() return {generation=1} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
        let bad = worker
            .reload("this is not valid lua !!!".into())
            .expect("queue bad reload")
            .recv_timeout(Duration::from_secs(5))
            .expect("reload response");
        assert!(bad.is_err());
        let result = worker
            .invoke(initial.actions[0].callback_id.clone(), JsonValue::Null)
            .expect("queue action")
            .recv_timeout(Duration::from_secs(5))
            .expect("action response")
            .expect("old callback remains callable");
        assert_eq!(result, serde_json::json!({"generation": 1}));
        drop(worker);
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn event_and_timer_callbacks_run_on_the_worker_thread() {
        let root = temp_config();
        let worker = ScriptWorker::spawn(root.clone()).expect("worker");
        let contribution = worker
            .reload(
                "local h = lab.on('terminal.bell', function(ctx, ev) hits = ev.data.value end); h:cancel(); lab.after(0.15, function() hits = (hits or 0) + 1 end); lab.action{name='user::ReadHits', run=function() return {hits=hits} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
        let action_id = contribution.actions[0].callback_id.clone();
        worker
            .publish_event("terminal.bell", serde_json::json!({"data":{"value": 10}}))
            .expect("queue event");
        std::thread::sleep(Duration::from_millis(250));
        let result = worker
            .invoke(action_id, JsonValue::Null)
            .expect("queue action")
            .recv_timeout(Duration::from_secs(5))
            .expect("action response")
            .expect("action succeeds");
        assert_eq!(result, serde_json::json!({"hits": 1}));
        drop(worker);
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn event_and_timer_contributions_keep_only_serializable_metadata() {
        let root = temp_config();
        let contribution = evaluate(
            &root,
            "lab.on('terminal.bell', function(ctx, ev) end); lab.after(0.1, function() end); lab.every(1, function() end)",
        )
        .expect("evaluate callback declarations");
        assert_eq!(contribution.events[0].name, "terminal.bell");
        assert_eq!(contribution.timers.len(), 2);
        assert!(!contribution.timers[0].repeat);
        assert!(contribution.timers[1].repeat);
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn unknown_events_and_invalid_timer_intervals_are_rejected() {
        let root = temp_config();
        assert!(evaluate(&root, "lab.on('future.event', function() end)").is_err());
        assert!(evaluate(&root, "lab.after(0, function() end)").is_err());
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn bounded_filesystem_api_reads_writes_and_lists_explicit_paths() {
        let root = temp_config();
        let file = root.join("script-data.txt");
        let source = format!(
            "lab.fs.write('{}', 'hello'); assert(lab.fs.exists('{}')); assert(lab.fs.read('{}') == 'hello'); local entries = lab.fs.list('{}'); assert(#entries >= 2)",
            file.display(), file.display(), file.display(), root.display()
        );
        evaluate(&root, &source).expect("filesystem API succeeds");
        assert_eq!(
            std::fs::read_to_string(&file).expect("read written file"),
            "hello"
        );
        assert!(evaluate(&root, &format!("lab.fs.read('{}')", root.display())).is_err());
        assert!(resolve_script_path("").is_err());
        assert!(resolve_script_path(&"x".repeat(4097)).is_err());
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn callbacks_are_interruptible_and_disabled_after_three_failures() {
        let root = temp_config();
        let EvaluatedScript {
            contribution,
            lua,
            active_callbacks,
            host_deadline,
        } = evaluate_runtime_for_test(
            &root,
            "lab.action{name='user::Fail', run=function() error('failed') end}",
        )
        .expect("load action");
        let action_id = contribution.actions[0].callback_id.clone();
        let (failure_tx, failure_rx) = mpsc::sync_channel(4);
        let mut active = ActiveScript {
            lua,
            contribution,
            active_callbacks,
            due_timers: Vec::new(),
            disabled_callbacks: Default::default(),
            callback_failures: Default::default(),
            host_deadline,
            callback_failures_tx: failure_tx,
        };
        for _ in 0..3 {
            assert!(invoke_callback(
                &mut active,
                &action_id,
                &JsonValue::Null,
                &JsonValue::Null,
                Duration::from_millis(50),
            )
            .is_err());
        }
        assert!(active.disabled_callbacks.contains(&action_id));
        let failure = failure_rx
            .try_recv()
            .expect("third failure is reported once");
        assert_eq!(failure.callback_id, action_id);
        assert!(failure.message.contains("failed"));

        let EvaluatedScript {
            contribution,
            lua,
            active_callbacks,
            host_deadline,
        } = evaluate_runtime_for_test(
            &root,
            "lab.action{name='user::Loop', run=function() while true do end end}",
        )
        .expect("load looping action");
        let loop_id = contribution.actions[0].callback_id.clone();
        let (loop_failure_tx, _loop_failure_rx) = mpsc::sync_channel(4);
        let mut looping = ActiveScript {
            lua,
            contribution,
            active_callbacks,
            due_timers: Vec::new(),
            disabled_callbacks: Default::default(),
            callback_failures: Default::default(),
            host_deadline,
            callback_failures_tx: loop_failure_tx,
        };
        let started = Instant::now();
        assert!(invoke_callback(
            &mut looping,
            &loop_id,
            &JsonValue::Null,
            &JsonValue::Null,
            Duration::from_millis(20),
        )
        .is_err());
        assert!(started.elapsed() < Duration::from_secs(2));
        std::fs::remove_dir_all(root).expect("remove config dir");
    }

    #[test]
    fn invalid_typed_setting_values_are_skipped() {
        let contribution = ScriptContribution {
            settings: BTreeMap::from([(
                "terminal.terminalFontSize".into(),
                serde_json::json!("large"),
            )]),
            setting_lines: BTreeMap::new(),
            bindings: Vec::new(),
            actions: Vec::new(),
            events: Vec::new(),
            timers: Vec::new(),
        };
        assert_eq!(
            contribution
                .settings_content()
                .expect("invalid value is skipped")
                .terminal
                .terminal_font_size,
            None
        );
    }

    #[test]
    fn require_resolves_inside_config_only_and_rejects_parent_escape() {
        let root = temp_config();
        std::fs::write(root.join("lua/helpers.luau"), "return { answer = 42 }").expect("module");
        assert!(resolve_module_path(&root, "helpers").is_ok());
        assert!(resolve_module_path(&root, "../../secret").is_err());
        std::fs::remove_dir_all(root).expect("remove temp config");
    }

    #[test]
    fn infinite_loop_is_interrupted_and_safe_globals_are_absent() {
        let root = temp_config();
        let result = evaluate(&root, "while true do end");
        assert!(result.is_err());
        let result = evaluate(&root, "lab.set('x', os.execute('whoami'))");
        assert!(result.is_err());
        std::fs::remove_dir_all(root).expect("remove temp config");
    }
}

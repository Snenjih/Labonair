// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Same-user local control protocol and private Unix socket transport.

use labonair_automation_core::AutomationEvent;
use labonair_commands_core::CommandTarget;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
pub const SOCKET_NAME: &str = "c.sock";
pub const MAX_SOCKET_PATH_BYTES: usize = 100;
pub const EVENT_QUEUE_CAPACITY: usize = 256;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u16,
    pub client: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: Value,
    pub method: String,
    #[serde(default = "empty_object")]
    pub params: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorObject {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServerMessage {
    HelloAck { protocol: u16, compatible: bool },
    Response(Response),
    Event { event: AutomationEvent },
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("control socket I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("control server protocol version {0} is incompatible")]
    Incompatible(u16),
    #[error("control server closed the connection")]
    Closed,
    #[error("control response id did not match the request")]
    MismatchedId,
    #[error("control request failed ({0}): {1}")]
    Request(String, String),
}

#[cfg(unix)]
pub struct ControlClient {
    reader: tokio::io::BufReader<tokio::net::unix::OwnedReadHalf>,
    writer: tokio::net::unix::OwnedWriteHalf,
    next_id: u64,
}

#[cfg(unix)]
impl ControlClient {
    pub async fn connect(path: &Path, client_name: &str) -> Result<Self, ClientError> {
        let stream = tokio::net::UnixStream::connect(path).await?;
        let (reader, writer) = stream.into_split();
        let mut client = Self {
            reader: tokio::io::BufReader::new(reader),
            writer,
            next_id: 0,
        };
        write_line(
            &mut client.writer,
            &Hello {
                protocol: PROTOCOL_VERSION,
                client: client_name.to_owned(),
            },
        )
        .await?;
        match read_line::<ServerMessage, _>(&mut client.reader).await? {
            ServerMessage::HelloAck {
                protocol,
                compatible: true,
            } if protocol == PROTOCOL_VERSION => Ok(client),
            ServerMessage::HelloAck { protocol, .. } => Err(ClientError::Incompatible(protocol)),
            _ => Err(ClientError::Closed),
        }
    }

    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        self.next_id = self.next_id.saturating_add(1);
        let id = Value::from(self.next_id);
        let request = Request {
            id: id.clone(),
            method: method.to_owned(),
            params,
        };
        write_line(&mut self.writer, &request).await?;
        loop {
            match read_line::<ServerMessage, _>(&mut self.reader).await? {
                ServerMessage::Response(response) if response.id == id => {
                    if let Some(error) = response.error {
                        return Err(ClientError::Request(error.code, error.message));
                    }
                    return response.result.ok_or(ClientError::Closed);
                }
                ServerMessage::Response(_) => return Err(ClientError::MismatchedId),
                ServerMessage::Event { .. } => continue,
                ServerMessage::HelloAck { .. } => return Err(ClientError::Closed),
            }
        }
    }

    /// Reads the next event on a connection after `events.subscribe` succeeds.
    pub async fn next_event(
        &mut self,
    ) -> Result<labonair_automation_core::AutomationEvent, ClientError> {
        loop {
            match read_line::<ServerMessage, _>(&mut self.reader).await? {
                ServerMessage::Event { event } => return Ok(event),
                ServerMessage::Response(_) => continue,
                ServerMessage::HelloAck { .. } => return Err(ClientError::Closed),
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MethodDescriptor {
    pub name: String,
    pub description: String,
    pub params_schema: Value,
    pub result_schema: Value,
    pub example: Value,
}

type HandlerFuture = Pin<Box<dyn Future<Output = Result<Value, ErrorObject>> + Send>>;
type Handler = Arc<dyn Fn(Value) -> HandlerFuture + Send + Sync>;

pub type ControlFuture = HandlerFuture;

/// Timeout of `command.run` when the request carries no `timeoutMs`.
pub const DEFAULT_RUN_TIMEOUT_MS: u64 = 30_000;
/// Largest `timeoutMs` a `command.run` request may ask for.
pub const MAX_RUN_TIMEOUT_MS: u64 = 600_000;

/// The ways a control method reaches the running app. The composition root
/// implements it; owners register their methods against it.
pub trait ControlDispatch: Send + Sync + 'static {
    /// Runs one registered command against `target` through its owner handler.
    /// The app answers with the `timeout` code once `timeout_ms` has passed;
    /// owner work already started keeps running.
    fn run(
        &self,
        command: String,
        args: Value,
        target: CommandTarget,
        timeout_ms: u64,
    ) -> ControlFuture;
    /// Returns current command descriptors in the public `command.list` shape.
    fn describe(&self) -> ControlFuture;
}

pub type Dispatch = Arc<dyn ControlDispatch>;

/// Parses the optional `target` object of a request.
pub fn target_from_params(params: &Value) -> Result<CommandTarget, ErrorObject> {
    let target_value = params
        .get("target")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    if !target_value.is_object() {
        return Err(invalid_params("`target` must be an object"));
    }
    if target_value.as_object().is_some_and(|target| {
        target
            .keys()
            .any(|key| !["space", "tab", "pane"].contains(&key.as_str()))
    }) {
        return Err(invalid_params(
            "target accepts only `space`, `tab`, and `pane`",
        ));
    }
    let target_field = |key: &str| -> Result<Option<String>, ErrorObject> {
        match target_value.get(key) {
            None => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            Some(_) => Err(invalid_params(format!("target `{key}` must be a string"))),
        }
    };
    Ok(CommandTarget {
        space: target_field("space")?,
        tab: target_field("tab")?,
        pane: target_field("pane")?,
    })
}

/// Rejects any request parameter outside `allowed`.
pub fn reject_unknown_params(params: &Value, allowed: &[&str]) -> Result<(), ErrorObject> {
    if params
        .as_object()
        .is_some_and(|object| object.keys().any(|key| !allowed.contains(&key.as_str())))
    {
        return Err(invalid_params(format!(
            "parameters accept only: {}",
            allowed.join(", ")
        )));
    }
    Ok(())
}

#[derive(Clone, Default)]
pub struct ControlService {
    events: labonair_automation_core::EventHub,
    methods: Arc<RwLock<BTreeMap<String, (MethodDescriptor, Handler)>>>,
    dispatch: Arc<RwLock<Option<Dispatch>>>,
}

impl ControlService {
    pub fn new(events: labonair_automation_core::EventHub) -> Self {
        Self {
            events,
            methods: Arc::default(),
            dispatch: Arc::default(),
        }
    }

    /// Connects the owner command dispatcher used by the built-in command methods.
    pub fn set_dispatch(&self, dispatch: Dispatch) -> Result<(), String> {
        *self.dispatch.write().map_err(|error| error.to_string())? = Some(dispatch);
        Ok(())
    }

    pub fn register<F, Fut>(&self, descriptor: MethodDescriptor, handler: F) -> Result<(), String>
    where
        F: Fn(Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Value, ErrorObject>> + Send + 'static,
    {
        let name = descriptor.name.clone();
        if name.is_empty() || name.split('.').count() < 2 {
            return Err("method names must use a stable namespace.name form".into());
        }
        if matches!(
            name.as_str(),
            "api.list"
                | "api.describe"
                | "server.version"
                | "events.subscribe"
                | "command.list"
                | "command.run"
        ) {
            return Err(format!("control method is reserved: {name}"));
        }
        let handler: Handler = Arc::new(move |params| Box::pin(handler(params)));
        let mut methods = self.methods.write().map_err(|error| error.to_string())?;
        if methods.contains_key(&name) {
            return Err(format!("control method already registered: {name}"));
        }
        methods.insert(name, (descriptor, handler));
        Ok(())
    }

    /// Answers one request as a connected client would receive it.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, ErrorObject> {
        let request = Request {
            id: Value::Null,
            method: method.to_owned(),
            params,
        };
        let response = self.dispatch(request, &mut None).await;
        match response.error {
            Some(error) => Err(error),
            None => Ok(response.result.unwrap_or(Value::Null)),
        }
    }

    pub fn descriptors(&self) -> Result<Vec<MethodDescriptor>, String> {
        let mut descriptors = builtin_descriptors();
        descriptors.extend(
            self.methods
                .read()
                .map_err(|error| error.to_string())?
                .values()
                .map(|(descriptor, _)| descriptor.clone()),
        );
        Ok(descriptors)
    }

    pub async fn run(
        self,
        listener: ControlListener,
        shutdown: CancellationToken,
    ) -> io::Result<()> {
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return Ok(()),
                accepted = listener.accept() => {
                    let stream = accepted?;
                    let service = self.clone();
                    let connection_shutdown = shutdown.clone();
                    tokio::spawn(async move {
                        let _ = service.handle_connection(stream, connection_shutdown).await;
                    });
                }
            }
        }
    }

    async fn handle_connection(
        &self,
        stream: tokio::net::UnixStream,
        shutdown: CancellationToken,
    ) -> Result<(), ProtocolError> {
        let (read_half, mut writer) = stream.into_split();
        let mut reader = tokio::io::BufReader::new(read_half);
        let hello: Hello = read_line(&mut reader).await?;
        let compatible = hello.protocol == PROTOCOL_VERSION;
        write_line(
            &mut writer,
            &ServerMessage::HelloAck {
                protocol: PROTOCOL_VERSION,
                compatible,
            },
        )
        .await?;
        if !compatible {
            return Ok(());
        }

        let mut subscription: Option<labonair_automation_core::EventSubscription> = None;
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(20));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return Ok(()),
                frame = read_line::<Request, _>(&mut reader) => {
                    let request = match frame {
                        Ok(request) => request,
                        Err(ProtocolError::Eof) => return Ok(()),
                        Err(error) => return Err(error),
                    };
                    let response = self.dispatch(request, &mut subscription).await;
                    write_line(&mut writer, &ServerMessage::Response(response)).await?;
                }
                _ = interval.tick(), if subscription.is_some() => {
                    let queued = subscription.as_ref().map(|subscriber| {
                        let mut events = Vec::new();
                        while let Ok(event) = subscriber.try_recv() {
                            events.push(event);
                        }
                        events
                    }).unwrap_or_default();
                    for event in queued {
                        write_line(&mut writer, &ServerMessage::Event { event }).await?;
                    }
                }
            }
        }
    }

    async fn dispatch(
        &self,
        request: Request,
        subscription: &mut Option<labonair_automation_core::EventSubscription>,
    ) -> Response {
        let id = request.id;
        let result = match request.method.as_str() {
            "api.list" => self
                .descriptors()
                .and_then(|methods| {
                    serde_json::to_value(methods).map_err(|error| error.to_string())
                })
                .map_err(internal_error),
            "api.describe" => {
                let name = request.params.get("method").and_then(Value::as_str);
                match name {
                    Some(name) => self
                        .descriptors()
                        .map_err(internal_error)
                        .and_then(|descriptors| {
                            descriptors
                                .into_iter()
                                .find(|descriptor| descriptor.name == name)
                                .ok_or_else(|| ErrorObject {
                                    code: "method_not_found".into(),
                                    message: format!("unknown method: {name}"),
                                    data: None,
                                })
                        })
                        .and_then(|descriptor| {
                            serde_json::to_value(descriptor)
                                .map_err(|error| internal_error(error.to_string()))
                        }),
                    None => Err(invalid_params("api.describe requires a string `method`")),
                }
            }
            "server.version" => Ok(serde_json::json!({
                "version": env!("CARGO_PKG_VERSION"),
                "protocol": PROTOCOL_VERSION,
            })),
            "events.subscribe" => {
                let names = match request.params.get("names") {
                    None | Some(Value::Null) => None,
                    Some(Value::Array(values)) => {
                        let parsed: Option<Vec<String>> = values
                            .iter()
                            .map(Value::as_str)
                            .map(|value| value.map(str::to_owned))
                            .collect();
                        match parsed {
                            Some(parsed) => Some(parsed),
                            None => {
                                return error_response(
                                    id,
                                    invalid_params("names must be an array of strings"),
                                )
                            }
                        }
                    }
                    _ => {
                        return error_response(
                            id,
                            invalid_params("names must be an array of strings"),
                        )
                    }
                };
                let capacity = request
                    .params
                    .get("capacity")
                    .and_then(Value::as_u64)
                    .and_then(|value| usize::try_from(value).ok())
                    .unwrap_or(EVENT_QUEUE_CAPACITY);
                let filter = names.clone();
                match self.events.subscribe(names, capacity) {
                    Some(next) => {
                        *subscription = Some(next);
                        Ok(
                            serde_json::json!({"subscribed": true, "names": filter, "capacity": capacity}),
                        )
                    }
                    None => Err(invalid_params(format!(
                        "capacity must be between 1 and {}",
                        labonair_automation_core::MAX_SUBSCRIBER_CAPACITY
                    ))),
                }
            }
            "command.list" => {
                let result = if !request.params.is_object() {
                    Err(invalid_params("command.list params must be an object"))
                } else {
                    reject_unknown_params(&request.params, &[]).and_then(|()| {
                        self.dispatch
                            .read()
                            .map_err(|error| internal_error(error.to_string()))?
                            .as_ref()
                            .cloned()
                            .ok_or_else(|| ErrorObject {
                                code: "unavailable".into(),
                                message: "the app command dispatcher is unavailable".into(),
                                data: None,
                            })
                    })
                };
                match result {
                    Ok(dispatch) => dispatch.describe().await,
                    Err(error) => Err(error),
                }
            }
            "command.run" => self.run_command(request.params).await,
            method => {
                let handler = self.methods.read().ok().and_then(|methods| {
                    methods.get(method).map(|(_, handler)| Arc::clone(handler))
                });
                match handler {
                    Some(handler) => handler(request.params).await,
                    None => Err(ErrorObject {
                        code: "method_not_found".into(),
                        message: format!("unknown method: {method}"),
                        data: None,
                    }),
                }
            }
        };
        let response = match result {
            Ok(result) => Response {
                id: id.clone(),
                result: Some(result),
                error: None,
            },
            Err(error) => error_response(id, error),
        };
        if encode_line(&ServerMessage::Response(response.clone())).is_ok() {
            response
        } else {
            error_response(
                response.id,
                ErrorObject {
                    code: "failed".into(),
                    message: "result exceeds the frame limit".into(),
                    data: None,
                },
            )
        }
    }

    async fn run_command(&self, params: Value) -> Result<Value, ErrorObject> {
        reject_unknown_params(&params, &["command", "args", "target", "timeoutMs"])?;
        let command = params
            .get("command")
            .and_then(Value::as_str)
            .filter(|command| !command.is_empty())
            .ok_or_else(|| invalid_params("command.run requires a non-empty `command` string"))?;
        let args = params.get("args").cloned().unwrap_or_else(empty_object);
        if !args.is_object() {
            return Err(invalid_params("command.run `args` must be an object"));
        }
        let timeout_ms = match params.get("timeoutMs") {
            None => DEFAULT_RUN_TIMEOUT_MS,
            Some(value) => value
                .as_u64()
                .filter(|ms| (1..=MAX_RUN_TIMEOUT_MS).contains(ms))
                .ok_or_else(|| {
                    invalid_params(format!(
                        "command.run `timeoutMs` must be an integer from 1 to {MAX_RUN_TIMEOUT_MS}"
                    ))
                })?,
        };
        let target = target_from_params(&params)?;
        let dispatch = self
            .dispatch
            .read()
            .map_err(|error| internal_error(error.to_string()))?
            .as_ref()
            .cloned()
            .ok_or_else(|| ErrorObject {
                code: "unavailable".into(),
                message: "the app command dispatcher is unavailable".into(),
                data: None,
            })?;
        dispatch
            .run(command.to_owned(), args, target, timeout_ms)
            .await
    }
}

#[derive(Clone, Default)]
pub struct ControlServerManager {
    state: Arc<tokio::sync::Mutex<ManagedServerState>>,
}

#[derive(Default)]
struct ManagedServerState {
    enabled: bool,
    shutdown: Option<CancellationToken>,
    server: Option<tokio::task::JoinHandle<()>>,
}

impl ControlServerManager {
    /// Applies the opt-in setting away from the GPUI foreground thread.
    pub async fn set_enabled(
        &self,
        enabled: bool,
        data_dir: PathBuf,
        service: ControlService,
    ) -> Result<(), String> {
        let mut state = self.state.lock().await;
        if state.enabled == enabled {
            return Ok(());
        }
        if let Some(shutdown) = state.shutdown.take() {
            shutdown.cancel();
        }
        if let Some(server) = state.server.take() {
            let _ = server.await;
        }
        state.enabled = false;
        if !enabled {
            return Ok(());
        }
        let listener = tokio::task::spawn_blocking(move || ControlListener::bind(&data_dir))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        let shutdown = CancellationToken::new();
        let server_shutdown = shutdown.clone();
        let server = tokio::spawn(async move {
            let _ = service.run(listener, server_shutdown).await;
        });
        state.shutdown = Some(shutdown);
        state.server = Some(server);
        state.enabled = true;
        Ok(())
    }
}

fn error_response(id: Value, error: ErrorObject) -> Response {
    Response {
        id,
        result: None,
        error: Some(error),
    }
}

fn internal_error(message: String) -> ErrorObject {
    ErrorObject {
        code: "internal_error".into(),
        message,
        data: None,
    }
}

fn invalid_params(message: impl Into<String>) -> ErrorObject {
    ErrorObject {
        code: "invalid_params".into(),
        message: message.into(),
        data: None,
    }
}

fn builtin_descriptors() -> Vec<MethodDescriptor> {
    [
        (
            "api.list",
            "List registered control methods.",
            serde_json::json!({"type":"object","additionalProperties":false}),
            serde_json::json!({"type":"array","items":{"type":"object"}}),
            serde_json::json!({}),
        ),
        (
            "api.describe",
            "Describe one registered control method.",
            serde_json::json!({"type":"object","properties":{"method":{"type":"string"}},"required":["method"],"additionalProperties":false}),
            serde_json::json!({"type":"object"}),
            serde_json::json!({"method":"server.version"}),
        ),
        (
            "server.version",
            "Return the app and protocol version.",
            serde_json::json!({"type":"object","additionalProperties":false}),
            serde_json::json!({"type":"object","properties":{"version":{"type":"string"},"protocol":{"type":"integer"}},"required":["version","protocol"]}),
            serde_json::json!({}),
        ),
        (
            "events.subscribe",
            "Subscribe to public automation events.",
            serde_json::json!({"type":"object","properties":{"names":{"type":["array","null"],"items":{"type":"string"}},"capacity":{"type":"integer","minimum":1,"maximum":4096}}}),
            serde_json::json!({"type":"object","properties":{"subscribed":{"const":true},"names":{"type":["array","null"]},"capacity":{"type":"integer"}},"required":["subscribed","names","capacity"]}),
            serde_json::json!({"names":["terminal.exited"]}),
        ),
        (
            "command.list",
            "List registered commands and their schemas.",
            serde_json::json!({"type":"object","additionalProperties":false}),
            serde_json::json!({"type":"array","items":{"type":"object","required":["command","title","section","contexts","args","result","access","scope","targetRequired","confirms","palette"]}}),
            serde_json::json!({}),
        ),
        (
            "command.run",
            "Run a registered command through its owner handler.",
            serde_json::json!({"type":"object","required":["command"],"properties":{"command":{"type":"string","minLength":1},"args":{"type":"object"},"timeoutMs":{"type":"integer","minimum":1,"maximum":MAX_RUN_TIMEOUT_MS},"target":{"type":"object","properties":{"space":{"type":"string"},"tab":{"type":"string"},"pane":{"type":"string"}},"additionalProperties":false}},"additionalProperties":false}),
            serde_json::json!({"type":["object","array","string","number","boolean","null"]}),
            serde_json::json!({"command":"tab::NewTerminal","args":{}}),
        ),
    ]
    .into_iter()
    .map(|(name, description, params_schema, result_schema, example)| MethodDescriptor {
        name: name.into(),
        description: description.into(),
        params_schema,
        result_schema,
        example,
    })
    .collect()
}

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("control frame exceeded the {MAX_FRAME_BYTES}-byte limit")]
    TooLarge,
    #[error("control frame was not newline terminated")]
    MissingNewline,
    #[error("invalid control JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("control connection ended before a complete frame")]
    Eof,
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

pub fn decode_line<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, ProtocolError> {
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge);
    }
    if bytes.last() != Some(&b'\n') {
        return Err(ProtocolError::MissingNewline);
    }
    serde_json::from_slice(&bytes[..bytes.len() - 1]).map_err(ProtocolError::Json)
}

pub fn encode_line<T: Serialize>(message: &T) -> Result<Vec<u8>, ProtocolError> {
    let mut bytes = serde_json::to_vec(message)?;
    if bytes.len().saturating_add(1) > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge);
    }
    bytes.push(b'\n');
    Ok(bytes)
}

pub async fn read_line<T, R>(reader: &mut R) -> Result<T, ProtocolError>
where
    T: for<'de> Deserialize<'de>,
    R: AsyncBufRead + Unpin,
{
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Err(if bytes.is_empty() {
                ProtocolError::Eof
            } else {
                ProtocolError::MissingNewline
            });
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let count = newline.map_or(available.len(), |index| index + 1);
        if bytes.len().saturating_add(count) > MAX_FRAME_BYTES {
            return Err(ProtocolError::TooLarge);
        }
        bytes.extend_from_slice(&available[..count]);
        reader.consume(count);
        if newline.is_some() {
            return decode_line(&bytes);
        }
    }
}

pub async fn write_line<T, W>(writer: &mut W, message: &T) -> Result<(), ProtocolError>
where
    T: Serialize,
    W: AsyncWrite + Unpin,
{
    let bytes = encode_line(message)?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

/// A bound socket whose accepted clients have been authenticated by peer uid.
#[cfg(unix)]
pub struct ControlListener {
    listener: tokio::net::UnixListener,
    path: PathBuf,
    uid: u32,
}

#[cfg(unix)]
impl ControlListener {
    pub fn bind(data_dir: &Path) -> io::Result<Self> {
        let uid = effective_uid();
        require_non_root(uid)?;
        let dir = data_dir.join("control");
        labonair_util::fs::create_private_dir_all(&dir)?;
        let socket_name = format!("c-{}.sock", std::process::id());
        let path = dir.join(socket_name);
        if path.as_os_str().as_encoded_bytes().len() >= MAX_SOCKET_PATH_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "control socket path exceeds the supported Unix socket path limit",
            ));
        }
        if path.exists() {
            match std::os::unix::net::UnixStream::connect(&path) {
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        "this process already owns a live control socket",
                    ))
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                    ) =>
                {
                    std::fs::remove_file(&path)?
                }
                Err(error) => return Err(error),
            }
        }
        let listener = tokio::net::UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            listener,
            path,
            uid,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub async fn accept(&self) -> io::Result<tokio::net::UnixStream> {
        loop {
            let (stream, _) = self.listener.accept().await?;
            match peer_uid(&stream) {
                Ok(uid) if uid == self.uid => return Ok(stream),
                Ok(_) => drop(stream),
                Err(error) => drop((stream, error)),
            }
        }
    }
}

#[cfg(unix)]
impl Drop for ControlListener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
pub fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and returns the calling process uid.
    unsafe { libc::geteuid() }
}

fn require_non_root(uid: u32) -> io::Result<()> {
    if uid == 0 {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the control socket is unavailable when Labonair runs as root",
        ))
    } else {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &tokio::net::UnixStream) -> io::Result<u32> {
    use std::os::fd::AsRawFd;
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: credentials points to a writable ucred buffer of the size passed
    // in length, and stream owns a connected Unix socket descriptor.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(credentials.uid)
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn peer_uid(stream: &tokio::net::UnixStream) -> io::Result<u32> {
    use std::os::fd::AsRawFd;
    let mut uid = 0;
    let mut gid = 0;
    // SAFETY: uid and gid are valid output pointers and stream is connected.
    let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(uid)
    }
}

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[cfg(not(unix))]
compile_error!("labonair-control currently requires Unix domain sockets");

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn descriptor(name: &str) -> MethodDescriptor {
        MethodDescriptor {
            name: name.into(),
            description: "test method".into(),
            params_schema: serde_json::json!({"type":"object"}),
            result_schema: serde_json::json!({"type":"object"}),
            example: serde_json::json!({}),
        }
    }

    #[derive(Clone)]
    struct TestDispatch {
        result: Value,
        rows: Value,
        calls: Arc<Mutex<Vec<Value>>>,
    }

    impl ControlDispatch for TestDispatch {
        fn run(
            &self,
            command: String,
            args: Value,
            target: CommandTarget,
            timeout_ms: u64,
        ) -> ControlFuture {
            self.calls.lock().expect("calls").push(serde_json::json!({
                "command": command,
                "args": args,
                "space": target.space,
                "tab": target.tab,
                "pane": target.pane,
                "timeoutMs": timeout_ms,
            }));
            let result = self.result.clone();
            Box::pin(async move { Ok(result) })
        }

        fn describe(&self) -> ControlFuture {
            let rows = self.rows.clone();
            Box::pin(async move { Ok(rows) })
        }
    }

    fn test_service(result: Value, rows: Value) -> (ControlService, Arc<TestDispatch>) {
        let service = ControlService::default();
        let dispatch = Arc::new(TestDispatch {
            result,
            rows,
            calls: Arc::default(),
        });
        service
            .set_dispatch(dispatch.clone() as Dispatch)
            .expect("set dispatch");
        (service, dispatch)
    }

    #[tokio::test]
    async fn an_old_named_method_is_method_not_found() {
        let service = ControlService::default();
        let error = service
            .call("pane.get", serde_json::json!({"target":{"pane":"p"}}))
            .await
            .expect_err("removed method");
        assert_eq!(error.code, "method_not_found");
    }

    #[tokio::test]
    async fn command_run_returns_the_command_result() {
        let expected = serde_json::json!({"pane":"pane:abcd"});
        let (service, dispatch) = test_service(expected.clone(), serde_json::json!([]));
        let result = service
            .call(
                "command.run",
                serde_json::json!({"command":"pane::Get","target":{"pane":"build"}}),
            )
            .await
            .expect("run command");
        assert_eq!(result, expected);
        assert_eq!(
            dispatch.calls.lock().expect("calls").as_slice(),
            &[serde_json::json!({
                "command":"pane::Get",
                "args":{},
                "space":null,
                "tab":null,
                "pane":"build",
                "timeoutMs":DEFAULT_RUN_TIMEOUT_MS,
            })]
        );
    }

    #[tokio::test]
    async fn command_run_requires_a_command_and_object_arguments() {
        let (service, dispatch) = test_service(Value::Null, serde_json::json!([]));
        for params in [
            serde_json::json!({}),
            serde_json::json!({"command":"pane::List","args":[]}),
        ] {
            let error = service
                .call("command.run", params)
                .await
                .expect_err("invalid command.run params");
            assert_eq!(error.code, "invalid_params");
        }
        assert!(service
            .call("command.run", serde_json::json!({"command":"pane::List"}))
            .await
            .is_ok());
        let calls = dispatch.calls.lock().expect("calls");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["args"], serde_json::json!({}));
    }

    #[tokio::test]
    async fn command_run_rejects_a_timeout_outside_1_to_600000() {
        let (service, dispatch) = test_service(Value::Null, serde_json::json!([]));
        for timeout in [
            serde_json::json!(0),
            serde_json::json!(600_001),
            serde_json::json!(-1),
            serde_json::json!("5"),
            serde_json::json!(1.5),
        ] {
            let error = service
                .call(
                    "command.run",
                    serde_json::json!({"command":"pane::List","timeoutMs":timeout}),
                )
                .await
                .expect_err("invalid timeout");
            assert_eq!(error.code, "invalid_params");
        }
        assert!(dispatch.calls.lock().expect("calls").is_empty());
        for (timeout, expected) in [(1, 1), (600_000, 600_000), (0, DEFAULT_RUN_TIMEOUT_MS)] {
            let mut params = serde_json::json!({"command":"pane::List"});
            if timeout != 0 {
                params["timeoutMs"] = serde_json::json!(timeout);
            }
            assert!(service.call("command.run", params).await.is_ok());
            assert_eq!(
                dispatch.calls.lock().expect("calls").last().expect("call")["timeoutMs"],
                expected
            );
        }
    }

    #[tokio::test]
    async fn command_run_rejects_unknown_params() {
        let (service, dispatch) = test_service(Value::Null, serde_json::json!([]));
        let error = service
            .call(
                "command.run",
                serde_json::json!({"command":"pane::List","unknown":true}),
            )
            .await
            .expect_err("unknown parameter");
        assert_eq!(error.code, "invalid_params");
        assert!(dispatch.calls.lock().expect("calls").is_empty());
    }

    #[tokio::test]
    async fn command_list_rows_contain_access_scope_and_result() {
        let rows = serde_json::json!([{
            "command":"pane::List",
            "title":"List Panes",
            "section":"Workspace",
            "contexts":["Workspace"],
            "args":{"type":"object"},
            "result":{"type":"array"},
            "access":"Read",
            "scope":"App",
            "targetRequired":false,
            "confirms":false,
            "palette":true
        }]);
        let (service, _) = test_service(Value::Null, rows.clone());
        let result = service
            .call("command.list", serde_json::json!({}))
            .await
            .expect("list commands");
        assert_eq!(result, rows);
        assert_eq!(result[0]["access"], "Read");
        assert_eq!(result[0]["scope"], "App");
        assert_eq!(result[0]["result"], serde_json::json!({"type":"array"}));
    }

    #[tokio::test]
    async fn command_run_result_over_the_frame_limit_is_failed() {
        let (service, _) = test_service(
            Value::String("x".repeat(MAX_FRAME_BYTES)),
            serde_json::json!([]),
        );
        let error = service
            .call("command.run", serde_json::json!({"command":"test::Large"}))
            .await
            .expect_err("large response");
        assert_eq!(error.code, "failed");
        assert_eq!(error.message, "result exceeds the frame limit");
    }

    #[test]
    fn protocol_round_trips_and_preserves_request_id() {
        let request = Request {
            id: Value::from("request-7"),
            method: "server.version".into(),
            params: empty_object(),
        };
        let decoded: Request =
            decode_line(&encode_line(&request).expect("encode")).expect("decode");
        assert_eq!(decoded, request);
    }

    #[test]
    fn protocol_rejects_oversized_unterminated_and_invalid_frames() {
        assert!(matches!(
            decode_line::<Hello>(&vec![b'x'; MAX_FRAME_BYTES + 1]),
            Err(ProtocolError::TooLarge)
        ));
        assert!(matches!(
            decode_line::<Hello>(br#"{"protocol":1}"#),
            Err(ProtocolError::MissingNewline)
        ));
        assert!(matches!(
            decode_line::<Hello>(b"{not json}\n"),
            Err(ProtocolError::Json(_))
        ));
    }

    /// macOS `temp_dir()` alone nearly fills the Unix socket path limit.
    fn short_temp_dir() -> std::path::PathBuf {
        std::path::PathBuf::from("/tmp")
    }

    #[tokio::test]
    async fn private_listener_checks_modes_and_same_uid() {
        use std::os::unix::fs::MetadataExt;
        let dir = short_temp_dir().join(format!(
            "labonair-control-{}-{}",
            std::process::id(),
            labonair_util::time::now_millis()
        ));
        let listener = ControlListener::bind(&dir).expect("bind private socket");
        assert_eq!(
            std::fs::metadata(dir.join("control")).unwrap().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(listener.path()).unwrap().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(listener.path()).unwrap().uid(),
            effective_uid()
        );

        let socket = listener.path().to_path_buf();
        let connect = tokio::spawn(async move { tokio::net::UnixStream::connect(socket).await });
        let accepted = listener.accept().await.expect("authenticated client");
        assert_eq!(peer_uid(&accepted).expect("peer uid"), effective_uid());
        connect.await.expect("connect task").expect("connect");
        drop(accepted);
        drop(listener);
        std::fs::remove_dir_all(dir).expect("remove test dir");
    }

    #[tokio::test]
    async fn manager_keeps_disabled_socket_absent_and_removes_it_on_disable() {
        if effective_uid() == 0 {
            return;
        }
        let dir = short_temp_dir().join(format!(
            "labonair-control-manager-{}-{}",
            std::process::id(),
            labonair_util::time::now_millis()
        ));
        let manager = ControlServerManager::default();
        let service = ControlService::new(labonair_automation_core::EventHub::default());
        manager
            .set_enabled(false, dir.clone(), service.clone())
            .await
            .expect("disabled is a no-op");
        assert!(!dir.exists());
        manager
            .set_enabled(true, dir.clone(), service.clone())
            .await
            .expect("enable socket");
        let socket = dir
            .join("control")
            .join(format!("c-{}.sock", std::process::id()));
        assert!(socket.exists());
        manager
            .set_enabled(false, dir.clone(), service)
            .await
            .expect("disable socket");
        assert!(!socket.exists());
        std::fs::remove_dir_all(dir).expect("remove test dir");
    }

    #[test]
    fn socket_path_limit_is_explicit() {
        assert_eq!(SOCKET_NAME, "c.sock");
        const { assert!(MAX_SOCKET_PATH_BYTES < 104) };
        assert_eq!(
            require_non_root(0).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(require_non_root(501).is_ok());
    }

    #[tokio::test]
    async fn in_process_server_round_trips_requests_and_method_descriptions() {
        let service = ControlService::new(labonair_automation_core::EventHub::default());
        service
            .register(
                descriptor("server.echo"),
                |params| async move { Ok(params) },
            )
            .expect("register method");
        let (client, server) = tokio::net::UnixStream::pair().expect("socket pair");
        let mut client = tokio::io::BufStream::new(client);
        let task_service = service.clone();
        let server_task = tokio::spawn(async move {
            task_service
                .handle_connection(server, CancellationToken::new())
                .await
        });
        write_line(
            &mut client,
            &Hello {
                protocol: PROTOCOL_VERSION,
                client: "test".into(),
            },
        )
        .await
        .expect("send hello");
        assert!(matches!(
            read_line::<ServerMessage, _>(&mut client)
                .await
                .expect("hello ack"),
            ServerMessage::HelloAck {
                compatible: true,
                ..
            }
        ));

        write_line(
            &mut client,
            &Request {
                id: Value::from(7),
                method: "server.echo".into(),
                params: serde_json::json!({"value":"round-trip"}),
            },
        )
        .await
        .expect("send request");
        let ServerMessage::Response(response) =
            read_line(&mut client).await.expect("read response")
        else {
            panic!("expected response");
        };
        assert_eq!(response.id, Value::from(7));
        assert_eq!(
            response.result,
            Some(serde_json::json!({"value":"round-trip"}))
        );

        write_line(
            &mut client,
            &Request {
                id: Value::from(8),
                method: "api.describe".into(),
                params: serde_json::json!({"method":"server.echo"}),
            },
        )
        .await
        .expect("send describe");
        let ServerMessage::Response(response) =
            read_line(&mut client).await.expect("read describe")
        else {
            panic!("expected response");
        };
        assert_eq!(response.result.unwrap()["name"], "server.echo");
        drop(client);
        server_task
            .await
            .expect("server task")
            .expect("server connection");
    }

    #[tokio::test]
    async fn in_process_server_publishes_filtered_automation_events() {
        let events = labonair_automation_core::EventHub::default();
        let service = ControlService::new(events.clone());
        let (client, server) = tokio::net::UnixStream::pair().expect("socket pair");
        let mut client = tokio::io::BufStream::new(client);
        let task_service = service.clone();
        let server_task = tokio::spawn(async move {
            task_service
                .handle_connection(server, CancellationToken::new())
                .await
        });
        write_line(
            &mut client,
            &Hello {
                protocol: PROTOCOL_VERSION,
                client: "test".into(),
            },
        )
        .await
        .expect("send hello");
        let _ = read_line::<ServerMessage, _>(&mut client)
            .await
            .expect("hello ack");
        write_line(
            &mut client,
            &Request {
                id: Value::from(1),
                method: "events.subscribe".into(),
                params: serde_json::json!({"names":["terminal.bell"]}),
            },
        )
        .await
        .expect("subscribe request");
        let ServerMessage::Response(subscription) =
            read_line(&mut client).await.expect("subscription response")
        else {
            panic!("expected response");
        };
        assert_eq!(subscription.result.unwrap()["subscribed"], true);
        events.publish(
            labonair_automation_core::EventKind::TerminalBell,
            labonair_automation_core::EventIdentity::default(),
        );
        let ServerMessage::Event { event } =
            tokio::time::timeout(std::time::Duration::from_secs(1), read_line(&mut client))
                .await
                .expect("event timeout")
                .expect("event frame")
        else {
            panic!("expected event");
        };
        assert_eq!(event.event_type, "terminal.bell");
        drop(client);
        server_task
            .await
            .expect("server task")
            .expect("server connection");
    }
}

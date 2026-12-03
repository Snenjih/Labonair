// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Stable, UI-free events exposed to local automation consumers.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_SUBSCRIBER_CAPACITY: usize = 4096;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventDescriptor {
    pub name: String,
    pub version: u16,
    pub schema: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventIdentity {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    /// Unix time in milliseconds. Wall-clock time is descriptive, not an ordering token.
    pub time: u64,
    #[serde(flatten)]
    pub identity: EventIdentity,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum EventKind {
    AppStarted,
    AppQuitting,
    ConfigReloaded {
        keys: Vec<String>,
    },
    SettingsChanged {
        keys: Vec<String>,
    },
    ThemeChanged {
        id: String,
        appearance: String,
    },
    SpaceSwitched,
    WorkspaceProjectOpened {
        root: Option<String>,
    },
    TabCreated {
        kind: String,
        label: Option<String>,
    },
    TabClosed {
        kind: String,
        label: Option<String>,
    },
    TabFocused {
        kind: String,
        label: Option<String>,
    },
    TabRenamed {
        kind: String,
        label: String,
    },
    PaneCreated {
        kind: String,
    },
    PaneClosed {
        kind: String,
    },
    PaneFocused {
        kind: String,
    },
    PaneRenamed {
        kind: String,
    },
    TerminalCwdChanged {
        cwd: String,
    },
    TerminalTitleChanged {
        title: String,
    },
    TerminalBell,
    TerminalCommandStarted,
    TerminalCommandFinished {
        exit_code: Option<i32>,
        duration_ms: Option<u64>,
    },
    TerminalExited {
        exit_code: Option<i32>,
    },
    TerminalProcessChanged {
        name: Option<String>,
    },
    TerminalNotification {
        title: String,
        body: String,
    },
    AgentStatusChanged {
        agent: String,
        status: String,
    },
    AgentSessionReported {
        agent: String,
    },
    SshConnected {
        host_id: String,
    },
    SshDisconnected {
        host_id: String,
    },
    TransferFinished {
        job_id: String,
        ok: bool,
    },
    EventsLagged {
        count: u64,
    },
}

impl EventKind {
    pub fn name(&self) -> &'static str {
        match self {
            Self::AppStarted => "app.started",
            Self::AppQuitting => "app.quitting",
            Self::ConfigReloaded { .. } => "config.reloaded",
            Self::SettingsChanged { .. } => "settings.changed",
            Self::ThemeChanged { .. } => "theme.changed",
            Self::SpaceSwitched => "space.switched",
            Self::WorkspaceProjectOpened { .. } => "workspace.project_opened",
            Self::TabCreated { .. } => "tab.created",
            Self::TabClosed { .. } => "tab.closed",
            Self::TabFocused { .. } => "tab.focused",
            Self::TabRenamed { .. } => "tab.renamed",
            Self::PaneCreated { .. } => "pane.created",
            Self::PaneClosed { .. } => "pane.closed",
            Self::PaneFocused { .. } => "pane.focused",
            Self::PaneRenamed { .. } => "pane.renamed",
            Self::TerminalCwdChanged { .. } => "terminal.cwd_changed",
            Self::TerminalTitleChanged { .. } => "terminal.title_changed",
            Self::TerminalBell => "terminal.bell",
            Self::TerminalCommandStarted => "terminal.command_started",
            Self::TerminalCommandFinished { .. } => "terminal.command_finished",
            Self::TerminalExited { .. } => "terminal.exited",
            Self::TerminalProcessChanged { .. } => "terminal.process_changed",
            Self::TerminalNotification { .. } => "terminal.notification",
            Self::AgentStatusChanged { .. } => "agent.status_changed",
            Self::AgentSessionReported { .. } => "agent.session_reported",
            Self::SshConnected { .. } => "ssh.connected",
            Self::SshDisconnected { .. } => "ssh.disconnected",
            Self::TransferFinished { .. } => "transfer.finished",
            Self::EventsLagged { .. } => "events.lagged",
        }
    }

    fn payload(&self) -> Value {
        match self {
            Self::ConfigReloaded { keys } | Self::SettingsChanged { keys } => json!({"keys": keys}),
            Self::ThemeChanged { id, appearance } => json!({"id": id, "appearance": appearance}),
            Self::WorkspaceProjectOpened { root } => json!({"root": root}),
            Self::TabCreated { kind, label }
            | Self::TabClosed { kind, label }
            | Self::TabFocused { kind, label } => json!({"kind": kind, "label": label}),
            Self::TabRenamed { kind, label } => json!({"kind": kind, "label": label}),
            Self::PaneCreated { kind }
            | Self::PaneClosed { kind }
            | Self::PaneFocused { kind }
            | Self::PaneRenamed { kind } => json!({"kind": kind}),
            Self::TerminalCwdChanged { cwd } => json!({"cwd": cwd}),
            Self::TerminalTitleChanged { title } => json!({"title": title}),
            Self::TerminalCommandFinished {
                exit_code,
                duration_ms,
            } => {
                json!({"exit_code": exit_code, "duration_ms": duration_ms})
            }
            Self::TerminalExited { exit_code } => json!({"exit_code": exit_code}),
            Self::TerminalProcessChanged { name } => json!({"name": name}),
            Self::TerminalNotification { title, body } => json!({"title": title, "body": body}),
            Self::AgentStatusChanged { agent, status } => json!({"agent": agent, "status": status}),
            Self::AgentSessionReported { agent } => json!({"agent": agent}),
            Self::SshConnected { host_id } | Self::SshDisconnected { host_id } => {
                json!({"host_id": host_id})
            }
            Self::TransferFinished { job_id, ok } => json!({"job_id": job_id, "ok": ok}),
            Self::EventsLagged { count } => json!({"count": count}),
            Self::AppStarted
            | Self::AppQuitting
            | Self::SpaceSwitched
            | Self::TerminalBell
            | Self::TerminalCommandStarted => Value::Null,
        }
    }

    pub fn into_event(self, identity: EventIdentity) -> AutomationEvent {
        let event_type = self.name().to_owned();
        let data = self.payload();
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        AutomationEvent {
            event_type,
            time,
            identity,
            data,
        }
    }
}

pub fn catalog() -> Vec<EventDescriptor> {
    let rows: &[(&str, Value)] = &[
        ("app.started", json!({})),
        ("app.quitting", json!({})),
        (
            "config.reloaded",
            json!({"keys":{"type":"array","items":{"type":"string"}}}),
        ),
        (
            "settings.changed",
            json!({"keys":{"type":"array","items":{"type":"string"}}}),
        ),
        (
            "theme.changed",
            json!({"id":{"type":"string"},"appearance":{"type":"string"}}),
        ),
        ("space.switched", json!({})),
        (
            "workspace.project_opened",
            json!({"root":{"type":["string","null"]}}),
        ),
        (
            "tab.created",
            json!({"kind":{"type":"string"},"label":{"type":["string","null"]}}),
        ),
        (
            "tab.closed",
            json!({"kind":{"type":"string"},"label":{"type":["string","null"]}}),
        ),
        (
            "tab.focused",
            json!({"kind":{"type":"string"},"label":{"type":["string","null"]}}),
        ),
        (
            "tab.renamed",
            json!({"kind":{"type":"string"},"label":{"type":"string"}}),
        ),
        ("pane.created", json!({"kind":{"type":"string"}})),
        ("pane.closed", json!({"kind":{"type":"string"}})),
        ("pane.focused", json!({"kind":{"type":"string"}})),
        ("pane.renamed", json!({"kind":{"type":"string"}})),
        ("terminal.cwd_changed", json!({"cwd":{"type":"string"}})),
        ("terminal.title_changed", json!({"title":{"type":"string"}})),
        ("terminal.bell", json!({})),
        ("terminal.command_started", json!({})),
        (
            "terminal.command_finished",
            json!({"exit_code":{"type":["integer","null"]},"duration_ms":{"type":["integer","null"]}}),
        ),
        (
            "terminal.exited",
            json!({"exit_code":{"type":["integer","null"]}}),
        ),
        (
            "terminal.process_changed",
            json!({"name":{"type":["string","null"]}}),
        ),
        (
            "terminal.notification",
            json!({"title":{"type":"string"},"body":{"type":"string"}}),
        ),
        (
            "agent.status_changed",
            json!({"agent":{"type":"string"},"status":{"type":"string"}}),
        ),
        ("agent.session_reported", json!({"agent":{"type":"string"}})),
        ("ssh.connected", json!({"host_id":{"type":"string"}})),
        ("ssh.disconnected", json!({"host_id":{"type":"string"}})),
        (
            "transfer.finished",
            json!({"job_id":{"type":"string"},"ok":{"type":"boolean"}}),
        ),
        (
            "events.lagged",
            json!({"count":{"type":"integer","minimum":1}}),
        ),
    ];
    rows.iter()
        .map(|(name, payload_properties)| EventDescriptor {
            name: (*name).to_owned(),
            version: 1,
            schema: json!({
                "type":"object",
                "properties":{
                    "type":{"const":name},
                    "time":{"type":"integer","minimum":0},
                    "space":{"type":"string"},
                    "tab":{"type":"string"},
                    "pane":{"type":"string"},
                    "data":{
                        "type":"object",
                        "properties":payload_properties,
                        "required":payload_properties.as_object().map(|properties| properties.keys().collect::<Vec<_>>()).unwrap_or_default(),
                        "additionalProperties":false
                    }
                },
                "required":["type","time"],
                "additionalProperties":false
            }),
        })
        .collect()
}

#[derive(Clone, Default)]
pub struct EventHub(Arc<HubInner>);

#[derive(Default)]
struct HubInner {
    subscribers: Mutex<Vec<Subscriber>>,
    publish_lagged: AtomicU64,
}

struct Subscriber {
    filter: Option<BTreeSet<String>>,
    sender: SyncSender<AutomationEvent>,
    lagged: u64,
}

pub struct EventSubscription(Receiver<AutomationEvent>);

impl EventSubscription {
    pub fn try_recv(&self) -> Result<AutomationEvent, TryRecvError> {
        self.0.try_recv()
    }

    pub fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<AutomationEvent, std::sync::mpsc::RecvTimeoutError> {
        self.0.recv_timeout(timeout)
    }
}

pub trait EventSink: Send + Sync {
    fn publish(&self, event: EventKind, identity: EventIdentity);
}

impl EventHub {
    pub fn subscribe<I, S>(&self, names: Option<I>, capacity: usize) -> Option<EventSubscription>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        if capacity == 0 || capacity > MAX_SUBSCRIBER_CAPACITY {
            return None;
        }
        let (sender, receiver) = sync_channel(capacity);
        let filter = names.map(|iter| iter.into_iter().map(Into::into).collect());
        if let Ok(mut subscribers) = self.0.subscribers.lock() {
            subscribers.push(Subscriber {
                filter,
                sender,
                lagged: 0,
            });
            Some(EventSubscription(receiver))
        } else {
            None
        }
    }

    pub fn publish(&self, event: EventKind, identity: EventIdentity) {
        let name = event.name().to_owned();
        let event = event.into_event(identity);
        let mut subscribers = match self.0.subscribers.try_lock() {
            Ok(subscribers) => subscribers,
            Err(TryLockError::WouldBlock) => {
                self.0.publish_lagged.fetch_add(1, Ordering::Relaxed);
                return;
            }
            Err(TryLockError::Poisoned(_)) => return,
        };
        let contended_lag = self.0.publish_lagged.swap(0, Ordering::Relaxed);
        subscribers.retain_mut(|subscriber| {
            subscriber.lagged = subscriber.lagged.saturating_add(contended_lag);
            if subscriber
                .filter
                .as_ref()
                .is_some_and(|filter| !filter.contains(&name))
            {
                return true;
            }
            if subscriber.lagged > 0 {
                let marker = EventKind::EventsLagged {
                    count: subscriber.lagged,
                }
                .into_event(event.identity.clone());
                match subscriber.sender.try_send(marker) {
                    Ok(()) => subscriber.lagged = 0,
                    Err(TrySendError::Full(_)) => {
                        subscriber.lagged = subscriber.lagged.saturating_add(1);
                        return true;
                    }
                    Err(TrySendError::Disconnected(_)) => return false,
                }
            }
            match subscriber.sender.try_send(event.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => {
                    subscriber.lagged = subscriber.lagged.saturating_add(1);
                    true
                }
                Err(TrySendError::Disconnected(_)) => false,
            }
        });
    }
}

impl EventSink for EventHub {
    fn publish(&self, event: EventKind, identity: EventIdentity) {
        EventHub::publish(self, event, identity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_unique_versioned_names_and_envelope_requirements() {
        let entries = catalog();
        let names: BTreeSet<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names.len(), entries.len());
        assert_eq!(entries.len(), 29);
        assert!(entries
            .iter()
            .all(|entry| entry.version == 1 && entry.schema["type"] == "object"));
        assert!(entries.iter().all(|entry| {
            entry.schema["required"].as_array().is_some_and(|required| {
                required.iter().any(|field| field == "type")
                    && required.iter().any(|field| field == "time")
            })
        }));
        assert!(entries
            .iter()
            .any(|entry| entry.name == "terminal.cwd_changed"));
        assert!(entries.iter().any(|entry| entry.name == "events.lagged"));
    }

    #[test]
    fn every_public_event_kind_has_a_catalog_descriptor() {
        let kinds = vec![
            EventKind::AppStarted,
            EventKind::AppQuitting,
            EventKind::ConfigReloaded { keys: vec![] },
            EventKind::SettingsChanged { keys: vec![] },
            EventKind::ThemeChanged {
                id: String::new(),
                appearance: String::new(),
            },
            EventKind::SpaceSwitched,
            EventKind::WorkspaceProjectOpened { root: None },
            EventKind::TabCreated {
                kind: String::new(),
                label: None,
            },
            EventKind::TabClosed {
                kind: String::new(),
                label: None,
            },
            EventKind::TabFocused {
                kind: String::new(),
                label: None,
            },
            EventKind::TabRenamed {
                kind: String::new(),
                label: String::new(),
            },
            EventKind::PaneCreated {
                kind: String::new(),
            },
            EventKind::PaneClosed {
                kind: String::new(),
            },
            EventKind::PaneFocused {
                kind: String::new(),
            },
            EventKind::PaneRenamed {
                kind: String::new(),
            },
            EventKind::TerminalCwdChanged { cwd: String::new() },
            EventKind::TerminalTitleChanged {
                title: String::new(),
            },
            EventKind::TerminalBell,
            EventKind::TerminalCommandStarted,
            EventKind::TerminalCommandFinished {
                exit_code: None,
                duration_ms: None,
            },
            EventKind::TerminalExited { exit_code: None },
            EventKind::TerminalProcessChanged { name: None },
            EventKind::TerminalNotification {
                title: String::new(),
                body: String::new(),
            },
            EventKind::AgentStatusChanged {
                agent: String::new(),
                status: String::new(),
            },
            EventKind::AgentSessionReported {
                agent: String::new(),
            },
            EventKind::SshConnected {
                host_id: String::new(),
            },
            EventKind::SshDisconnected {
                host_id: String::new(),
            },
            EventKind::TransferFinished {
                job_id: String::new(),
                ok: false,
            },
            EventKind::EventsLagged { count: 1 },
        ];
        let descriptors: std::collections::HashMap<_, _> = catalog()
            .into_iter()
            .map(|descriptor| (descriptor.name.clone(), descriptor))
            .collect();
        assert_eq!(kinds.len(), descriptors.len());
        for kind in kinds {
            let event_name = kind.name();
            let descriptor = descriptors
                .get(event_name)
                .unwrap_or_else(|| panic!("missing descriptor for {event_name}"));
            let event = kind.into_event(EventIdentity::default());
            let payload_fields: BTreeSet<_> = event
                .data
                .as_object()
                .into_iter()
                .flat_map(|payload| payload.keys().map(String::as_str))
                .collect();
            let schema_fields: BTreeSet<_> = descriptor.schema["properties"]["data"]["properties"]
                .as_object()
                .into_iter()
                .flat_map(|properties| properties.keys().map(String::as_str))
                .collect();
            assert_eq!(payload_fields, schema_fields, "{event_name} payload fields");
            let required_fields: BTreeSet<_> = descriptor.schema["properties"]["data"]["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(
                payload_fields, required_fields,
                "{event_name} required fields"
            );
        }
    }

    #[test]
    fn unknown_filters_are_valid_and_nonmatching() {
        let hub = EventHub::default();
        let sub = hub
            .subscribe(Some(["future.event"]), 2)
            .expect("valid capacity");
        hub.publish(EventKind::AppStarted, EventIdentity::default());
        assert!(matches!(sub.try_recv(), Err(TryRecvError::Empty)));
    }

    #[test]
    fn subscription_capacity_is_bounded() {
        let hub = EventHub::default();
        assert!(hub.subscribe(None::<Vec<String>>, 0).is_none());
        assert!(hub
            .subscribe(None::<Vec<String>>, MAX_SUBSCRIBER_CAPACITY + 1)
            .is_none());
        assert!(hub
            .subscribe(None::<Vec<String>>, MAX_SUBSCRIBER_CAPACITY)
            .is_some());
    }

    #[test]
    fn overflow_is_nonblocking_and_reports_lost_events() {
        let hub = EventHub::default();
        let sub = hub
            .subscribe(None::<Vec<String>>, 1)
            .expect("valid capacity");
        hub.publish(EventKind::AppStarted, EventIdentity::default());
        hub.publish(EventKind::AppQuitting, EventIdentity::default());
        assert_eq!(
            sub.try_recv().expect("first event").event_type,
            "app.started"
        );
        hub.publish(EventKind::TerminalBell, EventIdentity::default());
        let marker = sub.try_recv().expect("lag marker");
        assert_eq!(marker.event_type, "events.lagged");
        assert_eq!(marker.data["count"], 1);
    }

    #[test]
    fn payload_contract_does_not_accept_clipboard_or_resume_command_fields() {
        let event = EventKind::TerminalCommandStarted.into_event(EventIdentity::default());
        let encoded = serde_json::to_value(event).expect("serializes");
        assert!(encoded.get("clipboard").is_none());
        assert!(encoded.get("resume_command").is_none());
        assert!(encoded.get("command").is_none());
    }
}

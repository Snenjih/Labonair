// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Versioned, editor-owned view/session persistence.
//!
//! Workspace owns the outer tab/session envelope. This module owns the data
//! inside one editor tab: view state, selections, folds, search, split
//! metadata, and an explicitly recoverable unsaved buffer. The codec is pure
//! so filesystem adapters can load and save bytes off the GPUI thread.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{FoldRange, SearchQuery, SelectionSet};

pub const EDITOR_SESSION_SCHEMA_VERSION: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EditorSessionId(String);

impl EditorSessionId {
    pub fn new(value: impl Into<String>) -> Option<Self> {
        let value = value.into();
        (!value.is_empty() && value.len() <= 256).then_some(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for EditorSessionId {
    fn default() -> Self {
        Self("editor".into())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorViewSession {
    pub group_id: u64,
    #[serde(default)]
    pub scroll_top: usize,
    #[serde(default)]
    pub scroll_left: usize,
    #[serde(default)]
    pub folds: Vec<FoldRange>,
    #[serde(default)]
    pub selections: SelectionSet,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsavedBufferRecovery {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSessionSnapshot {
    pub schema_version: u32,
    pub session_id: EditorSessionId,
    pub file_path: Option<String>,
    #[serde(default)]
    pub language: String,
    /// The focused group. Panes are placed by the Workspace (ADR 0002), so an
    /// editor snapshot carries exactly one view; payloads written before that
    /// (with a `splitTree` and several views) are collapsed to this view.
    #[serde(default)]
    pub active_group: u64,
    #[serde(default)]
    pub views: Vec<EditorViewSession>,
    #[serde(default)]
    pub search: Option<SearchQuery>,
    #[serde(default)]
    pub recovery: Option<UnsavedBufferRecovery>,
}

impl EditorSessionSnapshot {
    pub fn new(id: EditorSessionId, file_path: Option<String>) -> Self {
        Self {
            schema_version: EDITOR_SESSION_SCHEMA_VERSION,
            session_id: id,
            file_path,
            language: String::new(),
            active_group: 1,
            views: vec![EditorViewSession {
                group_id: 1,
                scroll_top: 0,
                scroll_left: 0,
                folds: Vec::new(),
                selections: SelectionSet::default(),
            }],
            search: None,
            recovery: None,
        }
    }

    pub fn normalized(mut self) -> Result<Self, PersistenceError> {
        if self.schema_version != EDITOR_SESSION_SCHEMA_VERSION {
            return Err(PersistenceError::UnsupportedVersion(self.schema_version));
        }
        if self.session_id.as_str().is_empty() {
            return Err(PersistenceError::Invalid("empty session id".into()));
        }
        if self.active_group == 0 {
            self.active_group = 1;
        }
        // Splits moved to the Workspace pane tree: keep only the focused
        // group's view so an old multi-group payload opens in one pane.
        let focused = self.active_group;
        let keep = self
            .views
            .iter()
            .position(|view| view.group_id == focused)
            .or(if self.views.is_empty() { None } else { Some(0) });
        self.views = keep
            .map(|at| vec![self.views.swap_remove(at)])
            .unwrap_or_default();
        if let Some(view) = self.views.first() {
            self.active_group = view.group_id;
        }
        if self.views.is_empty() {
            self.views.push(EditorViewSession {
                group_id: self.active_group,
                scroll_top: 0,
                scroll_left: 0,
                folds: Vec::new(),
                selections: SelectionSet::default(),
            });
        }
        for view in &mut self.views {
            view.folds.retain(|fold| fold.start_line < fold.end_line);
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PersistenceError {
    Invalid(String),
    UnsupportedVersion(u32),
    Corrupt(String),
}

impl fmt::Display for PersistenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(f, "invalid editor session: {message}"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported editor session schema version {version}")
            }
            Self::Corrupt(message) => write!(f, "corrupt editor session: {message}"),
        }
    }
}

impl std::error::Error for PersistenceError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorPersistenceEvent {
    Loaded,
    Corrupt { reason: String },
    Saved,
}

pub trait EditorSessionStore {
    fn load(&self, id: &EditorSessionId)
        -> Result<Option<EditorSessionSnapshot>, PersistenceError>;
    fn save(
        &mut self,
        snapshot: &EditorSessionSnapshot,
    ) -> Result<EditorPersistenceEvent, PersistenceError>;
}

pub fn decode_session(
    bytes: &[u8],
) -> Result<(EditorSessionSnapshot, EditorPersistenceEvent), PersistenceError> {
    // A record without `schemaVersion` (the pre-v2 path-only shape) fails to
    // deserialize and is reported as corrupt.
    let snapshot: EditorSessionSnapshot = serde_json::from_slice(bytes)
        .map_err(|error| PersistenceError::Corrupt(error.to_string()))?;
    Ok((snapshot.normalized()?, EditorPersistenceEvent::Loaded))
}

pub fn encode_session(snapshot: &EditorSessionSnapshot) -> Result<Vec<u8>, PersistenceError> {
    let snapshot = snapshot.clone().normalized()?;
    serde_json::to_vec_pretty(&snapshot)
        .map_err(|error| PersistenceError::Invalid(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_session_round_trips_view_state() {
        let id = EditorSessionId::new("tab-1").expect("valid id");
        let mut snapshot = EditorSessionSnapshot::new(id, Some("/tmp/main.rs".into()));
        snapshot.views[0].scroll_top = 42;
        snapshot.views[0].folds = vec![FoldRange::new(2, 8).expect("fold")];
        let encoded = encode_session(&snapshot).expect("encode");
        let (decoded, event) = decode_session(&encoded).expect("decode");
        assert_eq!(decoded, snapshot);
        assert_eq!(event, EditorPersistenceEvent::Loaded);
    }

    #[test]
    fn corrupt_records_are_rejected_without_a_fallback_write() {
        let error = decode_session(b"not json").expect_err("corruption must be visible");
        assert!(matches!(error, PersistenceError::Corrupt(_)));
    }

    #[test]
    fn unsupported_versions_are_rejected() {
        let json = format!(
            r#"{{"schemaVersion":{},"sessionId":"x"}}"#,
            EDITOR_SESSION_SCHEMA_VERSION + 1
        );
        assert!(matches!(
            decode_session(json.as_bytes()),
            Err(PersistenceError::UnsupportedVersion(_))
        ));
    }
}

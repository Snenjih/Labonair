// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Local, bounded command-palette usage profile.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use labonair_command_palette_core::{canonical_action_name, CommandContext, CommandId};
use serde_json::{Map, Value};

use crate::smart_search::normalized_tokens;

const FORMAT_VERSION: u64 = 1;
const MAX_QUERY_ASSOCIATIONS: usize = 500;
const RETENTION_MS: i64 = 90 * 24 * 60 * 60 * 1_000;
const HALF_LIFE_MS: f64 = 30.0 * 24.0 * 60.0 * 60.0 * 1_000.0;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LearningProfile {
    commands: Vec<CommandUsage>,
    queries: Vec<QueryUsage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CommandUsage {
    id: String,
    context: Option<String>,
    selection_count: u32,
    last_selected_unix_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct QueryUsage {
    query: String,
    tokens: Vec<String>,
    id: String,
    context: Option<String>,
    selection_count: u32,
    last_selected_unix_ms: i64,
}

impl LearningProfile {
    pub(crate) fn record(
        &mut self,
        id: CommandId,
        query: &str,
        context: Option<CommandContext>,
        now: i64,
    ) {
        let id = id.action_name().to_string();
        let context = context.map(context_slug).map(str::to_string);
        if let Some(usage) = self
            .commands
            .iter_mut()
            .find(|usage| usage.id == id && usage.context == context)
        {
            usage.selection_count = usage.selection_count.saturating_add(1);
            usage.last_selected_unix_ms = now;
        } else {
            self.commands.push(CommandUsage {
                id: id.clone(),
                context: context.clone(),
                selection_count: 1,
                last_selected_unix_ms: now,
            });
        }

        let tokens = normalized_tokens(query);
        let normalized = tokens.join(" ");
        if !normalized.is_empty() && normalized.chars().count() <= 128 && tokens.len() <= 8 {
            if let Some(usage) = self.queries.iter_mut().find(|usage| {
                usage.query == normalized && usage.id == id && usage.context == context
            }) {
                usage.selection_count = usage.selection_count.saturating_add(1);
                usage.last_selected_unix_ms = now;
            } else {
                self.queries.push(QueryUsage {
                    query: normalized,
                    tokens,
                    id,
                    context,
                    selection_count: 1,
                    last_selected_unix_ms: now,
                });
            }
        }
        self.prune(now);
    }

    pub(crate) fn boosts(
        &self,
        ids: &[CommandId],
        query_tokens: &[String],
        context: Option<CommandContext>,
        now: i64,
    ) -> HashMap<&'static str, f64> {
        let active: HashSet<&str> = ids.iter().map(|id| id.action_name()).collect();
        let mut boosts: HashMap<&'static str, f64> = HashMap::new();
        for usage in &self.commands {
            if !active.contains(usage.id.as_str()) {
                continue;
            }
            let strength = context_strength(usage.context.as_deref(), context);
            if strength == 0.0 {
                continue;
            }
            *boosts.entry(static_id(ids, &usage.id)).or_default() +=
                usage_weight(usage.selection_count, usage.last_selected_unix_ms, now)
                    * 10.0
                    * strength;
        }

        if !query_tokens.is_empty() {
            let mut exact: HashMap<&'static str, f64> = HashMap::new();
            let mut overlap: HashMap<&'static str, f64> = HashMap::new();
            for usage in &self.queries {
                if !active.contains(usage.id.as_str()) {
                    continue;
                }
                let strength = context_strength(usage.context.as_deref(), context);
                if strength == 0.0 {
                    continue;
                }
                let id = static_id(ids, &usage.id);
                let weight = usage_weight(usage.selection_count, usage.last_selected_unix_ms, now)
                    * 15.0
                    * strength;
                if usage.tokens == query_tokens {
                    exact
                        .entry(id)
                        .and_modify(|score| *score = score.max(weight))
                        .or_insert(weight);
                } else if let Some(similarity) = jaccard(&usage.tokens, query_tokens) {
                    if similarity >= 0.5 {
                        let score = weight * similarity;
                        overlap
                            .entry(id)
                            .and_modify(|best| *best = best.max(score))
                            .or_insert(score);
                    }
                }
            }
            for id in ids {
                let name = id.action_name();
                let association = exact
                    .get(name)
                    .or_else(|| overlap.get(name))
                    .copied()
                    .unwrap_or(0.0);
                *boosts.entry(name).or_default() += association;
            }
        }
        for score in boosts.values_mut() {
            *score = score.clamp(0.0, 60.0);
        }
        boosts
    }

    pub(crate) fn retain_ids(&mut self, ids: &[CommandId]) -> bool {
        let active: HashSet<&str> = ids.iter().map(|id| id.action_name()).collect();
        let command_count = self.commands.len();
        let query_count = self.queries.len();
        self.commands
            .retain(|usage| active.contains(usage.id.as_str()));
        self.queries
            .retain(|usage| active.contains(usage.id.as_str()));
        self.commands.len() != command_count || self.queries.len() != query_count
    }

    fn prune(&mut self, now: i64) {
        let cutoff = now.saturating_sub(RETENTION_MS);
        self.commands
            .retain(|usage| usage.last_selected_unix_ms >= cutoff);
        self.queries
            .retain(|usage| usage.last_selected_unix_ms >= cutoff);
        if self.queries.len() > MAX_QUERY_ASSOCIATIONS {
            self.queries
                .sort_by_key(|usage| usage.last_selected_unix_ms);
            self.queries
                .drain(..self.queries.len() - MAX_QUERY_ASSOCIATIONS);
        }
    }

    pub(crate) fn from_json(raw: &str, now: i64) -> Self {
        let Ok(root) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };
        if root.get("version").and_then(Value::as_u64) != Some(FORMAT_VERSION) {
            return Self::default();
        }
        let Some(commands) = root
            .get("commands")
            .and_then(Value::as_array)
            .and_then(|values| values.iter().map(parse_command_usage).collect())
        else {
            return Self::default();
        };
        let Some(queries) = root
            .get("queries")
            .and_then(Value::as_array)
            .and_then(|values| values.iter().map(parse_query_usage).collect())
        else {
            return Self::default();
        };
        let mut profile = Self { commands, queries };
        profile.prune(now);
        profile
    }

    pub(crate) fn to_json(&self) -> Result<String, serde_json::Error> {
        let commands = self.commands.iter().map(|usage| {
            let mut value = Map::new();
            value.insert("id".into(), Value::String(usage.id.clone()));
            insert_context(&mut value, usage.context.as_deref());
            value.insert("selection_count".into(), Value::from(usage.selection_count));
            value.insert(
                "last_selected_unix_ms".into(),
                Value::from(usage.last_selected_unix_ms),
            );
            Value::Object(value)
        });
        let queries = self.queries.iter().map(|usage| {
            let mut value = Map::new();
            value.insert("query".into(), Value::String(usage.query.clone()));
            value.insert("id".into(), Value::String(usage.id.clone()));
            insert_context(&mut value, usage.context.as_deref());
            value.insert("selection_count".into(), Value::from(usage.selection_count));
            value.insert(
                "last_selected_unix_ms".into(),
                Value::from(usage.last_selected_unix_ms),
            );
            Value::Object(value)
        });
        serde_json::to_string(&serde_json::json!({
            "version": FORMAT_VERSION,
            "commands": commands.collect::<Vec<_>>(),
            "queries": queries.collect::<Vec<_>>(),
        }))
    }
}

fn static_id(ids: &[CommandId], name: &str) -> &'static str {
    ids.iter()
        .find(|id| id.action_name() == name)
        .map(|id| id.action_name())
        .unwrap_or("")
}

fn usage_weight(count: u32, timestamp: i64, now: i64) -> f64 {
    let age = now.saturating_sub(timestamp).max(0) as f64;
    f64::from(count.min(15) + 1).log2() * 2.0_f64.powf(-age / HALF_LIFE_MS)
}

fn context_strength(stored: Option<&str>, active: Option<CommandContext>) -> f64 {
    match (stored, active) {
        (None, Some(_)) => 0.5,
        (None, None) => 1.0,
        (Some(stored), Some(active)) if stored == context_slug(active) => 1.0,
        _ => 0.0,
    }
}

fn jaccard(left: &[String], right: &[String]) -> Option<f64> {
    if left.is_empty() || right.is_empty() {
        return None;
    }
    let left: HashSet<&str> = left.iter().map(String::as_str).collect();
    let right: HashSet<&str> = right.iter().map(String::as_str).collect();
    let intersection = left.intersection(&right).count();
    let union = left.union(&right).count();
    (union > 0).then_some(intersection as f64 / union as f64)
}

fn context_slug(context: CommandContext) -> &'static str {
    match context {
        CommandContext::Terminal => "terminal",
        CommandContext::Editor => "editor",
        CommandContext::EditorVim => "editor-vim",
        CommandContext::EditorHelix => "editor-helix",
        CommandContext::EditorSnippetNext => "editor-snippet-next",
        CommandContext::EditorSnippetPrevious => "editor-snippet-previous",
        CommandContext::CallHierarchyPicker => "call-hierarchy-picker",
        CommandContext::Preview => "preview",
        CommandContext::Diff => "diff",
        CommandContext::Sftp => "sftp",
        CommandContext::Home => "home",
        CommandContext::SshTerminal => "ssh-terminal",
        CommandContext::Pane => "pane",
    }
}

/// Read the stored command id, rewriting legacy names (ADR 0029) to the
/// current id so history survives renames; owner-defined ids pass through.
fn persisted_id(value: &Value) -> Option<String> {
    let id = value.get("id")?.as_str()?;
    if id.is_empty() {
        return None;
    }
    Some(canonical_action_name(id).unwrap_or(id).to_string())
}

fn parse_command_usage(value: &Value) -> Option<CommandUsage> {
    let id = persisted_id(value)?;
    let selection_count = value.get("selection_count")?.as_u64()?.min(u32::MAX as u64) as u32;
    if selection_count == 0 {
        return None;
    }
    let last_selected_unix_ms = value.get("last_selected_unix_ms")?.as_i64()?;
    Some(CommandUsage {
        id,
        context: parse_context(value)?,
        selection_count,
        last_selected_unix_ms,
    })
}

fn parse_query_usage(value: &Value) -> Option<QueryUsage> {
    let query = value.get("query")?.as_str()?.to_string();
    let tokens = normalized_tokens(&query);
    if query.chars().count() > 128 || tokens.is_empty() || tokens.len() > 8 {
        return None;
    }
    if query != tokens.join(" ") {
        return None;
    }
    let id = persisted_id(value)?;
    let selection_count = value.get("selection_count")?.as_u64()?.min(u32::MAX as u64) as u32;
    if selection_count == 0 {
        return None;
    }
    let last_selected_unix_ms = value.get("last_selected_unix_ms")?.as_i64()?;
    Some(QueryUsage {
        query,
        tokens,
        id,
        context: parse_context(value)?,
        selection_count,
        last_selected_unix_ms,
    })
}

fn parse_context(value: &Value) -> Option<Option<String>> {
    match value.get("context") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(context)) if is_valid_context_slug(context) => {
            Some(Some(context.clone()))
        }
        _ => None,
    }
}

fn is_valid_context_slug(context: &str) -> bool {
    matches!(
        context,
        "terminal"
            | "editor"
            | "editor-vim"
            | "editor-helix"
            | "editor-snippet-next"
            | "editor-snippet-previous"
            | "call-hierarchy-picker"
            | "preview"
            | "diff"
            | "sftp"
            | "home"
            | "ssh-terminal"
            | "pane"
    )
}

fn insert_context(value: &mut Map<String, Value>, context: Option<&str>) {
    if let Some(context) = context {
        value.insert("context".into(), Value::String(context.to_string()));
    }
}

pub(crate) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_command_and_bounded_query_associations() {
        let mut profile = LearningProfile::default();
        profile.record(
            CommandId::Find,
            "Find symbols",
            Some(CommandContext::Editor),
            100,
        );
        profile.record(
            CommandId::Find,
            "FIND symbols!",
            Some(CommandContext::Editor),
            200,
        );
        assert_eq!(profile.commands[0].selection_count, 2);
        assert_eq!(profile.queries[0].query, "find symbols");
        assert_eq!(profile.queries[0].selection_count, 2);

        profile.record(CommandId::Find, &"a".repeat(129), None, 300);
        assert_eq!(
            profile
                .commands
                .iter()
                .map(|usage| usage.selection_count)
                .sum::<u32>(),
            3
        );
        assert_eq!(profile.queries.len(), 1);
    }

    #[test]
    fn uses_context_gates_exact_query_associations_and_recency() {
        let mut profile = LearningProfile::default();
        profile.record(
            CommandId::Find,
            "find symbol",
            Some(CommandContext::Editor),
            0,
        );
        let ids = [CommandId::Find, CommandId::OpenFile];
        let exact = profile.boosts(
            &ids,
            &["find".into(), "symbol".into()],
            Some(CommandContext::Editor),
            0,
        );
        let wrong_context = profile.boosts(
            &ids,
            &["find".into(), "symbol".into()],
            Some(CommandContext::Terminal),
            0,
        );
        assert!(exact[CommandId::Find.action_name()] > 0.0);
        assert_eq!(wrong_context[CommandId::Find.action_name()], 0.0);

        let aged = profile.boosts(
            &ids,
            &[],
            Some(CommandContext::Editor),
            30 * 24 * 60 * 60 * 1_000,
        );
        assert!(aged[CommandId::Find.action_name()] < exact[CommandId::Find.action_name()]);
    }

    #[test]
    fn versioned_json_round_trips_and_unsupported_data_degrades_cleanly() {
        let mut profile = LearningProfile::default();
        profile.record(
            CommandId::Find,
            "find symbol",
            Some(CommandContext::Editor),
            5,
        );
        let parsed = LearningProfile::from_json(&profile.to_json().unwrap(), 10);
        assert_eq!(parsed, profile);
        assert_eq!(
            LearningProfile::from_json("{\"version\":99}", 10),
            LearningProfile::default()
        );
        assert_eq!(
            LearningProfile::from_json("not json", 10),
            LearningProfile::default()
        );
        assert_eq!(
            LearningProfile::from_json(
                r#"{"version":1,"commands":[{"id":"search::Find","selection_count":1,"last_selected_unix_ms":5},{"id":"broken"}],"queries":[]}"#,
                10,
            ),
            LearningProfile::default()
        );
    }

    #[test]
    fn legacy_ids_in_history_load_as_the_new_ids() {
        let raw = r#"{"version":1,"commands":[{"id":"editor.add-cursor","selection_count":2,"last_selected_unix_ms":5}],"queries":[{"query":"cursor","id":"editor.add-cursor","selection_count":1,"last_selected_unix_ms":5}]}"#;
        let profile = LearningProfile::from_json(raw, 10);
        assert_eq!(profile.commands[0].id, "editor::AddCursor");
        assert_eq!(profile.queries[0].id, "editor::AddCursor");
        let boosts = profile.boosts(&[CommandId::new("editor::AddCursor")], &[], None, 10);
        assert!(boosts[CommandId::new("editor::AddCursor").action_name()] > 0.0);
        // Writing emits the new name only.
        assert!(!profile.to_json().unwrap().contains("editor.add-cursor"));
    }

    #[test]
    fn expires_old_records_and_bounds_query_associations() {
        let mut profile = LearningProfile::default();
        for index in 0..510 {
            profile.record(CommandId::Find, &format!("query {index}"), None, index);
        }
        assert_eq!(profile.queries.len(), MAX_QUERY_ASSOCIATIONS);
        profile.prune(RETENTION_MS + 1_000);
        assert!(profile.queries.is_empty());
        assert!(profile.commands.is_empty());
    }

    #[test]
    fn drops_usage_for_ids_absent_from_the_live_registry() {
        let mut profile = LearningProfile::default();
        profile.record(CommandId::Find, "find", None, 100);
        profile.record(CommandId::OpenFile, "open file", None, 100);

        assert!(profile.retain_ids(&[CommandId::Find]));
        assert_eq!(profile.commands.len(), 1);
        assert_eq!(profile.queries.len(), 1);
        assert!(!profile.retain_ids(&[CommandId::Find]));
    }
}

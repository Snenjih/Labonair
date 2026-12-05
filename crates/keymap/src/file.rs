// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `keymap.json` — parsing, layered merging and validation (T19-008).
//!
//! Pure data/logic, decoupled from the palette view's `CommandId`
//! on purpose (see `docs/architecture.md` §2 dependency rules: this crate must
//! not depend on the palette UI crate). The module-owned [`crate::adapter`]
//! supplies the command vocabulary and owner defaults; platform adapters turn
//! the resulting [`EffectiveBinding`]s into real `gpui::KeyBinding`s.
//!
//! File shape (a JSONC array of blocks):
//! ```jsonc
//! [
//!   { "context": "Workspace", "bindings": {
//!       "cmd-t": "tab::NewTerminal"
//!   }},
//!   { "context": "Editor", "bindings": { "cmd-f": "search::Toggle" } },
//!   { "bindings": { "cmd-w": null } }        // no context = always active;
//!                                             // `null` action = explicit unbind
//! ]
//! ```
//! A binding may also carry one string argument, written as a two-element
//! array: `"cmd-l": ["terminal::SendKeystroke", "ctrl-l"]`. Only the actions in
//! [`ARGUMENT_ACTIONS`] take one. Commands take an argument object instead,
//! `["namespace::Action", { ... }]`, checked against their schema (ADR 0034).
//!
//! A block with `"mode": "<name>"` only applies while that key mode is active,
//! and may set `"exclusive": true` to swallow unbound keys (ADR 0033).
//!
//! Chords need no bespoke parser: a keystrokes string is just passed through
//! space-joined to `gpui::KeyBinding::new`/`load`, which already splits it.

use labonair_command_palette_core::{
    canonical_action_name, is_runtime_action_name, ArgSchema, CommandDescriptor,
};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use crate::modes;

thread_local! {
    /// Last valid user document, retained when a later edit is malformed or
    /// structurally invalid. The keymap module owns this recovery state so
    /// adapters cannot accidentally restore platform defaults on a bad edit.
    static LAST_GOOD_USER: RefCell<KeymapFile> = RefCell::new(KeymapFile::default());
    static LAST_ISSUES: RefCell<Vec<ValidationIssue>> = const { RefCell::new(Vec::new()) };
}

/// Writes the argument's UTF-8 bytes straight to the focused terminal's PTY.
pub const TERMINAL_SEND_TEXT: &str = "terminal::SendText";
/// Feeds the argument, parsed as one keystroke, through the focused terminal's
/// normal key handling.
pub const TERMINAL_SEND_KEYSTROKE: &str = "terminal::SendKeystroke";
/// Actions that require a string argument in `keymap.json`. They are not
/// palette commands (a command needs a payload), so they are accepted here
/// instead of coming from the command registry.
pub const ARGUMENT_ACTIONS: [&str; 3] = [
    TERMINAL_SEND_TEXT,
    TERMINAL_SEND_KEYSTROKE,
    modes::ENTER_MODE,
];

/// One `{ context, bindings }` block in a keymap.json array.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeymapBlock {
    pub context: Option<String>,
    /// `None` action = explicit unbind (`"key": null`). Keys are unique per
    /// JSON object, so insertion order across the vec doesn't matter for
    /// correctness (only cross-block order, i.e. array order, does).
    pub bindings: Vec<(String, Option<String>)>,
    /// String argument of an argument-taking action, keyed by the binding's
    /// keystrokes (as written).
    pub args: BTreeMap<String, String>,
    /// Typed command arguments (`["ns::Action", {...}]`, ADR 0034), keyed
    /// like [`Self::args`].
    pub params: BTreeMap<String, Value>,
    /// Key mode the bindings belong to (ADR 0033); `None` = normal keymap.
    pub mode: Option<String>,
    /// Whether the block's mode swallows unbound keys; `None` = not stated.
    pub exclusive: Option<bool>,
}

/// A parsed `keymap.json` document.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeymapFile(pub Vec<KeymapBlock>);

/// Where an [`EffectiveBinding`] came from — shown as the binding's "source"
/// in the keymap management surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeybindSource {
    Default,
    /// Reserved for a future VS Code / JetBrains preset layer
    /// (`BaseKeymap`, not implemented by this task — see the task's
    /// `## Notizen`).
    BaseKeymap,
    User,
    /// Runtime-only bindings contributed by the active user `init.lua`.
    Script,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapParseError {
    pub message: String,
    /// 1-based line number, best-effort.
    pub line: usize,
}

/// Lossless user document used by the keymap management/editor surface.
///
/// `source` is authoritative for editing and persistence. Parsing and
/// validation are derived views; neither may replace the source text, so
/// comments, unknown actions, and malformed content remain recoverable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapDocument {
    pub source: String,
    pub parsed: Result<KeymapFile, KeymapParseError>,
    pub issues: Vec<ValidationIssue>,
}

impl KeymapDocument {
    /// Build a document from source text without discarding it on failure.
    pub fn from_source(source: impl Into<String>, known_actions: &BTreeSet<&str>) -> Self {
        let source = source.into();
        let parsed = parse_keymap_jsonc(&source);
        let issues = match &parsed {
            Ok(file) => validate_keymap(file, known_actions, &source),
            Err(error) => vec![ValidationIssue {
                message: error.message.clone(),
                line: error.line,
                severity: Severity::Error,
            }],
        };
        Self {
            source,
            parsed,
            issues,
        }
    }

    /// Add the argument diagnostics of [`validate_arguments`] (idempotent).
    pub fn check_arguments<'a>(
        &mut self,
        descriptors: impl IntoIterator<Item = &'a CommandDescriptor>,
    ) {
        if let Ok(file) = &self.parsed {
            for issue in validate_arguments(file, descriptors, &self.source) {
                if !self.issues.contains(&issue) {
                    self.issues.push(issue);
                }
            }
        }
    }

    /// Whether this document can safely become the active user layer.
    pub fn is_valid(&self) -> bool {
        self.parsed.is_ok()
            && self
                .issues
                .iter()
                .all(|issue| issue.severity != Severity::Error)
    }
}

/// Persist the user's raw keymap source without formatting or normalizing it.
/// The caller may intentionally save an invalid document while editing; the
/// runtime will keep using its last valid layer until the next valid reload.
pub fn save_user_keymap_document(source: &str) -> Result<PathBuf, String> {
    let path = ensure_user_keymap_file()?;
    std::fs::write(&path, source).map_err(|error| error.to_string())?;
    Ok(path)
}

/// Append one user override block while preserving the existing JSONC source.
/// Existing bindings for the same command/context are explicitly unbound
/// before the replacement is added, so a default or earlier user binding does
/// not remain active. The operation refuses malformed top-level documents;
/// those must be repaired in the raw editor first.
pub fn append_user_binding_override(
    source: &str,
    context: Option<&str>,
    old_bindings: &[String],
    action: &str,
    replacement: Option<&str>,
) -> Result<String, String> {
    let parsed = parse_keymap_jsonc(source)
        .map_err(|error| format!("cannot add a binding while keymap.json is invalid: {error}"))?;
    let Some(close) = source.rfind(']') else {
        return Err("keymap.json must be a top-level array".to_string());
    };
    if !source[close + 1..].trim().is_empty() {
        return Err("keymap.json has content after its top-level array".to_string());
    }

    let mut bindings = Vec::<(String, Option<String>)>::new();
    for old in old_bindings {
        if replacement.is_some_and(|new| normalize_chord(old) == normalize_chord(new)) {
            continue;
        }
        bindings.push((old.clone(), None));
    }
    if let Some(new) = replacement {
        bindings.push((new.to_string(), Some(action.to_string())));
    }
    if bindings.is_empty() {
        return Ok(source.to_string());
    }

    let context_json = context.map_or_else(
        || "".to_string(),
        |value| {
            format!(
                "\"context\": {}, ",
                serde_json::to_string(value).unwrap_or_default()
            )
        },
    );
    let binding_json = bindings
        .iter()
        .map(|(keystrokes, value)| {
            let key = serde_json::to_string(keystrokes).unwrap_or_default();
            let value = value
                .as_deref()
                .map(|value| serde_json::to_string(value).unwrap_or_default())
                .unwrap_or_else(|| "null".to_string());
            format!("{key}: {value}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let block = format!("{{ {context_json}\"bindings\": {{ {binding_json} }} }}");
    let separator = if parsed.0.is_empty() { "" } else { "," };
    let mut updated = String::with_capacity(source.len() + block.len() + 8);
    updated.push_str(&source[..close]);
    updated.push_str(separator);
    updated.push('\n');
    updated.push_str("  ");
    updated.push_str(&block);
    updated.push('\n');
    updated.push_str(&source[close..]);
    Ok(updated)
}

/// Remove every user override that binds — or explicitly unbinds — `action`
/// in `context`, leaving all other source text (comments, unrelated bindings)
/// untouched. This is the keymap surface's "Reset to default".
///
/// Matching is by resolved command identity, so a user file that used a
/// migration alias is still reset by its canonical command. A `"<chord>": null`
/// entry is removed when its chord matches one of `default_keystrokes`, which
/// is how an explicit user unbind of a shipped default is undone. A block that
/// would be left with no bindings is removed whole.
///
/// Returns the source unchanged when there is nothing to remove. Returns `Err`
/// — without proposing any write — when the document is malformed or the edit
/// would not round-trip; the caller then routes the user to the raw editor.
pub fn remove_user_binding_override(
    source: &str,
    context: Option<&str>,
    action: &str,
    default_keystrokes: &[String],
) -> Result<String, String> {
    parse_keymap_jsonc(source)
        .map_err(|error| format!("cannot reset a binding while keymap.json is invalid: {error}"))?;

    let ast = jsonc_parser::parse_to_ast(
        source,
        &jsonc_parser::CollectOptions::default(),
        &jsonc_parser::ParseOptions::default(),
    )
    .map_err(|error| error.to_string())?;
    let Some(jsonc_parser::ast::Value::Array(array)) = ast.value else {
        return Ok(source.to_string());
    };

    let canonical = |name: &str| -> String {
        labonair_command_palette_core::canonical_action_name(name)
            .unwrap_or(name)
            .to_owned()
    };
    let target = canonical(action);
    let wanted_context = context.map(str::to_string);
    let wanted_context = normalize_context(&wanted_context);
    let default_norm: Vec<String> = default_keystrokes
        .iter()
        .map(|chord| normalize_chord(chord))
        .collect();

    let mut removals: Vec<(usize, usize)> = Vec::new();
    for element in &array.elements {
        let jsonc_parser::ast::Value::Object(object) = element else {
            continue;
        };
        let element_context = object
            .properties
            .iter()
            .find(|prop| prop.name.as_str() == "context")
            .and_then(|prop| match &prop.value {
                jsonc_parser::ast::Value::StringLit(lit) => Some(lit.value.to_string()),
                _ => None,
            });
        // Mode blocks are edited by hand only; a command reset leaves them.
        let in_mode = object
            .properties
            .iter()
            .any(|prop| prop.name.as_str() == "mode");
        if in_mode || normalize_context(&element_context) != wanted_context {
            continue;
        }
        let Some(bindings_prop) = object
            .properties
            .iter()
            .find(|prop| prop.name.as_str() == "bindings")
        else {
            continue;
        };
        let jsonc_parser::ast::Value::Object(bindings) = &bindings_prop.value else {
            continue;
        };

        let matched: Vec<&jsonc_parser::ast::ObjectProp> = bindings
            .properties
            .iter()
            .filter(|prop| {
                let chord = prop.name.as_str();
                match &prop.value {
                    jsonc_parser::ast::Value::StringLit(lit) => {
                        canonical(lit.value.as_ref()) == target
                    }
                    jsonc_parser::ast::Value::Array(items) => matches!(
                        items.elements.first(),
                        Some(jsonc_parser::ast::Value::StringLit(lit))
                            if canonical(lit.value.as_ref()) == target
                    ),
                    jsonc_parser::ast::Value::NullKeyword(_) => {
                        default_norm.contains(&normalize_chord(chord))
                    }
                    _ => false,
                }
            })
            .collect();

        if matched.is_empty() {
            continue;
        }
        if matched.len() == bindings.properties.len() {
            removals.push((object.range.start, object.range.end));
        } else {
            for prop in matched {
                removals.push((prop.range.start, prop.range.end));
            }
        }
    }

    if removals.is_empty() {
        return Ok(source.to_string());
    }

    let updated = collapse_blank_lines(&splice_out(source, &mut removals));
    parse_keymap_jsonc(&updated).map_err(|error| {
        format!("automatic reset produced invalid keymap.json ({error}); edit the file directly")
    })?;
    Ok(updated)
}

/// Remove `ranges` (byte offsets into `source`), each expanded to also swallow
/// one adjacent list separator so the surrounding array/object stays valid.
/// `ranges` is sorted and overlap-merged in place.
fn splice_out(source: &str, ranges: &mut [(usize, usize)]) -> String {
    ranges.sort_by_key(|(start, _)| *start);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges.iter().copied() {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }

    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut pos = 0usize;
    for (start, end) in merged {
        let mut lo = start;
        let mut hi = end;
        let mut scan = hi;
        while scan < bytes.len() && bytes[scan].is_ascii_whitespace() {
            scan += 1;
        }
        if scan < bytes.len() && bytes[scan] == b',' {
            hi = scan + 1;
        } else {
            let mut back = lo;
            while back > 0 && bytes[back - 1].is_ascii_whitespace() {
                back -= 1;
            }
            if back > 0 && bytes[back - 1] == b',' {
                lo = back - 1;
            }
        }
        if lo > pos {
            out.push_str(&source[pos..lo]);
        }
        pos = hi.max(pos);
    }
    out.push_str(&source[pos..]);
    out
}

/// Collapse runs of blank lines left behind by [`splice_out`] to a single one;
/// every non-blank line is preserved byte-for-byte.
fn collapse_blank_lines(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut prev_blank = false;
    for line in source.split_inclusive('\n') {
        let blank = line.strip_suffix('\n').unwrap_or(line).trim().is_empty();
        if blank && prev_blank {
            continue;
        }
        prev_blank = blank;
        out.push_str(line);
    }
    out
}

impl std::fmt::Display for KeymapParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

fn line_at(text: &str, byte_offset: usize) -> usize {
    text[..byte_offset.min(text.len())].matches('\n').count() + 1
}

/// Best-effort line number for a diagnostic about `needle` (an action name or
/// keystroke string) — a plain substring search, matching the precision the
/// rest of the settings track uses for JSONC diagnostics (see
/// `SettingsStore::reload_user_layer`).
fn line_for_needle(text: &str, needle: &str) -> usize {
    text.find(needle).map_or(1, |idx| line_at(text, idx))
}

/// Parse a JSONC `keymap.json` document. A missing/empty file is not this
/// function's concern — callers treat "file absent" as `KeymapFile::default()`
/// before ever calling this.
pub fn parse_keymap_jsonc(text: &str) -> Result<KeymapFile, KeymapParseError> {
    let value = match jsonc_parser::parse_to_serde_value(text, &Default::default()) {
        Ok(v) => v,
        Err(e) => {
            return Err(KeymapParseError {
                message: e.message,
                line: line_at(text, e.range.start),
            });
        }
    };
    let Some(value) = value else {
        return Ok(KeymapFile::default());
    };
    let Value::Array(items) = value else {
        return Err(KeymapParseError {
            message: "keymap.json must be a top-level array".to_string(),
            line: 1,
        });
    };

    let mut blocks = Vec::with_capacity(items.len());
    for (i, item) in items.into_iter().enumerate() {
        let Value::Object(obj) = item else {
            return Err(KeymapParseError {
                message: format!("keymap block {i} must be an object"),
                line: 1,
            });
        };
        let context = match obj.get("context") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => {
                return Err(KeymapParseError {
                    message: format!("keymap block {i}: `context` must be a string or null"),
                    line: 1,
                });
            }
        };
        let mode = match obj.get("mode") {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) if modes::is_valid_mode_name(name) => Some(name.clone()),
            Some(_) => {
                return Err(KeymapParseError {
                    message: format!("keymap block {i}: `mode` must be a name of `a-z0-9_-`"),
                    line: line_for_needle(text, "\"mode\""),
                });
            }
        };
        let exclusive = match obj.get("exclusive") {
            None => None,
            Some(Value::Bool(value)) if mode.is_some() => Some(*value),
            Some(_) => {
                return Err(KeymapParseError {
                    message: format!(
                        "keymap block {i}: `exclusive` must be a boolean on a block with `mode`"
                    ),
                    line: line_for_needle(text, "\"exclusive\""),
                });
            }
        };
        let bindings_value = obj
            .get("bindings")
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default()));
        let Value::Object(bindings_obj) = bindings_value else {
            return Err(KeymapParseError {
                message: format!("keymap block {i}: `bindings` must be an object"),
                line: 1,
            });
        };
        let mut bindings = Vec::with_capacity(bindings_obj.len());
        let mut args = BTreeMap::new();
        let mut params = BTreeMap::new();
        for (key, val) in bindings_obj.into_iter() {
            let action = match val {
                Value::Null => None,
                Value::String(s) => Some(s),
                Value::Array(items) => match items.as_slice() {
                    [Value::String(action), Value::String(arg)] => {
                        args.insert(key.clone(), arg.clone());
                        Some(action.clone())
                    }
                    [Value::String(action), arg @ Value::Object(_)]
                        if action == modes::ENTER_MODE =>
                    {
                        args.insert(key.clone(), arg.to_string());
                        Some(action.clone())
                    }
                    [Value::String(action), arg @ Value::Object(_)]
                        if !ARGUMENT_ACTIONS.contains(&action.as_str())
                            && !modes::MODE_ACTIONS.contains(&action.as_str()) =>
                    {
                        params.insert(key.clone(), arg.clone());
                        Some(action.clone())
                    }
                    _ => {
                        return Err(KeymapParseError {
                            message: format!(
                                "keymap block {i}: binding `{key}` must be `[\"action\", \"argument\"]`"
                            ),
                            line: 1,
                        });
                    }
                },
                _ => {
                    return Err(KeymapParseError {
                        message: format!(
                            "keymap block {i}: binding `{key}` must be a string action name, `[action, argument]` or null"
                        ),
                        line: 1,
                    });
                }
            };
            bindings.push((key, action));
        }
        blocks.push(KeymapBlock {
            context,
            bindings,
            args,
            params,
            mode,
            exclusive,
        });
    }
    Ok(KeymapFile(blocks))
}

/// Canonicalise a single keystroke (`"shift-cmd-d"` == `"cmd-shift-d"`) —
/// used only for the merge/conflict comparison key, never for the value GPUI
/// actually binds (that stays the original author-written string).
fn normalize_keystroke(ks: &str) -> String {
    let mut parts: Vec<String> = ks
        .split('-')
        .filter(|p| !p.is_empty())
        .map(|p| p.to_lowercase())
        .collect();
    let key = if ks.ends_with("--") {
        parts.pop();
        "-".to_string()
    } else {
        parts.pop().unwrap_or_default()
    };
    let rank = |m: &str| match m {
        "ctrl" | "control" => 0,
        "alt" | "option" => 1,
        "shift" => 2,
        "cmd" | "super" | "platform" | "win" => 3,
        _ => 4,
    };
    parts.sort_by_key(|m| rank(m));
    parts.dedup();
    if parts.is_empty() {
        key
    } else {
        format!("{}-{}", parts.join("-"), key)
    }
}

/// Canonicalise a chord (space-separated keystrokes).
fn normalize_chord(chord: &str) -> String {
    chord
        .split_whitespace()
        .map(normalize_keystroke)
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_context(context: &Option<String>) -> String {
    context.as_deref().unwrap_or("").trim().to_string()
}

/// Identity of a binding across layers: mode, context, chord.
type BindingKey = (Option<String>, String, String);

fn binding_key(block: &KeymapBlock, keystrokes: &str) -> BindingKey {
    (
        block.mode.clone(),
        normalize_context(&block.context),
        normalize_chord(keystrokes),
    )
}

/// One resolved binding after layering — what actually gets bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveBinding {
    /// The author-written keystrokes string (chord-joined with spaces),
    /// unnormalized — this is what gets handed to `gpui::KeyBinding`.
    pub keystrokes: String,
    pub action: String,
    /// The string argument of an [`ARGUMENT_ACTIONS`] binding.
    pub arg: Option<String>,
    /// The argument object of a command binding.
    pub params: Option<Value>,
    pub context: Option<String>,
    pub source: KeybindSource,
    /// 1-based `init.lua` declaration line, when this binding came from Script.
    pub source_line: Option<usize>,
    /// Key mode the binding belongs to; `None` = normal keymap.
    pub mode: Option<String>,
    /// Whether [`Self::mode`] swallows unbound keys.
    pub exclusive: bool,
}

/// Layer `layers` in the given order (later layers override earlier ones),
/// keyed by `(mode, normalized context, normalized keystrokes)`. A `None` action in
/// a later layer removes a prior entry with the same key (`"key": null`
/// unbinds); it is a no-op if no prior entry existed. Order of the returned
/// vec follows first-appearance order across the layers.
pub fn merge_keymaps(layers: &[(KeybindSource, &KeymapFile)]) -> Vec<EffectiveBinding> {
    let mut order: Vec<BindingKey> = Vec::new();
    let mut map: HashMap<BindingKey, Option<EffectiveBinding>> = HashMap::new();
    let mut exclusive = HashMap::<&str, bool>::new();

    for (source, file) in layers {
        for block in &file.0 {
            if let (Some(mode), Some(value)) = (&block.mode, block.exclusive) {
                exclusive.insert(mode, value);
            }
            for (keystrokes, action) in &block.bindings {
                let key = binding_key(block, keystrokes);
                if !map.contains_key(&key) {
                    order.push(key.clone());
                }
                let resolved = action.as_ref().map(|a| EffectiveBinding {
                    keystrokes: keystrokes.clone(),
                    action: a.clone(),
                    arg: block.args.get(keystrokes).cloned(),
                    params: block.params.get(keystrokes).cloned(),
                    context: block.context.clone(),
                    source: *source,
                    source_line: None,
                    mode: block.mode.clone(),
                    exclusive: false,
                });
                map.insert(key, resolved);
            }
        }
    }

    order
        .into_iter()
        .filter_map(|key| map.remove(&key).flatten())
        .map(|mut binding| {
            binding.exclusive = binding
                .mode
                .as_deref()
                .is_some_and(|mode| exclusive.get(mode) == Some(&true));
            binding
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    pub message: String,
    pub line: usize,
    pub severity: Severity,
}

/// Validate a parsed keymap file: an action name not in `known_actions` is an
/// [`Severity::Error`]; the same `(context, keystrokes)` bound twice *within
/// this file* is a [`Severity::Warning`] (the same chord in two *different*
/// contexts is not a conflict). `text` is the original source, used to
/// recover best-effort line numbers.
pub fn validate_keymap(
    file: &KeymapFile,
    known_actions: &BTreeSet<&str>,
    text: &str,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    let mut seen: HashSet<BindingKey> = HashSet::new();
    let defined_modes = file
        .0
        .iter()
        .filter_map(|block| block.mode.as_deref())
        .collect::<BTreeSet<_>>();

    for block in &file.0 {
        for (keystrokes, action) in &block.bindings {
            if let Some(a) = action {
                if !known_actions.contains(a.as_str()) {
                    // Runtime commands may not be registered yet; their
                    // bindings are skipped without rejecting the document.
                    issues.push(ValidationIssue {
                        message: format!("unknown action `{a}`"),
                        line: line_for_needle(text, a),
                        severity: if is_runtime_action_name(a) {
                            Severity::Warning
                        } else {
                            Severity::Error
                        },
                    });
                } else if ARGUMENT_ACTIONS.contains(&a.as_str())
                    != block.args.contains_key(keystrokes)
                {
                    let message = if block.args.contains_key(keystrokes) {
                        format!("action `{a}` does not take an argument")
                    } else {
                        format!("action `{a}` needs an argument: `[\"{a}\", \"...\"]`")
                    };
                    issues.push(ValidationIssue {
                        message,
                        line: line_for_needle(text, a),
                        severity: Severity::Error,
                    });
                }
            }
            if action.as_deref() == Some(modes::ENTER_MODE) {
                if let Some(arg) = block.args.get(keystrokes) {
                    let issue = match modes::parse_enter_mode(arg) {
                        Err(message) => Some((message, Severity::Error)),
                        Ok(enter) if !defined_modes.contains(enter.name.as_str()) => Some((
                            format!("mode `{}` has no block in this file", enter.name),
                            Severity::Warning,
                        )),
                        Ok(_) => None,
                    };
                    if let Some((message, severity)) = issue {
                        issues.push(ValidationIssue {
                            message,
                            line: line_for_needle(text, keystrokes),
                            severity,
                        });
                    }
                }
            }
            if !seen.insert(binding_key(block, keystrokes)) {
                issues.push(ValidationIssue {
                    message: format!("`{keystrokes}` is bound more than once in this context"),
                    line: line_for_needle(text, keystrokes),
                    severity: Severity::Warning,
                });
            }
        }
    }
    issues
}

/// Check every command binding against the argument schema of its descriptor.
/// Actions without a descriptor are [`validate_keymap`]'s concern.
pub fn validate_arguments<'a>(
    file: &KeymapFile,
    descriptors: impl IntoIterator<Item = &'a CommandDescriptor>,
    text: &str,
) -> Vec<ValidationIssue> {
    let schemas: HashMap<&str, &ArgSchema> = descriptors
        .into_iter()
        .map(|descriptor| (descriptor.id.action_name(), &descriptor.args))
        .collect();
    let mut issues = Vec::new();
    for block in &file.0 {
        for (keystrokes, action) in &block.bindings {
            let Some(action) = action else { continue };
            let name = canonical_action_name(action).unwrap_or(action);
            let Some(schema) = schemas.get(name) else {
                continue;
            };
            // A string argument on a command is already reported.
            if block.args.contains_key(keystrokes) {
                continue;
            }
            let params = block.params.get(keystrokes).unwrap_or(&Value::Null);
            if let Err(error) = schema.validate(params) {
                issues.push(ValidationIssue {
                    message: format!("`{keystrokes}` -> `{action}`: {}", error.message),
                    line: line_for_needle(text, keystrokes),
                    severity: Severity::Error,
                });
            }
        }
    }
    issues
}

/// The shipped default keymap for the current platform — macOS or Linux (no
/// Windows, per the repo's platform scope). `linux` currently mirrors
/// `macos` 1:1 with `cmd-` swapped for `ctrl-` (the app doesn't yet branch its
/// live key bindings by OS anywhere else either, see `crates/shell/src/menu.rs`).
pub fn default_asset() -> &'static str {
    if cfg!(target_os = "macos") {
        include_str!("../assets/keymaps/default-macos.json")
    } else {
        include_str!("../assets/keymaps/default-linux.json")
    }
}

/// Where the user's `keymap.json` lives (`~/.config/labonair/keymap.json`).
pub fn user_keymap_path() -> PathBuf {
    labonair_filesystem::paths::config_dir().join("keymap.json")
}

/// Create the user `keymap.json` with an empty-array scaffold if it doesn't
/// exist yet (never overwrites an existing file), and return its path. Used
/// by the "Open Keymap (JSON)" command (T19-008), mirroring
/// [`crate::ensure_user_settings_file`].
pub fn ensure_user_keymap_file() -> Result<PathBuf, String> {
    let path = user_keymap_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if !path.exists() {
        let scaffold = "// User keybindings — overrides the built-in default keymap.\n\
             // See docs/settings.md. Example:\n\
             // [\n\
             //   { \"context\": \"Editor\", \"bindings\": { \"cmd-k cmd-s\": \"search::Toggle\" } }\n\
             // ]\n[]\n";
        std::fs::write(&path, scaffold).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

/// Read the lossless user document used by management surfaces. A missing
/// file is materialized through [`ensure_user_keymap_file`], while an existing
/// file is returned byte-for-byte so comments and invalid edits remain
/// recoverable by the editor.
pub fn read_user_keymap_document(known_actions: &BTreeSet<&str>) -> Result<KeymapDocument, String> {
    let path = ensure_user_keymap_file()?;
    let source = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    Ok(KeymapDocument::from_source(source, known_actions))
}

/// Validation issues from the most recent user-file load.
pub fn last_issues() -> Vec<ValidationIssue> {
    LAST_ISSUES.with(|issues| issues.borrow().clone())
}

/// Load, validate, and merge the built-in and user keymap layers. A malformed
/// user file keeps the previous valid user document while exposing its
/// diagnostics to the presentation adapter. The caller supplies the current
/// command vocabulary; the keymap module does not depend on feature registries.
pub fn effective_bindings(known_actions: &BTreeSet<&'static str>) -> Vec<EffectiveBinding> {
    effective_bindings_with_defaults(known_actions, &[], &[])
}

/// Load the effective file bindings while incorporating defaults contributed
/// by owner command providers. The built-in JSON remains a migration-stable
/// compatibility layer; provider defaults are applied after it and before the
/// user layer.
pub fn effective_bindings_with_defaults(
    known_actions: &BTreeSet<&'static str>,
    owner_defaults: &[crate::runtime::KeymapBinding],
    descriptors: &[CommandDescriptor],
) -> Vec<EffectiveBinding> {
    effective_bindings_with_script(
        known_actions,
        owner_defaults,
        descriptors,
        &KeymapFile::default(),
    )
}

/// Merge the runtime-only script keymap after the persisted user layer.
pub fn effective_bindings_with_script(
    known_actions: &BTreeSet<&'static str>,
    owner_defaults: &[crate::runtime::KeymapBinding],
    descriptors: &[CommandDescriptor],
    script: &KeymapFile,
) -> Vec<EffectiveBinding> {
    let default = match parse_keymap_jsonc(default_asset()) {
        Ok(file) => file,
        Err(error) => {
            tracing::error!(error = %error, "shipped default keymap failed to parse");
            KeymapFile::default()
        }
    };
    let owner_default_file = owner_defaults_file(owner_defaults);
    let user = load_user_keymap(known_actions, descriptors);
    merge_keymaps(&[
        (KeybindSource::Default, &default),
        (KeybindSource::Default, &owner_default_file),
        (KeybindSource::User, &user),
        (KeybindSource::Script, script),
    ])
}

fn owner_defaults_file(bindings: &[crate::runtime::KeymapBinding]) -> KeymapFile {
    KeymapFile(
        bindings
            .iter()
            .map(|binding| KeymapBlock {
                context: binding
                    .context
                    .map(crate::runtime::context_name)
                    .map(str::to_string),
                bindings: vec![(
                    binding.keystrokes.clone(),
                    Some(binding.command.action_name().to_string()),
                )],
                args: BTreeMap::new(),
                params: BTreeMap::new(),
                mode: None,
                exclusive: None,
            })
            .collect(),
    )
}

fn load_user_keymap(
    known_actions: &BTreeSet<&'static str>,
    descriptors: &[CommandDescriptor],
) -> KeymapFile {
    let path = user_keymap_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        LAST_ISSUES.with(|issues| issues.borrow_mut().clear());
        LAST_GOOD_USER.with(|file| *file.borrow_mut() = KeymapFile::default());
        return KeymapFile::default();
    };

    let mut document = KeymapDocument::from_source(text, known_actions);
    document.check_arguments(descriptors);
    match document.parsed {
        Ok(file) => {
            let has_errors = document
                .issues
                .iter()
                .any(|issue| issue.severity == Severity::Error);
            if has_errors {
                tracing::warn!(
                    path = %path.display(),
                    "keymap.json has validation errors — keeping the last good keymap"
                );
                LAST_ISSUES.with(|current| *current.borrow_mut() = document.issues);
                LAST_GOOD_USER.with(|previous| previous.borrow().clone())
            } else {
                LAST_ISSUES.with(|current| *current.borrow_mut() = document.issues);
                LAST_GOOD_USER.with(|previous| *previous.borrow_mut() = file.clone());
                file
            }
        }
        Err(error) => {
            tracing::warn!(
                path = %path.display(),
                error = %error,
                "keymap.json is not valid JSON/JSONC — keeping the last good keymap"
            );
            LAST_ISSUES.with(|current| *current.borrow_mut() = document.issues);
            LAST_GOOD_USER.with(|previous| previous.borrow().clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{KeyBindingContextPredicate, KeyContext, Keystroke};

    #[test]
    fn bindings_to_removed_commands_stay_valid() {
        let known = labonair_command_palette_core::compatibility_action_names();
        let text = r#"[{"bindings": {"cmd-alt-h": "view::ToggleZenModeHeader"}}]"#;
        assert!(KeymapDocument::from_source(text, &known).is_valid());
    }

    #[test]
    fn chord_keystrokes_all_parse_individually() {
        for token in "cmd-k cmd-s".split_whitespace() {
            Keystroke::parse(token).unwrap_or_else(|e| panic!("bad keystroke {token:?}: {e:?}"));
        }
    }

    #[test]
    fn context_predicate_evaluates() {
        let pred = KeyBindingContextPredicate::parse("Editor && vim_mode == normal").unwrap();
        let mut matching = KeyContext::default();
        matching.add("Editor");
        matching.set("vim_mode", "normal");
        assert!(pred.eval_inner(&[matching.clone()], &[matching]));

        let mut non_matching = KeyContext::default();
        non_matching.add("Editor");
        non_matching.set("vim_mode", "insert");
        assert!(!pred.eval_inner(&[non_matching.clone()], &[non_matching]));
    }

    fn block(context: Option<&str>, bindings: &[(&str, Option<&str>)]) -> KeymapBlock {
        KeymapBlock {
            context: context.map(str::to_string),
            bindings: bindings
                .iter()
                .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn merge_default_then_user_override_and_unbind() {
        let default = KeymapFile(vec![block(
            None,
            &[
                ("cmd-t", Some("tab::NewTerminal")),
                ("cmd-w", Some("tab::Close")),
            ],
        )]);
        let user = KeymapFile(vec![block(
            None,
            &[("cmd-t", Some("tab::NewEditor")), ("cmd-w", None)],
        )]);

        let effective = merge_keymaps(&[
            (KeybindSource::Default, &default),
            (KeybindSource::User, &user),
        ]);

        assert_eq!(effective.len(), 1);
        assert_eq!(effective[0].action, "tab::NewEditor");
        assert_eq!(effective[0].source, KeybindSource::User);
    }

    #[test]
    fn script_bindings_override_user_bindings_when_merged_last() {
        let default = parse_keymap_jsonc(r#"[{"bindings":{"ctrl-b c":"tab::NewTerminal"}}]"#)
            .expect("parse default");
        let user = parse_keymap_jsonc(r#"[{"bindings":{"ctrl-b c":"tab::NewEditor"}}]"#)
            .expect("parse user");
        let script = parse_keymap_jsonc(r#"[{"bindings":{"ctrl-b c":"tab::NewTerminal"}}]"#)
            .expect("parse script");
        let effective = merge_keymaps(&[
            (KeybindSource::Default, &default),
            (KeybindSource::User, &user),
            (KeybindSource::Script, &script),
        ]);
        assert_eq!(effective.len(), 1);
        assert_eq!(effective[0].action, "tab::NewTerminal");
        assert_eq!(effective[0].source, KeybindSource::Script);
    }

    #[test]
    fn unknown_action_reports_correct_line() {
        let text = "[\n  { \"bindings\": { \"cmd-t\": \"bogus::Action\" } }\n]\n";
        let file = parse_keymap_jsonc(text).unwrap();
        let known: BTreeSet<&str> = BTreeSet::new();
        let issues = validate_keymap(&file, &known, text);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);
        assert_eq!(issues[0].line, 2);
    }

    #[test]
    fn same_chord_different_context_is_not_a_conflict() {
        let file = KeymapFile(vec![
            block(Some("Editor"), &[("cmd-f", Some("search::Toggle"))]),
            block(Some("Terminal"), &[("cmd-f", Some("terminal::Find"))]),
        ]);
        let known: BTreeSet<&str> = ["search::Toggle", "terminal::Find"].into_iter().collect();
        let issues = validate_keymap(&file, &known, "");
        assert!(issues.is_empty());
    }

    #[test]
    fn same_chord_same_context_is_a_conflict() {
        let file = KeymapFile(vec![block(
            Some("Editor"),
            &[
                ("cmd-f", Some("search::Toggle")),
                ("shift-cmd-f", Some("search::ToggleGlobal")),
            ],
        )]);
        // Force a literal duplicate by reusing the same context twice.
        let file = KeymapFile(vec![
            file.0[0].clone(),
            block(Some("Editor"), &[("cmd-f", Some("search::Other"))]),
        ]);
        let known: BTreeSet<&str> = ["search::Toggle", "search::ToggleGlobal", "search::Other"]
            .into_iter()
            .collect();
        let issues = validate_keymap(&file, &known, "");
        assert_eq!(
            issues
                .iter()
                .filter(|i| i.severity == Severity::Warning)
                .count(),
            1
        );
    }

    #[test]
    fn live_reload_proxy_effective_bindings_change_across_snapshots() {
        let known: BTreeSet<&str> = ["tab::NewTerminal", "tab::NewEditor"].into_iter().collect();
        let text_v1 = r#"[{ "bindings": { "cmd-t": "tab::NewTerminal" } }]"#;
        let text_v2 = r#"[{ "bindings": { "cmd-t": "tab::NewEditor" } }]"#;

        let file_v1 = parse_keymap_jsonc(text_v1).unwrap();
        assert!(validate_keymap(&file_v1, &known, text_v1).is_empty());
        let eff_v1 = merge_keymaps(&[(KeybindSource::User, &file_v1)]);

        let file_v2 = parse_keymap_jsonc(text_v2).unwrap();
        assert!(validate_keymap(&file_v2, &known, text_v2).is_empty());
        let eff_v2 = merge_keymaps(&[(KeybindSource::User, &file_v2)]);

        assert_ne!(eff_v1, eff_v2);
        assert_eq!(eff_v1[0].action, "tab::NewTerminal");
        assert_eq!(eff_v2[0].action, "tab::NewEditor");
    }

    #[test]
    fn argument_bindings_parse_merge_and_validate() {
        let known: BTreeSet<&str> = ARGUMENT_ACTIONS.into_iter().collect();
        let text = r#"[{ "context": "Terminal", "bindings": {
            "cmd-l": ["terminal::SendKeystroke", "ctrl-l"],
            "shift-enter": ["terminal::SendText", "\u001b\r"]
        }}]"#;
        let file = parse_keymap_jsonc(text).unwrap();
        assert!(validate_keymap(&file, &known, text).is_empty());

        let effective = merge_keymaps(&[(KeybindSource::User, &file)]);
        assert_eq!(effective.len(), 2);
        assert_eq!(effective[0].action, TERMINAL_SEND_KEYSTROKE);
        assert_eq!(effective[0].arg.as_deref(), Some("ctrl-l"));
        assert_eq!(effective[1].arg.as_deref(), Some("\u{1b}\r"));
    }

    #[test]
    fn command_argument_objects_are_validated_against_the_schema() {
        use labonair_command_palette_core::{ArgKind, ArgSpec, CommandId};

        let descriptor = CommandDescriptor::new(CommandId::new("user::Say"), "Say", "User")
            .with_arg(ArgSpec::required("text", ArgKind::String, "Text"));
        let known: BTreeSet<&str> = ["user::Say"].into_iter().collect();
        let check = |text: &str| {
            let mut document = KeymapDocument::from_source(text, &known);
            document.check_arguments([&descriptor]);
            document
        };

        let good = check(r#"[{ "bindings": { "cmd-j": ["user::Say", { "text": "a" }] } }]"#);
        assert!(good.issues.is_empty(), "{:?}", good.issues);
        let effective =
            merge_keymaps(&[(KeybindSource::User, good.parsed.as_ref().expect("parsed"))]);
        assert_eq!(effective[0].params, Some(serde_json::json!({"text": "a"})));

        for bad in [
            r#"[{ "bindings": { "cmd-j": "user::Say" } }]"#,
            r#"[{ "bindings": { "cmd-j": ["user::Say", { "text": 1 }] } }]"#,
        ] {
            assert!(!check(bad).is_valid(), "{bad}");
        }
        // Not registered (yet): reported, but the document stays usable.
        let pending = check(r#"[{ "bindings": { "cmd-j": ["user::Later", {}] } }]"#);
        assert!(pending.is_valid());
        assert_eq!(pending.issues[0].severity, Severity::Warning);
    }

    #[test]
    fn argument_binding_shape_is_validated() {
        let known: BTreeSet<&str> = ARGUMENT_ACTIONS
            .into_iter()
            .chain(["tab::NewTerminal"])
            .collect();
        for text in [
            r#"[{ "bindings": { "cmd-l": "terminal::SendText" } }]"#,
            r#"[{ "bindings": { "cmd-l": ["tab::NewTerminal", "x"] } }]"#,
        ] {
            let file = parse_keymap_jsonc(text).unwrap();
            let issues = validate_keymap(&file, &known, text);
            assert_eq!(issues.len(), 1, "{text}");
            assert_eq!(issues[0].severity, Severity::Error);
        }
        for text in [
            r#"[{ "bindings": { "cmd-l": ["terminal::SendText"] } }]"#,
            r#"[{ "bindings": { "cmd-l": ["terminal::SendText", 1] } }]"#,
        ] {
            assert!(parse_keymap_jsonc(text).is_err(), "{text}");
        }
    }

    fn mode_known() -> BTreeSet<&'static str> {
        modes::MODE_ACTIONS
            .into_iter()
            .chain(["pane::ResizeLeft", "pane::ResizeRight"])
            .collect()
    }

    #[test]
    fn mode_blocks_parse_merge_and_resolve_exclusivity() {
        let base = parse_keymap_jsonc(
            r#"[
              { "bindings": { "h": "pane::ResizeLeft", "ctrl-r": ["keymap::EnterMode", "resize"],
                              "ctrl-o": ["keymap::EnterMode", {"name": "resize", "once": true}] } },
              { "mode": "resize", "exclusive": true,
                "bindings": { "h": "pane::ResizeLeft", "l": "pane::ResizeRight" } }
            ]"#,
        )
        .unwrap();
        let user = parse_keymap_jsonc(
            r#"[{ "mode": "resize", "bindings": { "h": "pane::ResizeRight", "l": null } }]"#,
        )
        .unwrap();
        assert!(validate_keymap(&base, &mode_known(), "").is_empty());

        let effective = merge_keymaps(&[
            (KeybindSource::Default, &base),
            (KeybindSource::User, &user),
        ]);
        let in_mode: Vec<_> = effective.iter().filter(|b| b.mode.is_some()).collect();
        assert_eq!(in_mode.len(), 1, "`l` is unbound within the mode");
        assert_eq!(in_mode[0].action, "pane::ResizeRight");
        assert!(
            in_mode[0].exclusive,
            "unstated `exclusive` keeps the base value"
        );
        let normal_h = effective
            .iter()
            .find(|b| b.mode.is_none() && b.keystrokes == "h")
            .unwrap();
        assert_eq!(normal_h.action, "pane::ResizeLeft");
        assert!(!normal_h.exclusive);
    }

    #[test]
    fn same_chord_conflicts_only_within_one_mode() {
        let file = parse_keymap_jsonc(
            r#"[
              { "bindings": { "h": "pane::ResizeLeft" } },
              { "mode": "resize", "bindings": { "h": "pane::ResizeLeft" } },
              { "mode": "resize", "bindings": { "h": "pane::ResizeRight" } }
            ]"#,
        )
        .unwrap();
        let issues = validate_keymap(&file, &mode_known(), "");
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);
    }

    #[test]
    fn invalid_mode_documents_are_rejected() {
        for text in [
            r#"[{ "mode": "Resize", "bindings": {} }]"#,
            r#"[{ "mode": "", "bindings": {} }]"#,
            r#"[{ "mode": 1, "bindings": {} }]"#,
            r#"[{ "exclusive": true, "bindings": {} }]"#,
            r#"[{ "mode": "a", "exclusive": "yes", "bindings": {} }]"#,
            r#"[{ "bindings": { "x": ["terminal::SendText", {"name": "a"}] } }]"#,
        ] {
            assert!(parse_keymap_jsonc(text).is_err(), "{text}");
        }
        for text in [
            r#"[{ "bindings": { "x": "keymap::EnterMode" } }]"#,
            r#"[{ "bindings": { "x": ["keymap::EnterMode", "No Good"] } }]"#,
            r#"[{ "bindings": { "x": ["keymap::EnterMode", {"name": "a", "onec": true}] } }]"#,
            r#"[{ "bindings": { "x": ["keymap::ExitMode", "a"] } }]"#,
        ] {
            assert!(
                !KeymapDocument::from_source(text, &mode_known()).is_valid(),
                "{text}"
            );
        }
    }

    #[test]
    fn documented_resize_mode_example_is_valid() {
        let docs = include_str!("../../../docs/settings.md");
        let example = docs
            .split("<!-- resize-mode-example -->\n```jsonc\n")
            .nth(1)
            .and_then(|rest| rest.split("```").next())
            .unwrap();
        let known: BTreeSet<&str> = modes::MODE_ACTIONS
            .into_iter()
            .chain([
                "pane::ResizeLeft",
                "pane::ResizeRight",
                "pane::ResizeUp",
                "pane::ResizeDown",
                "pane::ResetSizes",
            ])
            .collect();
        let document = KeymapDocument::from_source(example, &known);
        assert!(document.is_valid(), "{:?}", document.issues);
        assert!(document.issues.is_empty());
    }

    #[test]
    fn invalid_mode_edit_keeps_the_document_invalid_for_reload() {
        let document =
            KeymapDocument::from_source(r#"[{ "mode": "A", "bindings": {} }]"#, &mode_known());
        assert!(!document.is_valid());
    }

    #[test]
    fn reset_leaves_mode_blocks_alone() {
        let source = r#"[{ "mode": "resize", "bindings": { "h": "pane::ResizeLeft" } }]"#;
        let updated = remove_user_binding_override(source, None, "pane::ResizeLeft", &[]).unwrap();
        assert_eq!(updated, source);
    }

    #[test]
    fn parse_error_reports_line() {
        let text = "[\n  { \"bindings\": { \"cmd-t\": } }\n]\n";
        let err = parse_keymap_jsonc(text).unwrap_err();
        assert_eq!(err.line, 2);
    }

    #[test]
    fn missing_or_empty_document_is_an_empty_keymap() {
        assert_eq!(parse_keymap_jsonc("").unwrap(), KeymapFile::default());
        assert_eq!(parse_keymap_jsonc("[]").unwrap(), KeymapFile::default());
    }

    #[test]
    fn document_preserves_comments_and_unknown_actions() {
        let source = "// Keep this comment.\n[{\"bindings\": {\"cmd-x\": \"future::Action\"}}]\n";
        let known: BTreeSet<&str> = BTreeSet::new();
        let document = KeymapDocument::from_source(source, &known);

        assert_eq!(document.source, source);
        assert!(document.parsed.is_ok());
        assert!(!document.is_valid());
        assert_eq!(document.issues[0].severity, Severity::Error);
        assert_eq!(document.issues[0].line, 2);
    }

    #[test]
    fn document_preserves_malformed_source_for_editor_recovery() {
        let source = "[{\"bindings\": {\"cmd-x\": }}]";
        let known: BTreeSet<&str> = BTreeSet::new();
        let document = KeymapDocument::from_source(source, &known);

        assert_eq!(document.source, source);
        assert!(document.parsed.is_err());
        assert!(!document.is_valid());
        assert_eq!(document.issues[0].severity, Severity::Error);
    }

    #[test]
    fn owner_defaults_materialize_as_a_default_file_layer() {
        let file = owner_defaults_file(&[crate::runtime::KeymapBinding::in_context(
            "cmd-f",
            labonair_command_palette_core::CommandId::Find,
            labonair_command_palette_core::CommandContext::Editor,
        )]);

        assert_eq!(file.0[0].context.as_deref(), Some("Editor"));
        assert_eq!(file.0[0].bindings[0].1.as_deref(), Some("search::Toggle"));
    }

    #[test]
    fn default_asset_parses_and_validates_against_itself() {
        let text = default_asset();
        let file = parse_keymap_jsonc(text).expect("shipped default keymap must parse");
        let known: BTreeSet<&str> = file
            .0
            .iter()
            .flat_map(|b| b.bindings.iter())
            .filter_map(|(_, a)| a.as_deref())
            .collect();
        let issues = validate_keymap(&file, &known, text);
        assert!(
            issues.iter().all(|i| i.severity != Severity::Error),
            "default keymap has validation errors: {issues:?}"
        );
    }

    #[test]
    fn shipped_workspace_keymap_binds_pane_splits_in_the_pane_context() {
        let file = parse_keymap_jsonc(default_asset()).expect("default keymap parses");
        let terminal = file
            .0
            .iter()
            .find(|block| block.context.as_deref() == Some("Pane"))
            .expect("pane keymap block");
        let chord_prefix = if cfg!(target_os = "macos") {
            "cmd-k"
        } else {
            "ctrl-k"
        };
        for (keystrokes, action) in [
            (format!("{chord_prefix} left"), "pane::SplitLeft"),
            (format!("{chord_prefix} up"), "pane::SplitUp"),
            (
                format!("{}-\\", &chord_prefix[..chord_prefix.len() - 2]),
                "pane::SplitRight",
            ),
        ] {
            assert!(terminal
                .bindings
                .iter()
                .any(|(key, value)| { key == &keystrokes && value.as_deref() == Some(action) }));
        }
    }

    #[test]
    fn append_user_binding_override_preserves_source_and_writes_unbind_then_replacement() {
        let source = "// Keep this comment.\n[{\"bindings\": {\"cmd-f\": \"search::Toggle\"}}]\n";
        let updated = append_user_binding_override(
            source,
            Some("Editor"),
            &["cmd-f".to_string()],
            "search::ToggleGlobal",
            Some("cmd-g"),
        )
        .expect("valid source should accept a binding override");

        assert!(updated.starts_with("// Keep this comment."));
        assert!(updated.contains("\"cmd-f\": null"));
        assert!(updated.contains("\"cmd-g\": \"search::ToggleGlobal\""));
        assert!(parse_keymap_jsonc(&updated).is_ok());
    }

    #[test]
    fn append_user_binding_override_rejects_malformed_source_and_supports_unbind() {
        let error = append_user_binding_override(
            "[{\"bindings\": {\"cmd-f\": }}]",
            None,
            &["cmd-f".to_string()],
            "search::Toggle",
            None,
        )
        .expect_err("malformed source must be repaired in the raw editor first");
        assert!(error.contains("invalid"));

        let updated = append_user_binding_override(
            "[]",
            None,
            &["cmd-f".to_string()],
            "search::Toggle",
            None,
        )
        .expect("an empty valid document can receive an unbind override");
        assert!(updated.contains("\"cmd-f\": null"));
        assert!(parse_keymap_jsonc(&updated).is_ok());
    }

    #[test]
    fn remove_user_binding_override_deletes_a_whole_generated_block() {
        let source = "// header\n[\n  { \"context\": \"Editor\", \"bindings\": { \"cmd-f\": \"search::Toggle\" } }\n]\n";
        let updated =
            remove_user_binding_override(source, Some("Editor"), "search::Toggle", &[]).unwrap();
        assert!(updated.starts_with("// header"));
        assert!(!updated.contains("search::Toggle"));
        assert!(parse_keymap_jsonc(&updated).unwrap().0.is_empty());
    }

    #[test]
    fn remove_user_binding_override_keeps_sibling_bindings_and_comments() {
        let source = "[\n  { \"bindings\": {\n    \"cmd-f\": \"search::Toggle\", // rebound\n    \"cmd-g\": \"editor::Foo\"\n  } }\n]\n";
        let updated = remove_user_binding_override(source, None, "search::Toggle", &[]).unwrap();
        assert!(!updated.contains("cmd-f"));
        assert!(updated.contains("\"cmd-g\": \"editor::Foo\""));
        assert!(parse_keymap_jsonc(&updated).is_ok());
    }

    #[test]
    fn remove_user_binding_override_undoes_an_explicit_default_unbind() {
        let source = "[{ \"bindings\": { \"cmd-f\": null } }]";
        let updated =
            remove_user_binding_override(source, None, "search::Toggle", &["cmd-f".to_string()])
                .unwrap();
        assert!(!updated.contains("cmd-f"));
        assert!(parse_keymap_jsonc(&updated).is_ok());
    }

    #[test]
    fn remove_user_binding_override_matches_migration_aliases() {
        let canonical = labonair_command_palette_core::CommandId::OpenKeymapJson.action_name();
        let source = "[{ \"bindings\": { \"cmd-k cmd-s\": \"zed::OpenKeymap\" } }]";
        let updated = remove_user_binding_override(source, None, canonical, &[]).unwrap();
        assert!(!updated.contains("zed::OpenKeymap"));
    }

    #[test]
    fn user_keymap_with_legacy_names_loads_and_binds_to_the_new_ids() {
        use labonair_command_palette_core::{
            compatibility_action_names, known_action_names, CommandId,
        };
        let source = r#"[{ "context": "Editor", "bindings": {
            "cmd-alt-up": "editor.add-cursor-above",
            "cmd-k cmd-s": "zed::OpenKeymap",
            "cmd-1": "image_viewer::ZoomToFit",
            "cmd-2": "connections::OpenHosts",
            "cmd-3": "diff::CopySelection"
        } }]"#;
        let mut known = known_action_names();
        known.extend(compatibility_action_names());
        let file = parse_keymap_jsonc(source).unwrap();
        assert!(validate_keymap(&file, &known, source).is_empty());
        let effective = merge_keymaps(&[(KeybindSource::User, &file)]);
        let bound: Vec<_> = effective
            .iter()
            .map(|b| labonair_command_palette_core::canonical_action_name(&b.action))
            .collect();
        assert_eq!(
            bound,
            vec![
                Some("editor::AddCursorAbove"),
                Some(CommandId::OpenKeymapJson.action_name()),
                Some(CommandId::PreviewImageZoomToFit.action_name()),
                Some(CommandId::OpenHosts.action_name()),
                Some(CommandId::GitCopySelection.action_name()),
            ]
        );
    }

    #[test]
    fn default_keymaps_use_only_current_action_names() {
        let known = labonair_command_palette_core::known_action_names();
        for text in [
            include_str!("../assets/keymaps/default-macos.json"),
            include_str!("../assets/keymaps/default-linux.json"),
        ] {
            let file = parse_keymap_jsonc(text).unwrap();
            for action in file
                .0
                .iter()
                .flat_map(|b| b.bindings.iter())
                .filter_map(|(_, a)| a.as_deref())
            {
                assert!(
                    known.contains(action) || ARGUMENT_ACTIONS.contains(&action),
                    "default keymap uses non-current action `{action}`"
                );
            }
        }
    }

    #[test]
    fn remove_user_binding_override_is_noop_and_rejects_malformed() {
        let source = "[{ \"bindings\": { \"cmd-t\": \"tab::NewTerminal\" } }]";
        assert_eq!(
            remove_user_binding_override(source, None, "search::Toggle", &[]).unwrap(),
            source
        );
        assert!(
            remove_user_binding_override("[{\"bindings\": }]", None, "search::Toggle", &[])
                .unwrap_err()
                .contains("invalid")
        );
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `terminal` area.

use crate::typography::FontWeight;
use crate::MergeFrom;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Terminal cursor shape.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyle {
    #[default]
    Block,
    Underline,
    Bar,
}

impl MergeFrom for CursorStyle {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

/// Modifier that, while held, multiplies the mouse-wheel scroll step.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum FastScrollModifier {
    None,
    #[default]
    Alt,
    Ctrl,
    Shift,
}

impl MergeFrom for FastScrollModifier {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ResumeFlagAction {
    Keep,
    Drop,
    #[default]
    Refuse,
}

impl MergeFrom for ResumeFlagAction {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ResumeFlagArity {
    #[default]
    None,
    One,
    Optional,
    Many,
}

impl MergeFrom for ResumeFlagArity {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, MergeFrom,
)]
#[serde(default, rename_all = "camelCase")]
pub struct ResumeFlagRuleContent {
    pub action: Option<ResumeFlagAction>,
    pub arity: Option<ResumeFlagArity>,
}

#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, MergeFrom,
)]
#[serde(default, rename_all = "camelCase")]
pub struct ResumeTrustRuleContent {
    pub program: String,
    pub directory: Option<String>,
    pub argument_prefix: Vec<String>,
    pub flags: BTreeMap<String, ResumeFlagRuleContent>,
    pub allow_privilege_bypass: bool,
}

#[derive(
    Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema, MergeFrom,
)]
#[serde(default, rename_all = "camelCase")]
pub struct TerminalContent {
    pub terminal_shell: Option<String>,
    /// Terminal typeface: a family name or CSS-style stack.
    pub terminal_font_family: Option<String>,
    pub terminal_font_size: Option<u32>,
    /// CSS weight, 100–900.
    pub terminal_font_weight: Option<FontWeight>,
    /// Vertical line spacing as a multiple of the font size.
    pub terminal_line_height: Option<f32>,
    /// Programming ligatures (`calt`).
    pub terminal_font_ligatures: Option<bool>,
    /// User fallback families for terminal glyphs, tried in order before the
    /// built-in fallbacks. Names that are not installed are skipped and marked
    /// in Settings. Normalized by [`normalize_font_fallbacks`].
    pub terminal_font_fallbacks: Option<Vec<String>>,
    /// Minimum contrast ratio of terminal text against its cell background,
    /// 1.0..=21.0. `1.0` = off.
    pub terminal_minimum_contrast: Option<f32>,
    pub terminal_scrollback: Option<u32>,
    /// Per-file ceiling for a persisted scrollback, in MB.
    pub scrollback_max_size_mb: Option<u32>,
    /// Days a persisted scrollback file is kept before cleanup deletes it.
    /// `0` = keep until the pane/session goes away.
    pub scrollback_retention_days: Option<u32>,
    pub terminal_cursor_style: Option<CursorStyle>,
    /// Ignore program requests to change the cursor shape or blinking
    /// (DECSCUSR); the configured style always applies.
    pub terminal_cursor_force_style: Option<bool>,
    pub terminal_cursor_blink: Option<bool>,
    /// Cursor blink half-period, in milliseconds.
    pub terminal_cursor_blink_interval: Option<u32>,
    pub terminal_copy_on_select: Option<bool>,
    pub terminal_right_click_pastes: Option<bool>,
    /// macOS: treat Option as Meta, so Option+key sends `ESC` + the base key
    /// (e.g. Option+B = `ESC b`) instead of the composed character (`∫`).
    pub terminal_option_as_meta: Option<bool>,
    /// Characters that terminate a double-click word selection.
    pub terminal_word_separator: Option<String>,
    /// Multiplier applied to every mouse-wheel scroll step.
    pub terminal_scroll_sensitivity: Option<u32>,
    /// Modifier that multiplies the scroll step by 5 while held.
    pub terminal_fast_scroll_modifier: Option<FastScrollModifier>,
    pub terminal_bell: Option<bool>,
    /// Ask for confirmation before closing a terminal tab with a running shell.
    pub confirm_close_terminal_tab: Option<bool>,
    /// Terminal background opacity in percent (100 = fully opaque).
    pub terminal_opacity: Option<u32>,
    /// Extra environment variables applied to every new terminal/SSH shell,
    /// as `KEY=value` pairs separated by commas (e.g. `"EDITOR=hx,FOO=bar"`).
    /// Malformed pairs (no `=`) are ignored.
    pub terminal_environment_variables: Option<String>,
    /// Extra arguments appended to `terminalShell`, whitespace-separated
    /// (e.g. `"-l --foo"`). No quoting support — use a wrapper script for
    /// arguments that contain spaces.
    pub terminal_shell_args: Option<String>,
    /// User overrides for the resume table: foreground process name -> command
    /// to re-run (e.g. `"claude": "claude --continue"`). Built-in defaults live
    /// in code; an entry here replaces the default for that process.
    pub resume_commands: Option<BTreeMap<String, String>>,
    /// User-only explicit trust rules for authenticated OSC 7577 reports.
    pub resume_rules: Option<Vec<ResumeTrustRuleContent>>,
    /// Scrollback rows the detached session host keeps per session.
    pub detached_scrollback_lines: Option<u32>,
}

/// Parse [`TerminalContent::terminal_environment_variables`]'s `KEY=value,
/// KEY2=value2` syntax. Entries without an `=` are dropped; a later
/// duplicate key overrides an earlier one.
pub fn parse_environment_variables(raw: &str) -> Vec<(String, String)> {
    let mut vars = Vec::new();
    for pair in raw.split(',') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        if let Some((key, value)) = pair.split_once('=') {
            let key = key.trim();
            if !key.is_empty() {
                vars.push((key.to_string(), value.trim().to_string()));
            }
        }
    }
    vars
}

/// Parse [`TerminalContent::terminal_shell_args`]'s whitespace-separated
/// argument list.
pub fn parse_shell_args(raw: &str) -> Vec<String> {
    raw.split_whitespace().map(str::to_string).collect()
}

/// Trim [`TerminalContent::terminal_font_fallbacks`] entries, drop blanks and
/// repeated names, keeping the configured order.
pub fn normalize_font_fallbacks(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in raw.iter().map(|name| name.trim()) {
        if !name.is_empty() && !out.iter().any(|known| known == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// The default word-separator set for double-click selection.
pub const DEFAULT_WORD_SEPARATOR: &str = " ()[]{}',\"`";

impl TerminalContent {
    pub fn defaults() -> Self {
        Self {
            terminal_shell: Some(String::new()),
            terminal_font_family: Some("JetBrains Mono".to_string()),
            terminal_font_size: Some(14),
            terminal_font_weight: Some(FontWeight::NORMAL),
            terminal_line_height: Some(1.05),
            terminal_font_ligatures: Some(true),
            terminal_font_fallbacks: Some(Vec::new()),
            terminal_minimum_contrast: Some(1.0),
            terminal_scrollback: Some(5_000),
            scrollback_max_size_mb: Some(10),
            scrollback_retention_days: Some(0),
            terminal_cursor_style: Some(CursorStyle::Bar),
            terminal_cursor_force_style: Some(false),
            terminal_cursor_blink: Some(true),
            terminal_cursor_blink_interval: Some(1_000),
            terminal_copy_on_select: Some(false),
            terminal_right_click_pastes: Some(false),
            terminal_option_as_meta: Some(false),
            terminal_word_separator: Some(DEFAULT_WORD_SEPARATOR.to_string()),
            terminal_scroll_sensitivity: Some(1),
            terminal_fast_scroll_modifier: Some(FastScrollModifier::Alt),
            terminal_bell: Some(false),
            confirm_close_terminal_tab: Some(false),
            terminal_opacity: Some(100),
            terminal_environment_variables: Some(String::new()),
            terminal_shell_args: Some(String::new()),
            resume_commands: Some(BTreeMap::new()),
            resume_rules: Some(Vec::new()),
            detached_scrollback_lines: Some(5_000),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimum_contrast_defaults_and_parses() {
        let d = TerminalContent::defaults();
        assert_eq!(d.terminal_minimum_contrast, Some(1.0));

        let parsed: TerminalContent =
            serde_json::from_str(r#"{"terminalMinimumContrast":4.5}"#).unwrap();
        assert_eq!(parsed.terminal_minimum_contrast, Some(4.5));
    }

    #[test]
    fn cursor_force_style_and_font_fallbacks_default_and_parse() {
        let d = TerminalContent::defaults();
        assert_eq!(d.terminal_cursor_force_style, Some(false));
        assert_eq!(d.terminal_font_fallbacks, Some(Vec::new()));

        let parsed: TerminalContent = serde_json::from_str(
            r#"{"terminalCursorForceStyle":true,
                "terminalFontFallbacks":["Symbols Nerd Font","Menlo"]}"#,
        )
        .unwrap();
        assert_eq!(parsed.terminal_cursor_force_style, Some(true));
        assert_eq!(
            parsed.terminal_font_fallbacks,
            Some(vec!["Symbols Nerd Font".to_string(), "Menlo".to_string()])
        );

        // A wrong type is rejected, never stored as a partial value.
        assert!(
            serde_json::from_str::<TerminalContent>(r#"{"terminalFontFallbacks":"Menlo"}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<TerminalContent>(r#"{"terminalFontFallbacks":[1]}"#).is_err()
        );
    }

    #[test]
    fn terminal_defaults_no_longer_contain_agent_or_program_notification_values() {
        let defaults = serde_json::to_value(TerminalContent::defaults()).expect("defaults");
        for path in [
            "terminalNotifications",
            "agentIntegrations",
            "agentIntegrationClaudeCode",
            "agentIntegrationCodex",
            "agentIntegrationPi",
            "agentIntegrationOpenCode",
            "agentStatusAlerts",
            "agentAlertVolume",
            "agentIntegrationKeepAwake",
            "agentIntegrationKeepAwakeCooldownMinutes",
        ] {
            assert!(
                defaults.get(path).is_none(),
                "unexpected terminal key {path}"
            );
        }
    }

    #[test]
    fn font_fallbacks_are_trimmed_deduplicated_and_blank_free() {
        let raw = [
            "  Menlo ".to_string(),
            String::new(),
            "Symbols Nerd Font".to_string(),
            "Menlo".to_string(),
            "   ".to_string(),
        ];
        assert_eq!(
            normalize_font_fallbacks(&raw),
            ["Menlo", "Symbols Nerd Font"]
        );
        assert!(normalize_font_fallbacks(&[]).is_empty());
    }

    #[test]
    fn session_settings_default_and_parse() {
        let d = TerminalContent::defaults();
        assert_eq!(d.detached_scrollback_lines, Some(5_000));

        let parsed: TerminalContent = serde_json::from_str(
            r#"{"resumeCommands":{"claude":"claude -c"},"detachedScrollbackLines":100}"#,
        )
        .unwrap();
        assert_eq!(parsed.resume_commands.unwrap()["claude"], "claude -c");
        assert_eq!(parsed.detached_scrollback_lines, Some(100));
    }

    #[test]
    fn resume_rules_parse_as_typed_data() {
        let parsed: TerminalContent = serde_json::from_str(
            r#"{"resumeRules":[{"program":"codex","directory":"/home/user/project","argumentPrefix":["resume"],"flags":{"--session":{"action":"keep","arity":"one"}},"allowPrivilegeBypass":false}]}"#,
        )
        .expect("parse trust rules");
        let rule = &parsed.resume_rules.expect("resume rules")[0];
        assert_eq!(rule.program, "codex");
        assert_eq!(rule.argument_prefix, vec!["resume".to_owned()]);
        assert_eq!(rule.flags["--session"].action, Some(ResumeFlagAction::Keep));
        assert_eq!(rule.flags["--session"].arity, Some(ResumeFlagArity::One));
        assert!(!rule.allow_privilege_bypass);
    }
}

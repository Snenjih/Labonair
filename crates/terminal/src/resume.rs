// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure lookup of the command that re-opens a terminal's former foreground
//! program after a session restore (Option D of ADR 0009).
//!
//! Only the process name is looked up here; whether and when to run the
//! result is the restoring workspace's decision.

use std::collections::BTreeMap;

use crate::agent::Agent;

/// Compile data-only settings content into the terminal-core trust contract.
pub fn trust_rules_from_settings(
    rules: &[labonair_settings_content::terminal::ResumeTrustRuleContent],
) -> Vec<labonair_terminal_core::resume_trust::ResumeTrustRule> {
    use labonair_settings_content::terminal::{
        ResumeFlagAction as Action, ResumeFlagArity as Arity,
    };
    use labonair_terminal_core::resume_trust::{FlagAction, FlagArity, ResumeFlagRule};
    rules
        .iter()
        .map(
            |rule| labonair_terminal_core::resume_trust::ResumeTrustRule {
                program: rule.program.clone(),
                directory: rule.directory.as_ref().map(std::path::PathBuf::from),
                argument_prefix: rule.argument_prefix.clone(),
                flags: rule
                    .flags
                    .iter()
                    .map(|(name, spec)| {
                        let action = match spec.action.unwrap_or(Action::Refuse) {
                            Action::Keep => FlagAction::Keep,
                            Action::Drop => FlagAction::Drop,
                            Action::Refuse => FlagAction::Refuse,
                        };
                        let arity = match spec.arity.unwrap_or_default() {
                            Arity::None => FlagArity::None,
                            Arity::One => FlagArity::One,
                            Arity::Optional => FlagArity::Optional,
                            Arity::Many => FlagArity::Many,
                        };
                        (name.clone(), ResumeFlagRule { action, arity })
                    })
                    .collect(),
                allow_privilege_bypass: rule.allow_privilege_bypass,
            },
        )
        .collect()
}

/// Built-in `process name -> resume command` entries. Only tools whose resume
/// flags are known exactly belong here; anything else is user-configurable via
/// `terminal.resumeCommands`.
const DEFAULTS: &[(&str, &str)] = &[
    ("claude", "claude --continue"),
    ("codex", "codex resume --last"),
    ("pi", "pi --continue"),
    ("opencode", "opencode --continue"),
];

/// Reduce an OS-reported process name or path to the key used in the table:
/// basename, lower-case, without a `@version` / `-1.2.3` suffix or a script /
/// `.exe` extension (`/opt/bin/Claude-2.1.0` -> `claude`).
pub fn normalize_process_name(raw: &str) -> String {
    let base = raw
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut end = base.find('@').unwrap_or(base.len());
    if let Some(i) = base
        .match_indices('-')
        .find(|(i, _)| base[i + 1..].starts_with(|c: char| c.is_ascii_digit()))
        .map(|(i, _)| i)
    {
        end = end.min(i);
    }
    let name = &base[..end];
    match name.rsplit_once('.') {
        Some((stem, "exe" | "js" | "mjs" | "cjs" | "py" | "sh")) if !stem.is_empty() => {
            stem.to_string()
        }
        _ => name.to_string(),
    }
}

/// The command that resumes `process_name`, from the defaults merged with the
/// user's `resumeCommands` (user entries win; an empty value disables that
/// entry). `title` is the pane's OSC title, which identifies a node/bun-wrapped
/// agent (see [`Agent::detect_process`]). A user entry under the process's own
/// name always wins; otherwise the detected agent's entry applies. `None` when
/// nothing is configured or the command contains control characters (it is
/// typed into a shell as one line).
pub fn resume_command(
    process_name: &str,
    title: &str,
    user_commands: &BTreeMap<String, String>,
) -> Option<String> {
    let key = normalize_process_name(process_name);
    if key.is_empty() {
        return None;
    }
    let user_entry = |name: &str| {
        user_commands
            .iter()
            .find(|(k, _)| normalize_process_name(k) == name)
            .map(|(_, v)| v.trim())
    };
    let command = match user_entry(&key) {
        Some(cmd) => cmd,
        None => {
            let agent: &str = match Agent::detect_process(process_name, title) {
                Some(detected) => detected.key(),
                None => &key,
            };
            match user_entry(agent) {
                Some(cmd) => cmd,
                None => DEFAULTS.iter().find(|(k, _)| *k == agent)?.1,
            }
        }
    };
    (!command.is_empty() && !command.chars().any(char::is_control)).then(|| command.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn normalises_paths_versions_and_extensions() {
        for (raw, want) in [
            ("claude", "claude"),
            ("/usr/local/bin/Claude", "claude"),
            ("claude-2.1.0", "claude"),
            ("codex@0.5.1", "codex"),
            ("codex.exe", "codex"),
            ("claude.js", "claude"),
            ("C:\\bin\\codex.exe", "codex"),
            ("git-lfs", "git-lfs"),
            ("2.1.45", "2.1.45"),
            ("", ""),
        ] {
            assert_eq!(normalize_process_name(raw), want, "{raw}");
        }
    }

    #[test]
    fn defaults_resolve_after_normalisation() {
        let none = BTreeMap::new();
        assert_eq!(
            resume_command("/opt/claude-2.1.0", "", &none).as_deref(),
            Some("claude --continue")
        );
        assert_eq!(
            resume_command("codex", "", &none).as_deref(),
            Some("codex resume --last")
        );
        assert_eq!(resume_command("vim", "", &none), None);
        assert_eq!(resume_command("", "", &none), None);
    }

    #[test]
    fn pi_and_opencode_continue_the_last_session() {
        // Flags confirmed from `pi --help` and `opencode --help` (both list
        // `--continue, -c`: continue the last session).
        let none = BTreeMap::new();
        assert_eq!(
            resume_command("pi", "", &none).as_deref(),
            Some("pi --continue")
        );
        assert_eq!(
            resume_command("opencode", "", &none).as_deref(),
            Some("opencode --continue")
        );
    }

    #[test]
    fn user_entry_overrides_default_and_adds_new_ones() {
        let u = user(&[
            ("claude", " claude -c "),
            ("Aider", "aider --restore-chat-history"),
        ]);
        assert_eq!(
            resume_command("claude", "", &u).as_deref(),
            Some("claude -c")
        );
        assert_eq!(
            resume_command("aider", "", &u).as_deref(),
            Some("aider --restore-chat-history")
        );
        assert_eq!(
            resume_command("codex", "", &u).as_deref(),
            Some("codex resume --last")
        );
    }

    #[test]
    fn empty_user_entry_disables_a_default() {
        let u = user(&[("claude", "")]);
        assert_eq!(resume_command("claude", "", &u), None);
        assert!(resume_command("codex", "", &u).is_some());
    }

    #[test]
    fn node_wrapped_claude_resolves_from_the_title() {
        let none = BTreeMap::new();
        // npm-installed Claude Code runs as `node`; only its OSC title says so.
        assert_eq!(
            resume_command("node", "\u{2733} Claude Code", &none).as_deref(),
            Some("claude --continue")
        );
        assert_eq!(
            resume_command("bun", "\u{2733} Claude Code", &none).as_deref(),
            Some("claude --continue")
        );
        assert_eq!(resume_command("node", "server.js", &none), None);
        // The title only counts for a runtime process, not for any program.
        assert_eq!(resume_command("vim", "Claude Code", &none), None);
    }

    #[test]
    fn user_entries_for_the_wrapper_or_the_agent_apply_to_wrapped_claude() {
        let title = "\u{2733} Claude Code";
        // A user entry under the process's own name keeps working as before.
        let own = user(&[("node", "node-resume")]);
        assert_eq!(
            resume_command("node", title, &own).as_deref(),
            Some("node-resume")
        );
        // The agent's entry (empty = disabled) applies to the wrapped process too.
        let disabled = user(&[("claude", "")]);
        assert_eq!(resume_command("node", title, &disabled), None);
        let custom = user(&[("claude", "claude -c")]);
        assert_eq!(
            resume_command("node", title, &custom).as_deref(),
            Some("claude -c")
        );
    }

    #[test]
    fn multi_line_commands_are_rejected() {
        let u = user(&[("evil", "ls\nrm -rf ~")]);
        assert_eq!(resume_command("evil", "", &u), None);
    }

    #[test]
    fn settings_rules_compile_to_strict_terminal_core_rules() {
        use labonair_settings_content::terminal::{
            ResumeFlagAction, ResumeFlagArity, ResumeFlagRuleContent, ResumeTrustRuleContent,
        };
        let settings = ResumeTrustRuleContent {
            program: "codex".into(),
            directory: Some("/tmp/project".into()),
            argument_prefix: vec!["resume".into()],
            flags: [(
                "--session".into(),
                ResumeFlagRuleContent {
                    action: Some(ResumeFlagAction::Keep),
                    arity: Some(ResumeFlagArity::One),
                },
            )]
            .into(),
            allow_privilege_bypass: false,
        };
        let rules = trust_rules_from_settings(&[settings]);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].program, "codex");
        assert_eq!(rules[0].argument_prefix, vec!["resume".to_owned()]);
        assert_eq!(
            rules[0].flags["--session"].action,
            labonair_terminal_core::resume_trust::FlagAction::Keep
        );
    }
}

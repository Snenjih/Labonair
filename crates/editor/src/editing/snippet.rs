// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Snippet sessions: numbered tabstops and variable resolution.

use super::*;

/// A typed snippet session with numbered tabstops and resolved variables.
/// Snippet text stays in the buffer while the active navigation state remains
/// transient and follows document edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetSession {
    pub text: String,
    pub placeholders: Vec<TextRange>,
    pub active: usize,
}

impl SnippetSession {
    pub fn parse(template: &str) -> Self {
        Self::parse_with_variables(template, |_| None)
    }

    pub fn parse_with_variables(
        template: &str,
        mut resolve_variable: impl FnMut(&str) -> Option<String>,
    ) -> Self {
        let mut text = String::new();
        let mut tabstops = Vec::new();
        let mut at = 0;
        while at < template.len() {
            let rest = &template[at..];
            if let Some(escaped) = rest.strip_prefix("\\$") {
                text.push('$');
                at += rest.len() - escaped.len();
                continue;
            }
            if let Some(after_dollar) = rest.strip_prefix('$') {
                if let Some(opened) = after_dollar.strip_prefix('{') {
                    if let Some(end) = opened.find('}') {
                        let body = &opened[..end];
                        if let Some((index, default)) = parse_numeric_tabstop(body) {
                            let start = text.len();
                            text.push_str(default);
                            tabstops.push((index, TextRange::new(start, text.len())));
                            at += 3 + end;
                            continue;
                        }
                        if let Some((name, default)) = parse_snippet_variable(body) {
                            if let Some(value) =
                                resolve_variable(name).or_else(|| default.map(str::to_owned))
                            {
                                text.push_str(&value);
                                at += 3 + end;
                                continue;
                            }
                        }
                        let literal_end = at + 2 + end;
                        text.push_str(&template[at..=literal_end]);
                        at = literal_end + 1;
                        continue;
                    }
                } else {
                    let digit_len = after_dollar.bytes().take_while(u8::is_ascii_digit).count();
                    if digit_len > 0 {
                        if let Ok(index) = after_dollar[..digit_len].parse::<u32>() {
                            let position = text.len();
                            tabstops.push((index, TextRange::new(position, position)));
                            at += 1 + digit_len;
                            continue;
                        }
                    } else {
                        let variable_len = after_dollar
                            .bytes()
                            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                            .count();
                        if variable_len > 0 && after_dollar.as_bytes()[0].is_ascii_alphabetic() {
                            if let Some(value) = resolve_variable(&after_dollar[..variable_len]) {
                                text.push_str(&value);
                                at += 1 + variable_len;
                                continue;
                            }
                        }
                    }
                }
            }

            let character = rest.chars().next().unwrap_or_default();
            text.push(character);
            at += character.len_utf8();
        }

        tabstops.sort_by_key(|(index, _)| (*index == 0, *index));
        let mut placeholders = Vec::with_capacity(tabstops.len());
        let mut previous_index = None;
        for (index, range) in tabstops {
            if previous_index != Some(index) {
                placeholders.push(range);
                previous_index = Some(index);
            }
        }
        Self {
            text,
            placeholders,
            active: 0,
        }
    }

    pub fn active_placeholder(&self) -> Option<TextRange> {
        self.placeholders.get(self.active).copied()
    }

    pub fn has_placeholders(&self) -> bool {
        !self.placeholders.is_empty()
    }

    pub fn has_next_tabstop(&self) -> bool {
        self.active + 1 < self.placeholders.len()
    }

    pub fn has_previous_tabstop(&self) -> bool {
        self.active > 0 && self.active < self.placeholders.len()
    }

    pub fn advance(&mut self) -> Option<TextRange> {
        if !self.has_next_tabstop() {
            return None;
        }
        self.active += 1;
        self.active_placeholder()
    }

    pub fn retreat(&mut self) -> Option<TextRange> {
        if !self.has_previous_tabstop() {
            return None;
        }
        self.active -= 1;
        self.active_placeholder()
    }
}

fn parse_snippet_variable(body: &str) -> Option<(&str, Option<&str>)> {
    let (name, default) = body
        .split_once(':')
        .map_or((body, None), |(name, default)| (name, Some(default)));
    let mut bytes = name.bytes();
    let first = bytes.next()?;
    if !first.is_ascii_alphabetic() && first != b'_' {
        return None;
    }
    if !bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
        return None;
    }
    Some((name, default))
}

fn parse_numeric_tabstop(body: &str) -> Option<(u32, &str)> {
    let digit_len = body.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len == 0 {
        return None;
    }
    let index = body[..digit_len].parse::<u32>().ok()?;
    let suffix = &body[digit_len..];
    let default = if suffix.is_empty() {
        ""
    } else if let Some(default) = suffix.strip_prefix(':') {
        default
    } else {
        let choices = suffix
            .strip_prefix('|')
            .and_then(|choices| choices.strip_suffix('|'))?;
        choices.split(',').next().unwrap_or("")
    };
    Some((index, default))
}

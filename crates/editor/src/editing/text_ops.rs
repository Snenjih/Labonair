// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure text, bracket and selection helpers behind the editing intents.

use super::*;

pub(super) fn word_delete_boundary(
    text: &str,
    offset: usize,
    forward: bool,
    subword: bool,
) -> usize {
    let characters = text.char_indices().collect::<Vec<_>>();
    let mut index = characters.partition_point(|(start, _)| *start < offset);
    if forward {
        while index < characters.len() && !is_word_char(characters[index].1) {
            index += 1;
        }
        if index == characters.len() {
            return text.len();
        }
        index += 1;
        while index < characters.len()
            && is_word_char(characters[index].1)
            && (!subword || !is_subword_boundary(&characters, index))
        {
            index += 1;
        }
        characters
            .get(index)
            .map_or(text.len(), |(start, _)| *start)
    } else {
        while index > 0 && !is_word_char(characters[index - 1].1) {
            index -= 1;
        }
        while index > 0
            && is_word_char(characters[index - 1].1)
            && (!subword || !is_subword_boundary(&characters, index))
        {
            index -= 1;
        }
        characters.get(index).map_or(0, |(start, _)| *start)
    }
}

pub(super) fn merge_ranges(mut ranges: Vec<TextRange>) -> Vec<TextRange> {
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<TextRange> = Vec::with_capacity(ranges.len());
    for range in ranges.into_iter().filter(|range| !range.is_empty()) {
        if let Some(previous) = merged.last_mut() {
            if range.start <= previous.end {
                previous.end = previous.end.max(range.end);
                continue;
            }
        }
        merged.push(range);
    }
    merged
}

pub(super) fn is_subword_boundary(characters: &[(usize, char)], index: usize) -> bool {
    let Some((_, right)) = characters.get(index) else {
        return false;
    };
    let Some((_, left)) = index.checked_sub(1).and_then(|index| characters.get(index)) else {
        return false;
    };
    if !is_word_char(*left) || !is_word_char(*right) || *left == '_' || *right == '_' {
        return true;
    }
    if left.is_numeric() != right.is_numeric() || (left.is_lowercase() && right.is_uppercase()) {
        return true;
    }
    left.is_uppercase()
        && right.is_uppercase()
        && characters
            .get(index + 1)
            .is_some_and(|(_, next)| next.is_lowercase())
}

pub(super) fn rewrap_lines(lines: &[String], columns: usize) -> Option<String> {
    let first = lines.first()?;
    let indentation_len = first.len() - first.trim_start().len();
    let indentation = &first[..indentation_len];
    let first_content = &first[indentation_len..];
    let comment_marker = ["///", "//", "#", "*", "--", ";", "%"]
        .into_iter()
        .find(|marker| first_content.starts_with(marker));
    let repeat_comment_marker = comment_marker.is_some_and(|marker| {
        lines.iter().all(|line| {
            let content = line.trim_start();
            content.starts_with(marker)
        })
    });
    let marker = repeat_comment_marker.then_some(comment_marker).flatten();
    let marker_spacing = marker
        .filter(|marker| {
            first_content[marker.len()..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
        })
        .map(|_| " ")
        .unwrap_or("");
    let prefix = match marker {
        Some(marker) => format!("{indentation}{marker}{marker_spacing}"),
        None => indentation.to_string(),
    };
    let words = lines
        .iter()
        .flat_map(|line| {
            let mut content = line.trim_start();
            if let Some(marker) = marker {
                content = content.strip_prefix(marker).unwrap_or(content).trim_start();
            }
            content.split_whitespace()
        })
        .collect::<Vec<_>>();
    if words.is_empty() {
        return None;
    }

    let prefix_columns = prefix.chars().count();
    let width = columns.max(prefix_columns.saturating_add(1)).max(1);
    let mut output = Vec::new();
    let mut current = prefix.clone();
    let mut current_columns = prefix_columns;
    for word in words {
        let word_columns = word.chars().count();
        let separator_columns = usize::from(current_columns > prefix_columns);
        if current_columns + separator_columns + word_columns > width
            && current_columns > prefix_columns
        {
            output.push(current);
            current = prefix.clone();
            current_columns = prefix_columns;
        }
        if current_columns > prefix_columns {
            current.push(' ');
            current_columns += 1;
        }
        current.push_str(word);
        current_columns += word_columns;
    }
    output.push(current);
    Some(output.join("\n"))
}

pub(super) fn mapped_selections(before: &SelectionSet, edits: &[Edit]) -> SelectionSet {
    let selections = before
        .selections()
        .iter()
        .map(|selection| {
            let empty = selection.anchor.offset() == selection.head.offset();
            let affinity = if empty {
                AnchorAffinity::After
            } else {
                AnchorAffinity::Before
            };
            let anchor = map_offset(selection.anchor.offset(), edits, affinity);
            let head = map_offset(selection.head.offset(), edits, AnchorAffinity::After);
            Selection {
                anchor: Anchor::new(anchor, AnchorAffinity::Before),
                head: Anchor::new(head, AnchorAffinity::After),
            }
        })
        .collect::<Vec<_>>();
    SelectionSet::from_selections(selections, before.primary_index())
}

pub(super) fn vertical_target_line(line: usize, below: bool, line_count: usize) -> Option<usize> {
    let target = if below {
        line.checked_add(1)?
    } else {
        line.checked_sub(1)?
    };
    (target < line_count).then_some(target)
}

pub(super) fn map_offset(mut offset: usize, edits: &[Edit], affinity: AnchorAffinity) -> usize {
    let mut delta = 0isize;
    for edit in edits {
        let start = if delta < 0 {
            edit.range.start.saturating_sub(delta.unsigned_abs())
        } else {
            edit.range.start.saturating_add(delta as usize)
        };
        let end = start.saturating_add(edit.range.len());
        let mut anchor = Anchor::new(offset, affinity);
        anchor.map_through(TextRange::new(start, end), edit.replacement.len());
        offset = anchor.offset();
        delta = delta.saturating_add(edit.replacement.len() as isize - edit.range.len() as isize);
    }
    offset
}

pub(super) fn previous_char_range(snapshot: &BufferSnapshot, at: usize) -> TextRange {
    if at == 0 {
        return TextRange::new(at, at);
    }
    let text = snapshot.text();
    let start = text[..at]
        .char_indices()
        .next_back()
        .map_or(0, |(index, _)| index);
    TextRange::new(start, at)
}

pub(super) fn next_char_range(snapshot: &BufferSnapshot, at: usize) -> TextRange {
    let text = snapshot.text();
    let Some(ch) = text[at..].chars().next() else {
        return TextRange::new(at, at);
    };
    TextRange::new(at, at + ch.len_utf8())
}

pub(super) fn move_position(
    snapshot: &BufferSnapshot,
    position: Position,
    motion: Motion,
) -> Position {
    let line_len = snapshot.line_len(position.line);
    match motion {
        Motion::Left => previous_char_position(snapshot, position),
        Motion::Right => next_char_position(snapshot, position),
        Motion::Up => Position::new(position.line.saturating_sub(1), position.column),
        Motion::Down => Position::new(
            (position.line + 1).min(snapshot.line_count().saturating_sub(1)),
            position.column,
        ),
        Motion::LineStart => Position::new(position.line, 0),
        Motion::LineEnd => Position::new(position.line, line_len),
        Motion::DocStart => Position::default(),
        Motion::DocEnd => snapshot.end(),
        Motion::WordLeft => word_position(snapshot, position, false),
        Motion::WordRight => word_position(snapshot, position, true),
        Motion::PageUp(lines) => {
            Position::new(position.line.saturating_sub(lines), position.column)
        }
        Motion::PageDown(lines) => Position::new(
            (position.line + lines).min(snapshot.line_count().saturating_sub(1)),
            position.column,
        ),
    }
}

pub(super) fn previous_char_position(snapshot: &BufferSnapshot, position: Position) -> Position {
    if position.column > 0 {
        Position::new(position.line, position.column - 1)
    } else if position.line > 0 {
        Position::new(position.line - 1, snapshot.line_len(position.line - 1))
    } else {
        position
    }
}

pub(super) fn next_char_position(snapshot: &BufferSnapshot, position: Position) -> Position {
    if position.column < snapshot.line_len(position.line) {
        Position::new(position.line, position.column + 1)
    } else if position.line + 1 < snapshot.line_count() {
        Position::new(position.line + 1, 0)
    } else {
        position
    }
}

pub(super) fn word_position(
    snapshot: &BufferSnapshot,
    position: Position,
    forward: bool,
) -> Position {
    let chars = snapshot.line(position.line).chars().collect::<Vec<_>>();
    if forward {
        let mut column = position.column;
        while column < chars.len() && !is_word_char(chars[column]) {
            column += 1;
        }
        while column < chars.len() && is_word_char(chars[column]) {
            column += 1;
        }
        Position::new(position.line, column)
    } else {
        let mut column = position.column;
        while column > 0 && !is_word_char(chars[column - 1]) {
            column -= 1;
        }
        while column > 0 && is_word_char(chars[column - 1]) {
            column -= 1;
        }
        Position::new(position.line, column)
    }
}

pub(super) fn word_at(snapshot: &BufferSnapshot, at: usize) -> Option<String> {
    word_range(snapshot, at).map(|range| snapshot.text_range(range))
}

pub(super) fn word_range(snapshot: &BufferSnapshot, at: usize) -> Option<TextRange> {
    let position = snapshot.byte_to_position(at);
    let line = snapshot.line(position.line);
    let chars = line.chars().collect::<Vec<_>>();
    if position.column >= chars.len() || !is_word_char(chars[position.column]) {
        return None;
    }
    let mut start = position.column;
    let mut end = position.column + 1;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    let base = snapshot.line_start_byte(position.line);
    let start_byte = base
        + line
            .char_indices()
            .nth(start)
            .map_or(line.len(), |(b, _)| b);
    let end_byte = base + line.char_indices().nth(end).map_or(line.len(), |(b, _)| b);
    Some(TextRange::new(start_byte, end_byte))
}

pub(super) fn line_range(snapshot: &BufferSnapshot, at: usize) -> Option<TextRange> {
    let line = snapshot.byte_to_position(at).line;
    (line < snapshot.line_count()).then(|| {
        let start = snapshot.line_start_byte(line);
        let end = snapshot.line_end_byte(line);
        TextRange::new(start, end)
    })
}

pub(super) fn enclosing_bracket_range(
    snapshot: &BufferSnapshot,
    range: TextRange,
) -> Option<TextRange> {
    let text = snapshot.text();
    let mut best = None;
    for (offset, character) in text[..range.start].char_indices() {
        if !matches!(character, '(' | '[' | '{') {
            continue;
        }
        let Some(close) = matching_bracket(&text, offset) else {
            continue;
        };
        let candidate = TextRange::new(offset, close + 1);
        if candidate.start <= range.start
            && candidate.end >= range.end
            && candidate.len() > range.len()
            && best.is_none_or(|current: TextRange| candidate.len() < current.len())
        {
            best = Some(candidate);
        }
    }
    best
}

pub(super) fn inner_bracket_range(
    snapshot: &BufferSnapshot,
    range: TextRange,
) -> Option<TextRange> {
    if range.len() < 2 {
        return None;
    }
    let text = snapshot.text();
    let open = *text.as_bytes().get(range.start)? as char;
    if !matches!(open, '(' | '[' | '{')
        || matching_bracket(&text, range.start) != Some(range.end - 1)
    {
        return None;
    }
    Some(TextRange::new(range.start + 1, range.end - 1))
}

pub fn matching_bracket(text: &str, offset: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let bracket = *bytes.get(offset)? as char;
    let (close, direction) = match bracket {
        '(' => (')', 1isize),
        '[' => (']', 1),
        '{' => ('}', 1),
        ')' => ('(', -1),
        ']' => ('[', -1),
        '}' => ('{', -1),
        _ => return None,
    };
    let mut depth = 0usize;
    let mut index = offset as isize + direction;
    while index >= 0 && (index as usize) < bytes.len() {
        let current = bytes[index as usize] as char;
        if current == bracket {
            depth += 1;
        }
        if current == close {
            if depth == 0 {
                return Some(index as usize);
            }
            depth -= 1;
        }
        index += direction;
    }
    None
}

pub fn auto_indent(text: &str, offset: usize, unit: &str) -> String {
    let end = offset.min(text.len());
    let end = (0..=end)
        .rev()
        .find(|index| text.is_char_boundary(*index))
        .unwrap_or(0);
    let before = &text[..end];
    let line = before.rsplit('\n').next().unwrap_or_default();
    let leading = line
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .collect::<String>();
    let trimmed = line.trim_end();
    if trimmed.ends_with('{') || trimmed.ends_with('[') || trimmed.ends_with('(') {
        format!("{leading}{unit}")
    } else {
        leading
    }
}

pub(super) fn markdown_list_continuation(
    snapshot: &BufferSnapshot,
    caret: usize,
) -> Option<(TextRange, String)> {
    let position = snapshot.byte_to_position(caret);
    if caret != snapshot.line_end_byte(position.line) {
        return None;
    }
    let line = snapshot.line(position.line);
    let indentation_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let indentation = &line[..indentation_len];
    let content = &line[indentation_len..];
    let (marker, item_text) = markdown_list_marker(content)?;
    if item_text.trim().is_empty() {
        let marker_start = snapshot.line_start_byte(position.line) + indentation_len;
        return Some((
            TextRange::new(marker_start, caret),
            format!("\n{indentation}"),
        ));
    }
    Some((
        TextRange::new(caret, caret),
        format!("\n{indentation}{marker}"),
    ))
}

pub(super) fn markdown_list_marker(content: &str) -> Option<(String, &str)> {
    for marker in ["- ", "* ", "+ ", "> "] {
        if let Some(item_text) = content.strip_prefix(marker) {
            return Some((marker.to_string(), item_text));
        }
    }
    if matches!(content, "-" | "*" | "+" | ">") {
        return Some((format!("{content} "), ""));
    }

    let digits_end = content
        .char_indices()
        .find_map(|(index, character)| (!character.is_ascii_digit()).then_some(index))
        .unwrap_or(content.len());
    if digits_end == 0 {
        return None;
    }
    let digits = &content[..digits_end];
    let suffix = &content[digits_end..];
    for ending in [". ", ") "] {
        if let Some(item_text) = suffix.strip_prefix(ending) {
            let number = digits.parse::<u64>().ok()?;
            return Some((format!("{}{}", number.saturating_add(1), ending), item_text));
        }
    }
    for ending in ['.', ')'] {
        if suffix == ending.to_string() {
            let number = digits.parse::<u64>().ok()?;
            return Some((format!("{}{} ", number.saturating_add(1), ending), ""));
        }
    }
    None
}

pub(super) fn matching_pair(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '\'' => Some('\''),
        '"' => Some('"'),
        _ => None,
    }
}

pub(super) fn closing_bracket(ch: char) -> Option<char> {
    matches!(ch, ')' | ']' | '}' | '\'' | '"').then_some(ch)
}

pub(super) fn opening_tag_name_before(
    snapshot: &BufferSnapshot,
    offset: usize,
    language: Language,
) -> Option<String> {
    let text = snapshot.text();
    let offset = offset.min(text.len());
    let prefix = &text[..offset];
    let open = prefix.rfind('<')?;
    let tag = &prefix[open + 1..];
    if tag.contains('>')
        || tag
            .trim_start()
            .chars()
            .next()
            .is_some_and(|character| matches!(character, '/' | '!' | '?'))
    {
        return None;
    }
    let name_end = tag
        .char_indices()
        .find_map(|(index, character)| {
            (!character.is_ascii_alphanumeric() && !matches!(character, '-' | '_' | ':' | '.'))
                .then_some(index)
        })
        .unwrap_or(tag.len());
    let name = &tag[..name_end];
    if name.is_empty() || !name.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let attributes = &tag[name_end..];
    if attributes.trim_end().ends_with('/') || has_unclosed_attribute_quote(attributes) {
        return None;
    }
    if language == Language::Html && is_void_html_tag(name) {
        return None;
    }
    Some(name.to_string())
}

pub(super) fn has_unclosed_attribute_quote(attributes: &str) -> bool {
    let mut quote = None;
    let mut escaped = false;
    for character in attributes.chars() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if matches!(character, '\'' | '"') {
            if quote == Some(character) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(character);
            }
        }
    }
    quote.is_some()
}

pub(super) fn is_void_html_tag(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

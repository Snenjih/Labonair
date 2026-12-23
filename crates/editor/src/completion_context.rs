// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Completion helpers that depend only on document state: selection
//! movement, the replaced word range and snippet variable resolution.

use crate::buffer::{BufferSnapshot, Position, TextRange};
use crate::document::Document;
use crate::editing::SnippetSession;
use crate::language_services::CompletionKind;
use crate::search::{is_word_char, word_at_cursor};

pub const MAX_COMPLETION_ITEMS: usize = 50;

pub fn next_completion_selection(current: usize, item_count: usize, delta: isize) -> usize {
    if item_count == 0 {
        return 0;
    }
    let current = current.min(item_count - 1) as isize;
    (current + delta).rem_euclid(item_count as isize) as usize
}

pub fn completion_kind_label(kind: CompletionKind) -> &'static str {
    match kind {
        CompletionKind::Keyword => "keyword",
        CompletionKind::Function => "function",
        CompletionKind::Variable => "variable",
        CompletionKind::Type => "type",
        CompletionKind::Field => "field",
        CompletionKind::Snippet => "snippet",
        CompletionKind::Text => "text",
    }
}

pub fn completion_range(doc: &Document, snapshot: &BufferSnapshot) -> TextRange {
    let line = snapshot.line(doc.cursor.line);
    let chars = line.chars().collect::<Vec<_>>();
    let end = doc.cursor.column.min(chars.len());
    let start = chars[..end]
        .iter()
        .rposition(|ch| !is_word_char(*ch))
        .map_or(0, |index| index + 1);
    TextRange::new(
        snapshot.position_to_byte(Position::new(doc.cursor.line, start)),
        snapshot.position_to_byte(Position::new(doc.cursor.line, end)),
    )
}

pub fn parse_completion_snippet(doc: &Document, template: &str) -> SnippetSession {
    let snapshot = doc.snapshot();
    let cursor = doc.cursor;
    let line = snapshot.line(cursor.line).to_owned();
    let current_word = word_at_cursor(&line, cursor.column).unwrap_or_default();
    let selected_text = doc.selected_text().unwrap_or_default();
    let file_path = doc.file_path().map(std::path::Path::to_path_buf);
    SnippetSession::parse_with_variables(template, |name| match name {
        "TM_FILENAME" => file_path.as_deref().and_then(|path| {
            path.file_name()
                .map(|value| value.to_string_lossy().into_owned())
        }),
        "TM_FILENAME_BASE" => file_path.as_deref().and_then(|path| {
            path.file_stem()
                .map(|value| value.to_string_lossy().into_owned())
        }),
        "TM_FILEPATH" => file_path
            .as_deref()
            .map(|path| path.to_string_lossy().into_owned()),
        "TM_DIRECTORY" => file_path.as_deref().and_then(|path| {
            path.parent()
                .map(|value| value.to_string_lossy().into_owned())
        }),
        "TM_CURRENT_LINE" => Some(line.clone()),
        "TM_CURRENT_WORD" => Some(current_word.clone()),
        "TM_SELECTED_TEXT" => Some(selected_text.clone()),
        "TM_LINE_INDEX" => Some(cursor.line.to_string()),
        "TM_LINE_NUMBER" => Some(cursor.line.saturating_add(1).to_string()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Motion;

    #[test]
    fn completion_selection_moves_and_wraps() {
        assert_eq!(next_completion_selection(0, 3, -1), 2);
        assert_eq!(next_completion_selection(2, 3, 1), 0);
        assert_eq!(next_completion_selection(99, 3, -1), 1);
        assert_eq!(next_completion_selection(4, 0, 1), 0);
    }

    #[test]
    fn snippet_variables_resolve_file_line_and_word_context() {
        let mut doc = Document::from_file("src/main.rs".into(), "let value = word", 1);
        doc.move_caret(Motion::DocEnd, false);
        let snapshot = doc.snapshot();
        let range = completion_range(&doc, &snapshot);
        assert_eq!(&snapshot.text()[range.start..range.end], "word");

        let session = parse_completion_snippet(
            &doc,
            "${TM_FILENAME_BASE}:${TM_CURRENT_WORD}:${TM_LINE_NUMBER}:${1:arg}",
        );
        assert_eq!(session.text, "main:word:1:arg");
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Typed editing intents and editor-owned editing behavior.
//!
//! The implementation operates on [`Document`] transactions. It never keeps
//! a second text representation, so multi-cursor edits, undo, and lifecycle
//! checks use the same canonical buffer as the existing editor adapter.

use crate::buffer::{
    Anchor, AnchorAffinity, BufferSnapshot, Edit, EditSource, Position, Selection, SelectionSet,
    TextRange,
};
use crate::document::{Document, Motion};
use crate::language::Language;
use crate::search::{find_all, is_word_char, SearchQuery};
use crate::symbols::{larger_syntax_ranges, smaller_syntax_ranges};

mod snippet;
mod text_ops;

pub use snippet::SnippetSession;
use text_ops::*;
pub use text_ops::{auto_indent, matching_bracket};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditIntent {
    Insert(String),
    /// Type while replacing the character under each empty caret, inserting
    /// at end-of-line. Used by Vim Replace mode.
    InsertOvertype(String),
    /// Replace each selection with its matching text, or broadcast one value
    /// when only one is provided. Used for multi-cursor paste.
    InsertMany(Vec<String>),
    DeleteBackward,
    DeleteBracketPairBackward,
    DeleteForward,
    /// Remove non-empty selections without deleting at empty carets.
    DeleteSelections,
    DeleteLine,
    JoinLines,
    DeleteTo(DeleteTarget),
    KillToLineEnd,
    Rewrap {
        columns: usize,
    },
    Move {
        motion: Motion,
        extend: bool,
    },
    AddCursor(Position),
    AddCursorAbove,
    AddCursorBelow,
    SelectNextOccurrence,
    SelectPreviousOccurrence,
    SelectAllOccurrences,
    SelectLine,
    SelectAll,
    UndoSelection,
    RedoSelection,
    DuplicateSelection,
    /// Move the sole non-empty selection to a byte offset in the current
    /// buffer. The offset is measured before the move and the operation is a
    /// single undoable transaction.
    MoveSelectionTo {
        offset: usize,
    },
    ExpandSelection,
    ShrinkSelection,
    DuplicateLines,
    MoveLines {
        down: bool,
    },
    Transpose,
    ToggleComment,
    Indent {
        unit: String,
    },
    Outdent {
        unit: String,
    },
    AutoIndent {
        unit: String,
    },
    TypeBracket(char),
    TypeTagClose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteTarget {
    LineStart,
    LineEnd,
    PreviousWordStart,
    NextWordEnd,
    PreviousSubwordStart,
    NextSubwordEnd,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorViewEvent {
    EditApplied {
        source: EditSource,
        edit_count: usize,
    },
    SelectionChanged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorCommandResult {
    pub changed: bool,
    pub events: Vec<EditorViewEvent>,
}

impl EditorCommandResult {
    fn unchanged() -> Self {
        Self {
            changed: false,
            events: Vec::new(),
        }
    }

    fn changed(event: EditorViewEvent) -> Self {
        Self {
            changed: true,
            events: vec![event],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorCommand {
    Edit(EditIntent),
}

/// The smallest typed command boundary needed by a workspace/editor view.
pub trait EditorCommandSink {
    fn execute(&mut self, command: EditorCommand) -> EditorCommandResult;
}

pub trait EditorSnapshotStream {
    fn snapshot(&self) -> EditorViewSnapshot;
}

#[derive(Clone, Debug)]
pub struct EditorViewSnapshot {
    pub buffer: BufferSnapshot,
    pub selections: SelectionSet,
}

/// Editor-owned state for a tab or standalone editor surface. Workspace can
/// host this value through the typed command/snapshot traits without owning
/// document selections.
pub struct EditorState {
    document: Document,
}

impl EditorState {
    pub fn new(document: Document) -> Self {
        Self { document }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }
}

impl EditorSnapshotStream for EditorState {
    fn snapshot(&self) -> EditorViewSnapshot {
        EditorViewSnapshot {
            buffer: self.document.snapshot(),
            selections: self.document.selection_set(),
        }
    }
}

impl EditorCommandSink for EditorState {
    fn execute(&mut self, command: EditorCommand) -> EditorCommandResult {
        match command {
            EditorCommand::Edit(intent) => self.document.execute_edit(intent),
        }
    }
}

impl Document {
    /// Execute one semantic editing intent against the canonical buffer.
    pub fn execute_edit(&mut self, intent: EditIntent) -> EditorCommandResult {
        match intent {
            EditIntent::Insert(text) => self.multi_insert(&text),
            EditIntent::InsertOvertype(text) => self.multi_overtype(&text),
            EditIntent::InsertMany(texts) => self.multi_insert_many(&texts),
            EditIntent::DeleteBackward => self.multi_delete(false),
            EditIntent::DeleteBracketPairBackward => self.delete_bracket_pair_backward(),
            EditIntent::DeleteForward => self.multi_delete(true),
            EditIntent::DeleteSelections => self.delete_selections(),
            EditIntent::DeleteLine => self.delete_lines(),
            EditIntent::JoinLines => self.join_lines(),
            EditIntent::DeleteTo(target) => self.delete_to(target),
            EditIntent::KillToLineEnd => self.kill_to_line_end(),
            EditIntent::Rewrap { columns } => self.rewrap(columns),
            EditIntent::Move { motion, extend } => self.multi_move(motion, extend),
            EditIntent::AddCursor(position) => self.add_cursor(position),
            EditIntent::AddCursorAbove => self.add_cursors_vertical(false),
            EditIntent::AddCursorBelow => self.add_cursors_vertical(true),
            EditIntent::SelectNextOccurrence => self.select_next_occurrence(),
            EditIntent::SelectPreviousOccurrence => self.select_previous_occurrence(),
            EditIntent::SelectAllOccurrences => self.select_all_occurrences(),
            EditIntent::SelectLine => self.select_lines(),
            EditIntent::SelectAll => self.select_all_intent(),
            EditIntent::UndoSelection => self.selection_history_step(false),
            EditIntent::RedoSelection => self.selection_history_step(true),
            EditIntent::DuplicateSelection => self.duplicate_selection(),
            EditIntent::MoveSelectionTo { offset } => self.move_selection_to(offset),
            EditIntent::ExpandSelection => self.expand_selection(),
            EditIntent::ShrinkSelection => self.shrink_selection(),
            EditIntent::DuplicateLines => self.duplicate_lines(),
            EditIntent::MoveLines { down } => self.move_lines(down),
            EditIntent::Transpose => self.transpose(),
            EditIntent::ToggleComment => self.toggle_comment(),
            EditIntent::Indent { unit } => self.indent_lines(&unit, false),
            EditIntent::Outdent { unit } => self.indent_lines(&unit, true),
            EditIntent::AutoIndent { unit } => self.insert_auto_indent(&unit),
            EditIntent::TypeBracket(ch) => self.type_bracket(ch),
            EditIntent::TypeTagClose => self.type_tag_close(),
        }
    }

    fn multi_insert(&mut self, text: &str) -> EditorCommandResult {
        if text.is_empty() {
            return EditorCommandResult::unchanged();
        }
        let selections = self.selection_set();
        let snapshot = self.snapshot();
        let targets = selections
            .ranges(&snapshot)
            .into_iter()
            .map(|range| (range, text.to_string()))
            .collect::<Vec<_>>();
        self.apply_targets(targets, text.chars().count() == 1, EditSource::Typing, None)
    }

    fn multi_overtype(&mut self, text: &str) -> EditorCommandResult {
        if text.is_empty() {
            return EditorCommandResult::unchanged();
        }
        let snapshot = self.snapshot();
        let targets = self
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .map(|range| {
                let overtype_range = if range.is_empty() {
                    let next = next_char_range(&snapshot, range.start);
                    if snapshot.text_range(next) == "\n" {
                        TextRange::new(range.start, range.start)
                    } else {
                        next
                    }
                } else {
                    range
                };
                (overtype_range, text.to_string())
            })
            .collect();
        self.apply_targets(targets, text.chars().count() == 1, EditSource::Typing, None)
    }

    fn multi_insert_many(&mut self, texts: &[String]) -> EditorCommandResult {
        if texts.is_empty() {
            return EditorCommandResult::unchanged();
        }
        let selections = self.selection_set();
        if texts.len() != 1 && texts.len() != selections.len() {
            return EditorCommandResult::unchanged();
        }
        let snapshot = self.snapshot();
        let targets = selections
            .ranges(&snapshot)
            .into_iter()
            .enumerate()
            .map(|(index, range)| {
                let replacement = if texts.len() == 1 {
                    texts[0].clone()
                } else {
                    texts[index].clone()
                };
                (range, replacement)
            })
            .collect();
        self.apply_targets(targets, false, EditSource::Paste, Some("Paste".into()))
    }

    fn delete_selections(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let targets = self
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .filter(|range| !range.is_empty())
            .map(|range| (range, String::new()))
            .collect();
        self.apply_targets(targets, false, EditSource::Delete, Some("Cut".into()))
    }

    fn delete_lines(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let mut lines = self
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .flat_map(|range| {
                let start = snapshot.byte_to_position(range.start).line;
                let end_position = snapshot.byte_to_position(range.end);
                let end =
                    if !range.is_empty() && end_position.column == 0 && end_position.line > start {
                        end_position.line - 1
                    } else {
                        end_position.line
                    };
                start..=end.max(start)
            })
            .collect::<Vec<_>>();
        lines.sort_unstable();
        lines.dedup();
        let Some(first_line) = lines.first().copied() else {
            return EditorCommandResult::unchanged();
        };

        let mut groups = Vec::new();
        let mut group_start = first_line;
        let mut group_end = first_line;
        for line in lines.into_iter().skip(1) {
            if line == group_end + 1 {
                group_end = line;
            } else {
                groups.push((group_start, group_end));
                group_start = line;
                group_end = line;
            }
        }
        groups.push((group_start, group_end));

        let last_document_line = snapshot.line_count().saturating_sub(1);
        let targets = groups
            .into_iter()
            .map(|(first, last)| {
                let start = if last == last_document_line && first > 0 {
                    snapshot.line_end_byte(first - 1)
                } else {
                    snapshot.line_start_byte(first)
                };
                let end = if last < last_document_line {
                    snapshot.line_start_byte(last + 1)
                } else {
                    snapshot.line_end_byte(last)
                };
                (TextRange::new(start, end), String::new())
            })
            .filter(|(range, _)| !range.is_empty())
            .collect();
        self.apply_targets(
            targets,
            false,
            EditSource::Delete,
            Some("Delete lines".into()),
        )
    }

    fn join_lines(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let last_line = snapshot.line_count().saturating_sub(1);
        let mut boundaries = self
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .flat_map(|range| {
                let start = snapshot.byte_to_position(range.start).line;
                let end = snapshot.byte_to_position(range.end).line;
                let end_exclusive = if range.is_empty() || start == end {
                    start.saturating_add(1)
                } else {
                    end
                };
                start..end_exclusive.min(last_line)
            })
            .collect::<Vec<_>>();
        boundaries.sort_unstable();
        boundaries.dedup();
        let targets = boundaries
            .into_iter()
            .map(|line| {
                let left = snapshot.line(line);
                let right = snapshot.line(line + 1);
                let trimmed_right = right.trim_start();
                let indentation_bytes = right.len() - trimmed_right.len();
                let replacement = if !left.is_empty() && !trimmed_right.is_empty() {
                    " "
                } else {
                    ""
                };
                let start = snapshot.line_end_byte(line);
                let end = snapshot.line_start_byte(line + 1) + indentation_bytes;
                (TextRange::new(start, end), replacement.to_string())
            })
            .collect();
        self.apply_targets(
            targets,
            false,
            EditSource::Typing,
            Some("Join lines".into()),
        )
    }

    fn delete_to(&mut self, target: DeleteTarget) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let text = snapshot.text();
        let ranges = self
            .selection_set()
            .selections()
            .iter()
            .filter_map(|selection| {
                let range = selection.range().resolve(&snapshot);
                if !range.is_empty() {
                    return Some(range);
                }
                let position = snapshot.byte_to_position(range.start);
                let boundary = match target {
                    DeleteTarget::LineStart => snapshot.line_start_byte(position.line),
                    DeleteTarget::LineEnd => snapshot.line_end_byte(position.line),
                    DeleteTarget::PreviousWordStart => {
                        word_delete_boundary(&text, range.start, false, false)
                    }
                    DeleteTarget::NextWordEnd => {
                        word_delete_boundary(&text, range.start, true, false)
                    }
                    DeleteTarget::PreviousSubwordStart => {
                        word_delete_boundary(&text, range.start, false, true)
                    }
                    DeleteTarget::NextSubwordEnd => {
                        word_delete_boundary(&text, range.start, true, true)
                    }
                };
                let range = TextRange::new(range.start.min(boundary), range.start.max(boundary));
                (!range.is_empty()).then_some(range)
            })
            .collect();
        let targets = merge_ranges(ranges)
            .into_iter()
            .map(|range| (range, String::new()))
            .collect();
        let label = match target {
            DeleteTarget::LineStart => "Delete to line start",
            DeleteTarget::LineEnd => "Delete to line end",
            DeleteTarget::PreviousWordStart => "Delete to previous word start",
            DeleteTarget::NextWordEnd => "Delete to next word end",
            DeleteTarget::PreviousSubwordStart => "Delete to previous subword start",
            DeleteTarget::NextSubwordEnd => "Delete to next subword end",
        };
        self.apply_targets(targets, false, EditSource::Delete, Some(label.into()))
    }

    /// Resolve the ranges affected by Kill Ring Cut for the current selection
    /// set. The Editor view uses these exact ranges to capture text before it
    /// dispatches [`EditIntent::KillToLineEnd`].
    pub fn kill_to_line_end_ranges(&self) -> Vec<TextRange> {
        let snapshot = self.snapshot();
        let ranges = self
            .selection_set()
            .selections()
            .iter()
            .filter_map(|selection| {
                let range = selection.range().resolve(&snapshot);
                if !range.is_empty() {
                    return Some(range);
                }
                let position = snapshot.byte_to_position(range.start);
                let mut end = snapshot.line_end_byte(position.line);
                if end == range.start && position.line + 1 < snapshot.line_count() {
                    end = snapshot.line_start_byte(position.line + 1);
                }
                (end > range.start).then_some(TextRange::new(range.start, end))
            })
            .collect();
        merge_ranges(ranges)
    }

    fn kill_to_line_end(&mut self) -> EditorCommandResult {
        let targets = self
            .kill_to_line_end_ranges()
            .into_iter()
            .map(|range| (range, String::new()))
            .collect();
        self.apply_targets(
            targets,
            false,
            EditSource::Delete,
            Some("Kill to line end".into()),
        )
    }

    fn rewrap(&mut self, columns: usize) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let line_count = snapshot.line_count();
        let mut spans = self
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .filter_map(|range| {
                let start_position = snapshot.byte_to_position(range.start);
                let mut first = start_position.line;
                let mut last = snapshot.byte_to_position(range.end).line;
                if !range.is_empty()
                    && last > first
                    && snapshot.byte_to_position(range.end).column == 0
                {
                    last -= 1;
                }

                if range.is_empty() {
                    if snapshot.line(first).trim().is_empty() {
                        return None;
                    }
                    while first > 0 && !snapshot.line(first - 1).trim().is_empty() {
                        first -= 1;
                    }
                    while last + 1 < line_count && !snapshot.line(last + 1).trim().is_empty() {
                        last += 1;
                    }
                } else {
                    if !snapshot.line(first).trim().is_empty() {
                        while first > 0 && !snapshot.line(first - 1).trim().is_empty() {
                            first -= 1;
                        }
                    }
                    if !snapshot.line(last).trim().is_empty() {
                        while last + 1 < line_count && !snapshot.line(last + 1).trim().is_empty() {
                            last += 1;
                        }
                    }
                }
                Some((first, last))
            })
            .collect::<Vec<_>>();
        spans.sort_unstable();
        let mut merged_spans: Vec<(usize, usize)> = Vec::new();
        for (first, last) in spans {
            if let Some((_, previous_last)) = merged_spans.last_mut() {
                if first <= *previous_last {
                    *previous_last = (*previous_last).max(last);
                    continue;
                }
            }
            merged_spans.push((first, last));
        }

        let mut targets = Vec::new();
        for (first, last) in merged_spans {
            let mut paragraph_start = None;
            for line in first..=last.saturating_add(1).min(line_count) {
                let is_end = line >= last.saturating_add(1).min(line_count);
                let is_blank = !is_end && snapshot.line(line).trim().is_empty();
                if is_blank || is_end {
                    if let Some(start_line) = paragraph_start.take() {
                        let end_line = line - 1;
                        let lines = (start_line..=end_line)
                            .map(|line| snapshot.line(line).to_string())
                            .collect::<Vec<_>>();
                        let Some(replacement) = rewrap_lines(&lines, columns) else {
                            continue;
                        };
                        let start = snapshot.line_start_byte(start_line);
                        let end = snapshot.line_end_byte(end_line);
                        let range = TextRange::new(start, end);
                        if snapshot.text_range(range) != replacement {
                            targets.push((range, replacement));
                        }
                    }
                } else if paragraph_start.is_none() {
                    paragraph_start = Some(line);
                }
            }
        }

        self.apply_targets(
            targets,
            false,
            EditSource::Typing,
            Some("Rewrap paragraphs".into()),
        )
    }

    fn multi_delete(&mut self, forward: bool) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let mut targets = Vec::new();
        for selection in self.selection_set().selections() {
            let range = selection.range().resolve(&snapshot);
            let range = if !range.is_empty() {
                range
            } else if forward {
                next_char_range(&snapshot, range.start)
            } else {
                previous_char_range(&snapshot, range.start)
            };
            if !range.is_empty() {
                targets.push((range, String::new()));
            }
        }
        self.apply_targets(targets, false, EditSource::Delete, None)
    }

    fn delete_bracket_pair_backward(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let mut targets = Vec::new();
        for selection in self.selection_set().selections() {
            let range = selection.range().resolve(&snapshot);
            let range = if !range.is_empty() {
                range
            } else {
                let previous = previous_char_range(&snapshot, range.start);
                if previous.is_empty() {
                    continue;
                }
                let next = next_char_range(&snapshot, range.start);
                let open = snapshot
                    .text_range(previous)
                    .chars()
                    .next()
                    .unwrap_or_default();
                matching_pair(open)
                    .filter(|close| snapshot.text_range(next) == close.to_string())
                    .map_or(previous, |_| TextRange::new(previous.start, next.end))
            };
            targets.push((range, String::new()));
        }
        self.apply_targets(targets, false, EditSource::Delete, None)
    }

    fn multi_move(&mut self, motion: Motion, extend: bool) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let current = self.selection_set();
        let mut moved = Vec::with_capacity(current.len());
        for selection in current.selections() {
            let head = selection.head.resolve(&snapshot);
            let next = move_position(&snapshot, head, motion);
            let anchor = if extend {
                selection.anchor.resolve(&snapshot)
            } else {
                next
            };
            moved.push(Selection {
                anchor: Anchor::new(snapshot.position_to_byte(anchor), AnchorAffinity::Before),
                head: Anchor::new(snapshot.position_to_byte(next), AnchorAffinity::After),
            });
        }
        let next = SelectionSet::from_selections(moved, current.primary_index());
        if next == current {
            return EditorCommandResult::unchanged();
        }
        self.set_selection_set(next);
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn add_cursor(&mut self, position: Position) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let mut selections = self.selection_set().selections().to_vec();
        let at = snapshot.position_to_byte(position);
        if selections
            .iter()
            .any(|selection| selection.anchor.offset() == at && selection.head.offset() == at)
        {
            return EditorCommandResult::unchanged();
        }
        selections.push(Selection::collapsed(Anchor::new(at, AnchorAffinity::After)));
        let next = SelectionSet::from_selections(selections, self.selection_set().primary_index());
        self.set_selection_set(next);
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn add_cursors_vertical(&mut self, below: bool) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let current = self.selection_set();
        let line_count = snapshot.line_count();
        let mut selections = current.selections().to_vec();
        for selection in current.selections() {
            let anchor = selection.anchor.resolve(&snapshot);
            let head = selection.head.resolve(&snapshot);
            let (Some(anchor_line), Some(head_line)) = (
                vertical_target_line(anchor.line, below, line_count),
                vertical_target_line(head.line, below, line_count),
            ) else {
                continue;
            };
            let anchor_column = anchor
                .column
                .min(snapshot.line(anchor_line).chars().count());
            let head_column = head.column.min(snapshot.line(head_line).chars().count());
            selections.push(Selection {
                anchor: Anchor::new(
                    snapshot.position_to_byte(Position::new(anchor_line, anchor_column)),
                    selection.anchor.affinity(),
                ),
                head: Anchor::new(
                    snapshot.position_to_byte(Position::new(head_line, head_column)),
                    selection.head.affinity(),
                ),
            });
        }
        let next = SelectionSet::from_selections(selections, current.primary_index());
        if next == current {
            return EditorCommandResult::unchanged();
        }
        self.set_selection_set(next);
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn select_all_occurrences(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let primary = self.selection_set().primary().range().resolve(&snapshot);
        let query_text = if primary.is_empty() {
            word_at(&snapshot, primary.start).unwrap_or_default()
        } else {
            snapshot.text_range(primary)
        };
        if query_text.is_empty() {
            return EditorCommandResult::unchanged();
        }
        let matches = find_all(
            &snapshot,
            &SearchQuery {
                text: query_text,
                ..Default::default()
            },
        );
        let selections = matches
            .iter()
            .map(|matched| Selection {
                anchor: Anchor::new(
                    snapshot.position_to_byte(matched.start),
                    AnchorAffinity::Before,
                ),
                head: Anchor::new(
                    snapshot.position_to_byte(matched.end),
                    AnchorAffinity::After,
                ),
            })
            .collect::<Vec<_>>();
        if selections.is_empty() {
            return EditorCommandResult::unchanged();
        }
        self.set_selection_set(SelectionSet::from_selections(selections, 0));
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn select_all_intent(&mut self) -> EditorCommandResult {
        let before = self.selection_set();
        self.select_all();
        if self.selection_set() == before {
            EditorCommandResult::unchanged()
        } else {
            EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
        }
    }

    fn select_lines(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let current = self.selection_set();
        let line_count = snapshot.line_count();
        let selections = current
            .ranges(&snapshot)
            .into_iter()
            .map(|range| {
                let start = snapshot.byte_to_position(range.start);
                let mut last_line = snapshot.byte_to_position(range.end).line;
                let end_position = snapshot.byte_to_position(range.end);
                if !range.is_empty() && end_position.column == 0 && last_line > start.line {
                    last_line -= 1;
                }
                let selection_start = snapshot.line_start_byte(start.line);
                let selection_end = if last_line + 1 < line_count {
                    snapshot.line_start_byte(last_line + 1)
                } else {
                    snapshot.line_end_byte(last_line)
                };
                Selection {
                    anchor: Anchor::new(selection_start, AnchorAffinity::Before),
                    head: Anchor::new(selection_end, AnchorAffinity::After),
                }
            })
            .collect::<Vec<_>>();
        let next = SelectionSet::from_selections(selections, current.primary_index());
        if next == current {
            return EditorCommandResult::unchanged();
        }
        self.set_selection_set(next);
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn select_next_occurrence(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let current = self.selection_set();
        let primary = current.primary().range().resolve(&snapshot);
        let query_text = if primary.is_empty() {
            word_at(&snapshot, primary.start).unwrap_or_default()
        } else {
            snapshot.text_range(primary)
        };
        if query_text.is_empty() {
            return EditorCommandResult::unchanged();
        }
        let matches = find_all(
            &snapshot,
            &SearchQuery {
                text: query_text,
                ..Default::default()
            },
        );
        let Some(next) = matches
            .iter()
            .copied()
            .find(|matched| matched.text_range(&snapshot).start > primary.end)
            .or_else(|| matches.first().copied())
        else {
            return EditorCommandResult::unchanged();
        };
        let next_selection = Selection {
            anchor: Anchor::new(
                snapshot.position_to_byte(next.start),
                AnchorAffinity::Before,
            ),
            head: Anchor::new(snapshot.position_to_byte(next.end), AnchorAffinity::After),
        };
        if current
            .selections()
            .iter()
            .any(|selection| selection.range().resolve(&snapshot) == next.text_range(&snapshot))
        {
            return EditorCommandResult::unchanged();
        }
        let mut selections = current.selections().to_vec();
        selections.push(next_selection);
        self.set_selection_set(SelectionSet::from_selections(
            selections,
            current.primary_index().saturating_add(1),
        ));
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn select_previous_occurrence(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let current = self.selection_set();
        let primary = current.primary().range().resolve(&snapshot);
        let query_text = if primary.is_empty() {
            word_at(&snapshot, primary.start).unwrap_or_default()
        } else {
            snapshot.text_range(primary)
        };
        if query_text.is_empty() {
            return EditorCommandResult::unchanged();
        }
        let matches = find_all(
            &snapshot,
            &SearchQuery {
                text: query_text,
                ..Default::default()
            },
        );
        let Some(previous) = matches
            .iter()
            .copied()
            .rev()
            .find(|matched| matched.text_range(&snapshot).end <= primary.start)
            .or_else(|| matches.last().copied())
        else {
            return EditorCommandResult::unchanged();
        };
        if current
            .selections()
            .iter()
            .any(|selection| selection.range().resolve(&snapshot) == previous.text_range(&snapshot))
        {
            return EditorCommandResult::unchanged();
        }
        let mut selections = current.selections().to_vec();
        selections.push(Selection {
            anchor: Anchor::new(
                snapshot.position_to_byte(previous.start),
                AnchorAffinity::Before,
            ),
            head: Anchor::new(
                snapshot.position_to_byte(previous.end),
                AnchorAffinity::After,
            ),
        });
        self.set_selection_set(SelectionSet::from_selections(
            selections,
            current.primary_index().saturating_add(1),
        ));
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn selection_history_step(&mut self, redo: bool) -> EditorCommandResult {
        let changed = if redo {
            self.redo_selection()
        } else {
            self.undo_selection()
        };
        if !changed {
            return EditorCommandResult::unchanged();
        }
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn expand_selection(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let current = self.selection_set();
        let ranges = current
            .selections()
            .iter()
            .map(|selection| selection.range().resolve(&snapshot))
            .collect::<Vec<_>>();
        let syntax_ranges = larger_syntax_ranges(self.language, &snapshot, &ranges);
        let mut expanded = Vec::with_capacity(current.len());
        for (range, syntax_range) in ranges.into_iter().zip(syntax_ranges) {
            let next = if range.is_empty() {
                syntax_range
                    .or_else(|| word_range(&snapshot, range.start))
                    .or_else(|| enclosing_bracket_range(&snapshot, range))
                    .or_else(|| line_range(&snapshot, range.start))
                    .unwrap_or(range)
            } else {
                syntax_range
                    .or_else(|| enclosing_bracket_range(&snapshot, range))
                    .or_else(|| line_range(&snapshot, range.start))
                    .unwrap_or(range)
            };
            expanded.push(Selection {
                anchor: Anchor::new(next.start, AnchorAffinity::Before),
                head: Anchor::new(next.end, AnchorAffinity::After),
            });
        }
        let next = SelectionSet::from_selections(expanded, current.primary_index());
        if next == current {
            return EditorCommandResult::unchanged();
        }
        self.set_selection_set(next);
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn shrink_selection(&mut self) -> EditorCommandResult {
        let current = self.selection_set();
        if current
            .selections()
            .iter()
            .all(|selection| selection.anchor.offset() == selection.head.offset())
        {
            return EditorCommandResult::unchanged();
        }
        let snapshot = self.snapshot();
        let ranges = current
            .selections()
            .iter()
            .map(|selection| selection.range().resolve(&snapshot))
            .collect::<Vec<_>>();
        let syntax_ranges = smaller_syntax_ranges(self.language, &snapshot, &ranges);
        let selections = ranges
            .into_iter()
            .zip(syntax_ranges)
            .map(|(range, syntax_range)| {
                if let Some(inner) = syntax_range.or_else(|| inner_bracket_range(&snapshot, range))
                {
                    Selection {
                        anchor: Anchor::new(inner.start, AnchorAffinity::Before),
                        head: Anchor::new(inner.end, AnchorAffinity::After),
                    }
                } else {
                    Selection::collapsed(Anchor::new(range.start, AnchorAffinity::After))
                }
            })
            .collect();
        self.set_selection_set(SelectionSet::from_selections(
            selections,
            current.primary_index(),
        ));
        EditorCommandResult::changed(EditorViewEvent::SelectionChanged)
    }

    fn duplicate_lines(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let mut lines = self
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .map(|range| {
                let start_line = snapshot.byte_to_position(range.start).line;
                let end_line = snapshot.byte_to_position(range.end).line;
                (start_line, end_line)
            })
            .collect::<Vec<_>>();
        lines.sort_unstable();
        lines.dedup();
        let mut targets = Vec::new();
        for (_, end_line) in lines {
            let end = snapshot.line_end_byte(end_line);
            let line = snapshot.line(end_line);
            targets.push((TextRange::new(end, end), format!("\n{line}")));
        }
        self.apply_targets(
            targets,
            false,
            EditSource::Typing,
            Some("Duplicate lines".into()),
        )
    }

    fn duplicate_selection(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let ranges = self.selection_set().ranges(&snapshot);
        let selected = ranges
            .into_iter()
            .filter(|range| !range.is_empty())
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return self.duplicate_lines();
        }
        let edits = selected
            .iter()
            .map(|range| {
                Edit::new(
                    TextRange::new(range.end, range.end),
                    snapshot.text_range(*range),
                )
            })
            .collect::<Vec<_>>();
        let after = selected
            .iter()
            .map(|range| {
                Selection::collapsed(Anchor::new(
                    map_offset(range.end, &edits, AnchorAffinity::After),
                    AnchorAffinity::After,
                ))
            })
            .collect::<Vec<_>>();
        if !self.apply_edits(
            edits.clone(),
            SelectionSet::from_selections(after, 0),
            EditSource::Paste,
            Some("Duplicate selection".into()),
        ) {
            return EditorCommandResult::unchanged();
        }
        EditorCommandResult {
            changed: true,
            events: vec![EditorViewEvent::EditApplied {
                source: EditSource::Paste,
                edit_count: edits.len(),
            }],
        }
    }

    fn move_selection_to(&mut self, target: usize) -> EditorCommandResult {
        let selection = self.selection_set();
        if selection.len() != 1 {
            return EditorCommandResult::unchanged();
        }

        let snapshot = self.snapshot();
        let range = selection.primary().range().resolve(&snapshot);
        if range.is_empty()
            || target > snapshot.byte_len()
            || !snapshot.text().is_char_boundary(target)
        {
            return EditorCommandResult::unchanged();
        }
        if (range.start..=range.end).contains(&target) {
            return EditorCommandResult::unchanged();
        }

        let text = snapshot.text_range(range);
        let inserted_at = if target < range.start {
            target
        } else {
            target.saturating_sub(range.end - range.start)
        };
        let insertion = Edit::new(TextRange::new(target, target), text.clone());
        let removal = Edit::new(range, String::new());
        let edits = if target < range.start {
            vec![insertion, removal]
        } else {
            vec![removal, insertion]
        };
        let after = SelectionSet::single(Selection {
            anchor: Anchor::new(inserted_at, AnchorAffinity::Before),
            head: Anchor::new(inserted_at + text.len(), AnchorAffinity::After),
        });
        if !self.apply_edits(
            edits.clone(),
            after,
            EditSource::Move,
            Some("Move text".into()),
        ) {
            return EditorCommandResult::unchanged();
        }
        EditorCommandResult {
            changed: true,
            events: vec![EditorViewEvent::EditApplied {
                source: EditSource::Move,
                edit_count: edits.len(),
            }],
        }
    }

    fn move_lines(&mut self, down: bool) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let range = self.selection_set().primary().range().resolve(&snapshot);
        let first = snapshot.byte_to_position(range.start).line;
        let last = snapshot.byte_to_position(range.end).line;
        let line_count = snapshot.line_count();
        let (region, replacement) = if down {
            if last + 1 >= line_count {
                return EditorCommandResult::unchanged();
            }
            let start = snapshot.line_start_byte(first);
            let next_end = snapshot.line_end_byte(last + 1);
            let block = snapshot.text_range(TextRange::new(start, snapshot.line_end_byte(last)));
            let next =
                snapshot.text_range(TextRange::new(snapshot.line_start_byte(last + 1), next_end));
            (TextRange::new(start, next_end), format!("{next}\n{block}"))
        } else {
            if first == 0 {
                return EditorCommandResult::unchanged();
            }
            let start = snapshot.line_start_byte(first - 1);
            let end = snapshot.line_end_byte(last);
            let previous = snapshot.line(first - 1);
            let block = snapshot.text_range(TextRange::new(snapshot.line_start_byte(first), end));
            (TextRange::new(start, end), format!("{block}\n{previous}"))
        };
        self.apply_targets(
            vec![(region, replacement)],
            false,
            EditSource::Typing,
            Some("Move lines".into()),
        )
    }

    fn insert_auto_indent(&mut self, unit: &str) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let text = snapshot.text();
        let targets = self
            .selection_set()
            .selections()
            .iter()
            .map(|selection| {
                let range = selection.range().resolve(&snapshot);
                if self.language == Language::Markdown && range.is_empty() {
                    if let Some(target) = markdown_list_continuation(&snapshot, range.start) {
                        return target;
                    }
                }
                let indentation = auto_indent(&text, range.start, unit);
                (range, format!("\n{indentation}"))
            })
            .collect();
        self.apply_targets(
            targets,
            true,
            EditSource::Typing,
            Some("Enter with auto indent".into()),
        )
    }

    fn transpose(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let mut targets = Vec::new();
        for selection in self.selection_set().selections() {
            let range = selection.range().resolve(&snapshot);
            if !range.is_empty() || range.start == 0 {
                continue;
            }
            let previous = previous_char_range(&snapshot, range.start);
            let next = next_char_range(&snapshot, range.start);
            if next.is_empty() {
                continue;
            }
            let a = snapshot.text_range(previous);
            let b = snapshot.text_range(next);
            targets.push((TextRange::new(previous.start, next.end), format!("{b}{a}")));
        }
        self.apply_targets(targets, false, EditSource::Typing, Some("Transpose".into()))
    }

    fn toggle_comment(&mut self) -> EditorCommandResult {
        let snapshot = self.snapshot();
        let mut lines = self
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .flat_map(|range| {
                let a = snapshot.byte_to_position(range.start).line;
                let b = snapshot.byte_to_position(range.end).line;
                a..=b
            })
            .collect::<Vec<_>>();
        lines.sort_unstable();
        lines.dedup();
        let uncomment = lines.iter().all(|line| {
            let text = snapshot.line(*line);
            text.trim_start().starts_with("//")
        });
        let targets = lines
            .into_iter()
            .filter_map(|line| {
                let text = snapshot.line(line);
                let start = snapshot.line_start_byte(line);
                if uncomment {
                    let whitespace = text.len() - text.trim_start().len();
                    let rest = text[whitespace..].strip_prefix("//")?;
                    let remove = if rest.starts_with(' ') { 3 } else { 2 };
                    Some((
                        TextRange::new(start + whitespace, start + whitespace + remove),
                        String::new(),
                    ))
                } else {
                    let whitespace = text.len() - text.trim_start().len();
                    Some((
                        TextRange::new(start + whitespace, start + whitespace),
                        "// ".into(),
                    ))
                }
            })
            .collect();
        self.apply_targets(
            targets,
            false,
            EditSource::Typing,
            Some("Toggle comment".into()),
        )
    }

    fn indent_lines(&mut self, unit: &str, outdent: bool) -> EditorCommandResult {
        if unit.is_empty() {
            return EditorCommandResult::unchanged();
        }
        let snapshot = self.snapshot();
        let mut lines = self
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .flat_map(|range| {
                let a = snapshot.byte_to_position(range.start).line;
                let b = snapshot.byte_to_position(range.end).line;
                a..=b
            })
            .collect::<Vec<_>>();
        lines.sort_unstable();
        lines.dedup();
        let targets = lines
            .into_iter()
            .filter_map(|line| {
                let text = snapshot.line(line);
                let start = snapshot.line_start_byte(line);
                if outdent {
                    let count = if text.starts_with(unit) {
                        unit.len()
                    } else if text.starts_with('\t') || text.starts_with(' ') {
                        text.chars()
                            .take_while(|c| *c == ' ' || *c == '\t')
                            .count()
                            .min(unit.chars().count())
                    } else {
                        0
                    };
                    (count > 0).then(|| (TextRange::new(start, start + count), String::new()))
                } else {
                    Some((TextRange::new(start, start), unit.to_string()))
                }
            })
            .collect();
        self.apply_targets(targets, false, EditSource::Typing, Some("Indent".into()))
    }

    fn type_bracket(&mut self, ch: char) -> EditorCommandResult {
        if closing_bracket(ch).is_some() {
            let snapshot = self.snapshot();
            let selections = self.selection_set();
            if selections.selections().iter().all(|selection| {
                let range = selection.range().resolve(&snapshot);
                range.is_empty()
                    && snapshot.text_range(next_char_range(&snapshot, range.start))
                        == ch.to_string()
            }) {
                let moved = selections
                    .selections()
                    .iter()
                    .map(|selection| {
                        let at = selection.head.resolve(&snapshot);
                        let next = next_char_position(&snapshot, at);
                        Selection::collapsed(Anchor::new(
                            snapshot.position_to_byte(next),
                            AnchorAffinity::After,
                        ))
                    })
                    .collect();
                self.set_selection_set(SelectionSet::from_selections(
                    moved,
                    selections.primary_index(),
                ));
                return EditorCommandResult::changed(EditorViewEvent::SelectionChanged);
            }
        }
        let Some(close) = matching_pair(ch) else {
            return self.multi_insert(&ch.to_string());
        };
        let snapshot = self.snapshot();
        let selections = self.selection_set();
        let mut targets = Vec::new();
        let mut inner_ranges = Vec::new();
        for selection in selections.selections() {
            let range = selection.range().resolve(&snapshot);
            let selected = snapshot.text_range(range);
            inner_ranges.push((range, selected.len()));
            targets.push((range, format!("{ch}{selected}{close}")));
        }
        let edits = targets
            .iter()
            .map(|(range, replacement)| Edit::new(*range, replacement.clone()))
            .collect::<Vec<_>>();
        let after_selections = inner_ranges
            .into_iter()
            .map(|(range, inner_len)| {
                let start = map_offset(range.start, &edits, AnchorAffinity::Before) + ch.len_utf8();
                if inner_len == 0 {
                    Selection::collapsed(Anchor::new(start, AnchorAffinity::After))
                } else {
                    Selection {
                        anchor: Anchor::new(start, AnchorAffinity::Before),
                        head: Anchor::new(start + inner_len, AnchorAffinity::After),
                    }
                }
            })
            .collect::<Vec<_>>();
        let result = self.apply_targets(
            targets,
            false,
            EditSource::Typing,
            Some("Auto close bracket".into()),
        );
        if result.changed {
            self.set_selection_set(SelectionSet::from_selections(after_selections, 0));
        }
        result
    }

    fn type_tag_close(&mut self) -> EditorCommandResult {
        if !matches!(self.language, Language::Html | Language::Xml) {
            return self.multi_insert(">");
        }
        let snapshot = self.snapshot();
        let selections = self.selection_set();
        let mut targets = Vec::with_capacity(selections.len());
        for selection in selections.selections() {
            let range = selection.range().resolve(&snapshot);
            let closing_tag = range
                .is_empty()
                .then(|| opening_tag_name_before(&snapshot, range.start, self.language))
                .flatten();
            let replacement = closing_tag
                .map(|name| format!("></{name}>"))
                .unwrap_or_else(|| ">".to_string());
            targets.push((range, replacement));
        }
        targets.sort_by_key(|(range, _)| (range.start, range.end));
        targets.dedup_by(|left, right| left.0 == right.0);
        let edits = targets
            .iter()
            .map(|(range, replacement)| Edit::new(*range, replacement.clone()))
            .collect::<Vec<_>>();
        if edits.is_empty() {
            return EditorCommandResult::unchanged();
        }
        let after = targets
            .iter()
            .map(|(range, _)| {
                Selection::collapsed(Anchor::new(
                    map_offset(range.start, &edits, AnchorAffinity::Before).saturating_add(1),
                    AnchorAffinity::After,
                ))
            })
            .collect::<Vec<_>>();
        let edit_count = edits.len();
        if !self.apply_edits(
            edits,
            SelectionSet::from_selections(after, selections.primary_index()),
            EditSource::Typing,
            Some("Auto close tag".into()),
        ) {
            return EditorCommandResult::unchanged();
        }
        EditorCommandResult {
            changed: true,
            events: vec![EditorViewEvent::EditApplied {
                source: EditSource::Typing,
                edit_count,
            }],
        }
    }

    fn apply_targets(
        &mut self,
        mut targets: Vec<(TextRange, String)>,
        typing: bool,
        source: EditSource,
        label: Option<String>,
    ) -> EditorCommandResult {
        targets.sort_by_key(|(range, _)| (range.start, range.end));
        targets.dedup_by(|a, b| a.0 == b.0);
        let edits = targets
            .iter()
            .map(|(range, replacement)| Edit::new(*range, replacement.clone()))
            .collect::<Vec<_>>();
        if edits.is_empty() {
            return EditorCommandResult::unchanged();
        }
        let before = self.selection_set();
        let after = mapped_selections(&before, &edits);
        let source = if typing { EditSource::Typing } else { source };
        if !self.apply_edits(edits.clone(), after, source, label) {
            return EditorCommandResult::unchanged();
        }
        EditorCommandResult {
            changed: true,
            events: vec![EditorViewEvent::EditApplied {
                source,
                edit_count: edits.len(),
            }],
        }
    }
}

#[cfg(test)]
mod tests;

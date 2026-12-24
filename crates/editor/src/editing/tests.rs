// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::*;

fn doc(text: &str) -> Document {
    Document::from_file("test.rs".into(), text, 0)
}

#[test]
fn editor_groups_restore_independent_carets() {
    let mut state = EditorState::new(doc("one two"));
    state.document_mut().set_caret(Position::new(0, 3), false);
    let first = crate::EditorGroupId::new(1);
    let second = crate::EditorGroupId::new(2);

    state.document_mut().create_editor_group_view(second);
    state.document_mut().activate_editor_group_view(second);
    state.document_mut().set_caret(Position::new(0, 7), false);

    state.document_mut().activate_editor_group_view(first);
    assert_eq!(state.document().cursor, Position::new(0, 3));
    state.document_mut().activate_editor_group_view(second);
    assert_eq!(state.document().cursor, Position::new(0, 7));
}

#[test]
fn multi_cursor_insert_delete_and_undo_are_transactional() {
    let mut document = doc("a a");
    document.set_caret(Position::new(0, 1), false);
    document.execute_edit(EditIntent::AddCursor(Position::new(0, 3)));
    document.execute_edit(EditIntent::Insert("x".into()));
    assert_eq!(document.text(), "ax ax");
    document.execute_edit(EditIntent::DeleteBackward);
    assert_eq!(document.text(), "a a");
    document.undo();
    assert_eq!(document.text(), "ax ax");
}

#[test]
fn insert_overtype_replaces_one_character_or_inserts_at_line_ends() {
    let mut document = doc("ab\ncd");
    document.set_caret(Position::new(0, 1), false);
    document.execute_edit(EditIntent::InsertOvertype("X".into()));
    assert_eq!(document.text(), "aX\ncd");
    assert_eq!(document.cursor, Position::new(0, 2));

    document.execute_edit(EditIntent::InsertOvertype("Y".into()));
    assert_eq!(document.text(), "aXY\ncd");
}

#[test]
fn backspace_removes_an_empty_auto_pair_as_one_undoable_edit() {
    let mut document = doc("()");
    document.set_caret(Position::new(0, 1), false);
    document.execute_edit(EditIntent::DeleteBracketPairBackward);
    assert_eq!(document.text(), "");
    document.undo();
    assert_eq!(document.text(), "()");
}

#[test]
fn backspace_keeps_nonempty_pairs_and_deletes_only_the_previous_character() {
    let mut document = doc("(x)");
    document.set_caret(Position::new(0, 2), false);
    document.execute_edit(EditIntent::DeleteBracketPairBackward);
    assert_eq!(document.text(), "()");
}

#[test]
fn backspace_removes_empty_pairs_at_multiple_carets_in_one_transaction() {
    let mut document = doc("() ()");
    document.set_caret(Position::new(0, 1), false);
    document.execute_edit(EditIntent::AddCursor(Position::new(0, 4)));
    document.execute_edit(EditIntent::DeleteBracketPairBackward);
    assert_eq!(document.text(), " ");
    document.undo();
    assert_eq!(document.text(), "() ()");
}

#[test]
fn add_cursor_above_and_below_preserves_columns_and_clamps_short_lines() {
    let mut document = doc("abc\nxy\n1234");
    document.set_caret(Position::new(1, 2), false);
    document.execute_edit(EditIntent::AddCursorAbove);
    assert_eq!(document.selection_set().len(), 2);
    assert!(document
        .selection_set()
        .ranges(&document.snapshot())
        .iter()
        .any(|range| range.start == 2));

    document.execute_edit(EditIntent::AddCursorBelow);
    let snapshot = document.snapshot();
    let positions = document
        .selection_set()
        .selections()
        .iter()
        .map(|selection| selection.head.resolve(&snapshot))
        .collect::<Vec<_>>();
    assert!(positions.contains(&Position::new(2, 2)));
    assert_eq!(positions.len(), 3);
}

#[test]
fn previous_occurrence_wraps_and_selection_undo_redo_are_independent() {
    let mut document = doc("foo foo foo");
    document.set_caret(Position::new(0, 0), false);
    document.execute_edit(EditIntent::SelectPreviousOccurrence);
    let snapshot = document.snapshot();
    assert!(document
        .selection_set()
        .ranges(&snapshot)
        .contains(&TextRange::new(8, 11)));

    document.execute_edit(EditIntent::UndoSelection);
    assert_eq!(document.selection_set().len(), 1);
    assert_eq!(document.text(), "foo foo foo");
    document.execute_edit(EditIntent::RedoSelection);
    assert_eq!(document.selection_set().len(), 2);

    document.execute_edit(EditIntent::Insert("x".into()));
    assert_eq!(document.text(), "xfoo foo x");
    let selection_after_edit = document.selection_set();
    assert!(!document.execute_edit(EditIntent::UndoSelection).changed);
    assert_eq!(document.selection_set(), selection_after_edit);
}

#[test]
fn selection_expands_and_shrinks_through_rust_syntax_nodes() {
    let mut document = doc("fn main() { let answer = 1 + 2; }");
    let number = document.text().find("1 + 2").expect("expression in source");
    document.set_selection_set(SelectionSet::from_selections(
        vec![Selection::collapsed(Anchor::new(
            number,
            AnchorAffinity::After,
        ))],
        0,
    ));

    document.execute_edit(EditIntent::ExpandSelection);
    let snapshot = document.snapshot();
    let range = document
        .selection_set()
        .primary()
        .range()
        .resolve(&snapshot);
    assert_eq!(snapshot.text_range(range), "1");

    document.execute_edit(EditIntent::ExpandSelection);
    let snapshot = document.snapshot();
    let range = document
        .selection_set()
        .primary()
        .range()
        .resolve(&snapshot);
    assert_eq!(snapshot.text_range(range), "1 + 2");

    document.execute_edit(EditIntent::ShrinkSelection);
    let snapshot = document.snapshot();
    let range = document
        .selection_set()
        .primary()
        .range()
        .resolve(&snapshot);
    assert_eq!(snapshot.text_range(range), "1");
}

#[test]
fn select_all_and_duplicate_selection_are_transactional() {
    let mut document = doc("abcd");
    document.set_caret(Position::new(0, 1), false);
    document.set_caret(Position::new(0, 3), true);
    document.execute_edit(EditIntent::DuplicateSelection);
    assert_eq!(document.text(), "abcbcd");
    assert_eq!(document.cursor, Position::new(0, 5));
    document.undo();
    assert_eq!(document.text(), "abcd");

    document.execute_edit(EditIntent::SelectAll);
    assert_eq!(document.selected_text().as_deref(), Some("abcd"));
}

#[test]
fn moving_selected_text_is_one_undoable_transaction() {
    let mut document = doc("one two");
    document.set_caret(Position::new(0, 0), false);
    document.set_caret(Position::new(0, 3), true);

    let result = document.execute_edit(EditIntent::MoveSelectionTo { offset: 7 });

    assert!(result.changed);
    assert_eq!(document.text(), " twoone");
    assert_eq!(document.selected_text().as_deref(), Some("one"));
    document.undo();
    assert_eq!(document.text(), "one two");
    assert_eq!(document.selected_text().as_deref(), Some("one"));
}

#[test]
fn moving_selected_text_before_itself_and_inside_it_is_safe() {
    let mut document = doc("one two");
    document.set_caret(Position::new(0, 4), false);
    document.set_caret(Position::new(0, 7), true);

    let result = document.execute_edit(EditIntent::MoveSelectionTo { offset: 0 });
    assert!(result.changed);
    assert_eq!(document.text(), "twoone ");
    assert_eq!(document.selected_text().as_deref(), Some("two"));

    let no_op = document.execute_edit(EditIntent::MoveSelectionTo { offset: 1 });
    assert!(!no_op.changed);
    assert_eq!(document.text(), "twoone ");
    assert!(!document.undo_selection());
    document.undo();
    assert_eq!(document.text(), "one two");
}

#[test]
fn moving_text_rejects_multiple_cursors_and_non_character_offsets() {
    let mut document = doc("aébc");
    document.set_caret(Position::new(0, 1), false);
    document.set_caret(Position::new(0, 3), true);
    document.execute_edit(EditIntent::AddCursor(Position::new(0, 0)));
    assert!(
        !document
            .execute_edit(EditIntent::MoveSelectionTo { offset: 4 })
            .changed
    );
    assert_eq!(document.text(), "aébc");

    document.set_caret(Position::new(0, 1), false);
    document.set_caret(Position::new(0, 3), true);
    assert!(
        !document
            .execute_edit(EditIntent::MoveSelectionTo { offset: 2 })
            .changed
    );
    assert_eq!(document.text(), "aébc");
}

#[test]
fn select_line_includes_line_endings_and_supports_multiple_cursors() {
    let mut document = doc("one\ntwo\nlast");
    document.set_caret(Position::new(0, 1), false);
    document.execute_edit(EditIntent::AddCursor(Position::new(2, 2)));

    let result = document.execute_edit(EditIntent::SelectLine);
    assert!(result.changed);
    let snapshot = document.snapshot();
    let selected = document
        .selection_set()
        .ranges(&snapshot)
        .into_iter()
        .map(|range| snapshot.text_range(range))
        .collect::<Vec<_>>();
    assert_eq!(selected, vec!["one\n", "last"]);
    assert_eq!(document.selection_set().len(), 2);

    let mut final_line = doc("one\ntwo");
    final_line.set_caret(Position::new(1, 2), false);
    final_line.execute_edit(EditIntent::SelectLine);
    assert_eq!(final_line.selected_text().as_deref(), Some("two"));
}

#[test]
fn occurrences_comments_indent_and_brackets_work_on_unicode_text() {
    let mut document = doc("λ + λ\nvalue");
    document.set_caret(Position::new(0, 0), false);
    document.execute_edit(EditIntent::SelectAllOccurrences);
    assert_eq!(document.selection_set().len(), 2);
    document.execute_edit(EditIntent::ToggleComment);
    assert_eq!(document.text(), "// λ + λ\nvalue");
    assert_eq!(matching_bracket("(λ)", 0), Some(3));
    assert_eq!(auto_indent("if (x) {", 8, "  "), "  ");
}

#[test]
fn expansion_transpose_and_snippets_are_typed_operations() {
    let mut document = doc("hello");
    document.set_caret(Position::new(0, 2), false);
    document.execute_edit(EditIntent::ExpandSelection);
    assert_eq!(document.selected_text().as_deref(), Some("hello"));
    document.set_caret(Position::new(0, 4), false);
    document.execute_edit(EditIntent::Transpose);
    assert_eq!(document.text(), "helol");
    let session = SnippetSession::parse("fn ${1:name}(${2})");
    assert_eq!(session.text, "fn name()");
    assert_eq!(session.placeholders.len(), 2);
}

#[test]
fn snippets_sort_numbered_tabstops_and_unescape_dollars() {
    let mut session = SnippetSession::parse(r"${2:second}-${1:first}-$0-\$1");
    assert_eq!(session.text, "second-first--$1");
    assert_eq!(session.active_placeholder(), Some(TextRange::new(7, 12)));
    assert!(session.has_next_tabstop());
    assert_eq!(session.advance(), Some(TextRange::new(0, 6)));
    assert_eq!(session.advance(), Some(TextRange::new(13, 13)));
    assert!(!session.has_next_tabstop());
    assert_eq!(session.retreat(), Some(TextRange::new(0, 6)));
    assert!(session.has_previous_tabstop());
}

#[test]
fn snippets_preserve_variables_and_overflowing_tabstops_literally() {
    let session = SnippetSession::parse("${TM_FILENAME}-$4294967296-${1:ok}");
    assert_eq!(session.text, "${TM_FILENAME}-$4294967296-ok");
    assert_eq!(session.placeholders, vec![TextRange::new(27, 29)]);
}

#[test]
fn snippets_resolve_variables_and_use_defaults_for_unknown_names() {
    let session = SnippetSession::parse_with_variables(
        "${TM_FILENAME}:${TM_CURRENT_WORD}:$TM_FILENAME:${UNKNOWN:fallback}:${UNKNOWN}",
        |name| match name {
            "TM_FILENAME" => Some("main.rs".to_owned()),
            "TM_CURRENT_WORD" => Some("value".to_owned()),
            _ => None,
        },
    );
    assert_eq!(session.text, "main.rs:value:main.rs:fallback:${UNKNOWN}");
}

#[test]
fn selection_expands_through_enclosing_brackets_and_shrinks_to_inner_text() {
    let mut document = doc("call(alpha)");
    document.set_caret(Position::new(0, 7), false);

    document.execute_edit(EditIntent::ExpandSelection);
    assert_eq!(document.selected_text().as_deref(), Some("alpha"));
    document.execute_edit(EditIntent::ExpandSelection);
    assert_eq!(document.selected_text().as_deref(), Some("(alpha)"));
    document.execute_edit(EditIntent::ShrinkSelection);
    assert_eq!(document.selected_text().as_deref(), Some("alpha"));
    document.execute_edit(EditIntent::ShrinkSelection);
    assert!(document.selected_text().is_none());
    assert_eq!(document.cursor, Position::new(0, 5));
}

#[test]
fn line_movement_and_bracket_skip_over_keep_the_caret_typed() {
    let mut document = doc("one\ntwo\nthree");
    document.set_caret(Position::new(1, 0), false);
    document.execute_edit(EditIntent::MoveLines { down: true });
    assert_eq!(document.text(), "one\nthree\ntwo");

    let mut document = doc("");
    document.execute_edit(EditIntent::TypeBracket('('));
    assert_eq!(document.text(), "()");
    assert_eq!(document.cursor, Position::new(0, 1));
    document.execute_edit(EditIntent::TypeBracket(')'));
    assert_eq!(document.cursor, Position::new(0, 2));
    assert!(document.selected_text().is_none());
}

#[test]
fn typing_an_open_bracket_wraps_and_preserves_selected_text() {
    let mut document = doc("one two");
    let snapshot = document.snapshot();
    document.set_selection_set(SelectionSet::from_selections(
        vec![
            Selection {
                anchor: Anchor::new(0, AnchorAffinity::Before),
                head: Anchor::new(3, AnchorAffinity::After),
            },
            Selection {
                anchor: Anchor::new(4, AnchorAffinity::Before),
                head: Anchor::new(snapshot.byte_len(), AnchorAffinity::After),
            },
        ],
        0,
    ));

    let result = document.execute_edit(EditIntent::TypeBracket('('));
    assert!(result.changed);
    assert_eq!(document.text(), "(one) (two)");
    let snapshot = document.snapshot();
    let selected = document
        .selection_set()
        .ranges(&snapshot)
        .into_iter()
        .map(|range| snapshot.text_range(range))
        .collect::<Vec<_>>();
    assert_eq!(selected, vec!["one", "two"]);

    document.undo();
    assert_eq!(document.text(), "one two");
    assert_eq!(document.selected_text().as_deref(), Some("one"));
}

#[test]
fn typing_tag_close_completes_html_and_xml_opening_tags() {
    let mut html = Document::from_file("index.html".into(), "<div", 0);
    html.set_caret(Position::new(0, 4), false);
    assert!(html.execute_edit(EditIntent::TypeTagClose).changed);
    assert_eq!(html.text(), "<div></div>");
    assert_eq!(html.cursor, Position::new(0, 5));
    html.undo();
    assert_eq!(html.text(), "<div");

    let mut xml = Document::from_file("node.xml".into(), "<Node", 0);
    xml.set_caret(Position::new(0, 5), false);
    xml.execute_edit(EditIntent::TypeTagClose);
    assert_eq!(xml.text(), "<Node></Node>");
    assert_eq!(xml.cursor, Position::new(0, 6));
}

#[test]
fn typing_tag_close_skips_void_closing_self_closing_and_quoted_tags() {
    let mut void = Document::from_file("index.html".into(), "<img", 0);
    void.set_caret(Position::new(0, 4), false);
    void.execute_edit(EditIntent::TypeTagClose);
    assert_eq!(void.text(), "<img>");

    let mut self_closing = Document::from_file("index.html".into(), "<img/", 0);
    self_closing.set_caret(Position::new(0, 5), false);
    self_closing.execute_edit(EditIntent::TypeTagClose);
    assert_eq!(self_closing.text(), "<img/>");

    let mut closing = Document::from_file("index.html".into(), "</div", 0);
    closing.set_caret(Position::new(0, 5), false);
    closing.execute_edit(EditIntent::TypeTagClose);
    assert_eq!(closing.text(), "</div>");

    let mut quoted = Document::from_file("index.html".into(), "<div title=\"x", 0);
    quoted.set_caret(Position::new(0, 13), false);
    quoted.execute_edit(EditIntent::TypeTagClose);
    assert_eq!(quoted.text(), "<div title=\"x>");
}

#[test]
fn typing_tag_close_uses_each_html_cursor_in_one_transaction() {
    let mut document = Document::from_file("index.html".into(), "<div\n<span", 0);
    document.set_caret(Position::new(0, 4), false);
    document.execute_edit(EditIntent::AddCursor(Position::new(1, 5)));

    document.execute_edit(EditIntent::TypeTagClose);

    assert_eq!(document.text(), "<div></div>\n<span></span>");
    let snapshot = document.snapshot();
    let cursors = document
        .selection_set()
        .selections()
        .iter()
        .map(|selection| selection.head.resolve(&snapshot))
        .collect::<Vec<_>>();
    assert_eq!(cursors, [Position::new(0, 5), Position::new(1, 6)]);
    document.undo();
    assert_eq!(document.text(), "<div\n<span");
}

#[test]
fn delete_line_removes_the_current_line_and_undoes_as_one_transaction() {
    let mut document = doc("one\ntwo\nthree");
    document.set_caret(Position::new(1, 2), false);
    let result = document.execute_edit(EditIntent::DeleteLine);
    assert!(result.changed);
    assert_eq!(document.text(), "one\nthree");
    assert_eq!(document.cursor, Position::new(1, 0));
    document.undo();
    assert_eq!(document.text(), "one\ntwo\nthree");
}

#[test]
fn delete_line_handles_first_last_empty_and_multi_cursor_lines() {
    let mut first = doc("one\ntwo");
    first.set_caret(Position::new(0, 0), false);
    first.execute_edit(EditIntent::DeleteLine);
    assert_eq!(first.text(), "two");

    let mut last = doc("one\ntwo");
    last.set_caret(Position::new(1, 0), false);
    last.execute_edit(EditIntent::DeleteLine);
    assert_eq!(last.text(), "one");

    let mut empty = doc("");
    assert!(!empty.execute_edit(EditIntent::DeleteLine).changed);
    assert_eq!(empty.text(), "");

    let mut multiple = doc("one\ntwo\nthree");
    multiple.set_caret(Position::new(0, 0), false);
    multiple.execute_edit(EditIntent::AddCursor(Position::new(2, 0)));
    multiple.execute_edit(EditIntent::DeleteLine);
    assert_eq!(multiple.text(), "two");
}

#[test]
fn delete_line_treats_a_selection_ending_at_line_start_as_exclusive() {
    let mut document = doc("one\ntwo\nthree");
    let snapshot = document.snapshot();
    document.set_selection_set(SelectionSet::from_selections(
        vec![Selection {
            anchor: Anchor::new(
                snapshot.position_to_byte(Position::new(0, 0)),
                AnchorAffinity::Before,
            ),
            head: Anchor::new(
                snapshot.position_to_byte(Position::new(1, 0)),
                AnchorAffinity::After,
            ),
        }],
        0,
    ));
    document.execute_edit(EditIntent::DeleteLine);
    assert_eq!(document.text(), "two\nthree");
}

#[test]
fn delete_to_line_boundaries_supports_multiple_cursors_and_undo() {
    let mut document = doc("ab cd\nef gh");
    document.set_caret(Position::new(0, 1), false);
    document.execute_edit(EditIntent::AddCursor(Position::new(1, 1)));
    document.execute_edit(EditIntent::DeleteTo(DeleteTarget::LineEnd));
    assert_eq!(document.text(), "a\ne");
    document.undo();
    assert_eq!(document.text(), "ab cd\nef gh");

    let mut start = doc("alpha beta");
    start.set_caret(Position::new(0, 6), false);
    start.execute_edit(EditIntent::DeleteTo(DeleteTarget::LineStart));
    assert_eq!(start.text(), "beta");
}

#[test]
fn delete_to_word_and_subword_boundaries_handles_unicode_and_selections() {
    let mut next_word = doc("one, two three");
    next_word.set_caret(Position::new(0, 0), false);
    next_word.execute_edit(EditIntent::DeleteTo(DeleteTarget::NextWordEnd));
    assert_eq!(next_word.text(), ", two three");

    let mut previous_word = doc("one two");
    previous_word.set_caret(Position::new(0, 7), false);
    previous_word.execute_edit(EditIntent::DeleteTo(DeleteTarget::PreviousWordStart));
    assert_eq!(previous_word.text(), "one ");

    let mut next_subword = doc("parseHTTPValue42");
    next_subword.set_caret(Position::new(0, 0), false);
    next_subword.execute_edit(EditIntent::DeleteTo(DeleteTarget::NextSubwordEnd));
    assert_eq!(next_subword.text(), "HTTPValue42");

    let mut previous_subword = doc("λValue42_part");
    let end = previous_subword.snapshot().end();
    previous_subword.set_caret(end, false);
    previous_subword.execute_edit(EditIntent::DeleteTo(DeleteTarget::PreviousSubwordStart));
    assert_eq!(previous_subword.text(), "λValue42_");

    let mut selected = doc("delete this");
    selected.set_caret(Position::new(0, 0), false);
    selected.set_caret(Position::new(0, 6), true);
    selected.execute_edit(EditIntent::DeleteTo(DeleteTarget::NextWordEnd));
    assert_eq!(selected.text(), " this");
}

#[test]
fn kill_to_line_end_captures_line_breaks_and_merges_overlapping_cursors() {
    let mut newline = doc("one\ntwo");
    newline.set_caret(Position::new(0, 3), false);
    let snapshot = newline.snapshot();
    let ranges = newline.kill_to_line_end_ranges();
    assert_eq!(ranges.len(), 1);
    assert_eq!(snapshot.text_range(ranges[0]), "\n");
    newline.execute_edit(EditIntent::KillToLineEnd);
    assert_eq!(newline.text(), "onetwo");
    newline.undo();
    assert_eq!(newline.text(), "one\ntwo");

    let mut overlapping = doc("abcdef");
    overlapping.set_caret(Position::new(0, 1), false);
    overlapping.execute_edit(EditIntent::AddCursor(Position::new(0, 3)));
    let ranges = overlapping.kill_to_line_end_ranges();
    assert_eq!(ranges.len(), 1);
    assert_eq!(overlapping.snapshot().text_range(ranges[0]), "bcdef");
    overlapping.execute_edit(EditIntent::KillToLineEnd);
    assert_eq!(overlapping.text(), "a");
}

#[test]
fn join_lines_removes_the_line_ending_and_indentation_as_one_transaction() {
    let mut document = doc("hello\n  world");
    document.set_caret(Position::new(0, 2), false);

    let result = document.execute_edit(EditIntent::JoinLines);
    assert!(result.changed);
    assert_eq!(document.text(), "hello world");
    document.undo();
    assert_eq!(document.text(), "hello\n  world");
}

#[test]
fn join_lines_handles_last_line_empty_lines_and_multiple_cursors() {
    let mut last_line = doc("one\ntwo");
    last_line.set_caret(Position::new(1, 0), false);
    assert!(!last_line.execute_edit(EditIntent::JoinLines).changed);
    assert_eq!(last_line.text(), "one\ntwo");

    let mut empty = doc("one\n\ntwo");
    empty.set_caret(Position::new(0, 0), false);
    empty.execute_edit(EditIntent::JoinLines);
    assert_eq!(empty.text(), "one\ntwo");

    let mut multiple = doc("a\nb\nc");
    multiple.set_caret(Position::new(0, 0), false);
    multiple.execute_edit(EditIntent::AddCursor(Position::new(1, 0)));
    multiple.execute_edit(EditIntent::JoinLines);
    assert_eq!(multiple.text(), "a b c");
    multiple.undo();
    assert_eq!(multiple.text(), "a\nb\nc");
}

#[test]
fn join_lines_joins_each_line_boundary_covered_by_a_selection() {
    let mut document = doc("a\nb\nc");
    let snapshot = document.snapshot();
    document.set_selection_set(SelectionSet::from_selections(
        vec![Selection {
            anchor: Anchor::new(
                snapshot.position_to_byte(Position::new(0, 0)),
                AnchorAffinity::Before,
            ),
            head: Anchor::new(
                snapshot.position_to_byte(Position::new(2, 0)),
                AnchorAffinity::After,
            ),
        }],
        0,
    ));

    document.execute_edit(EditIntent::JoinLines);
    assert_eq!(document.text(), "a b c");
    document.undo();
    assert_eq!(document.text(), "a\nb\nc");
}

#[test]
fn rewrap_formats_the_current_paragraph_to_the_requested_width_and_undoes() {
    let mut document = doc("alpha beta gamma delta");
    document.set_caret(Position::new(0, 7), false);

    let result = document.execute_edit(EditIntent::Rewrap { columns: 12 });
    assert!(result.changed);
    assert_eq!(document.text(), "alpha beta\ngamma delta");
    document.undo();
    assert_eq!(document.text(), "alpha beta gamma delta");
}

#[test]
fn rewrap_preserves_comment_prefixes_and_blank_paragraph_boundaries() {
    let mut comment = doc("  // alpha beta gamma delta");
    comment.set_caret(Position::new(0, 0), false);
    comment.execute_edit(EditIntent::Rewrap { columns: 16 });
    assert_eq!(comment.text(), "  // alpha beta\n  // gamma delta");

    let mut paragraphs = doc("alpha beta gamma\n\nsecond paragraph words");
    paragraphs.execute_edit(EditIntent::SelectAll);
    paragraphs.execute_edit(EditIntent::Rewrap { columns: 11 });
    assert_eq!(
        paragraphs.text(),
        "alpha beta\ngamma\n\nsecond\nparagraph\nwords"
    );
    paragraphs.undo();
    assert_eq!(
        paragraphs.text(),
        "alpha beta gamma\n\nsecond paragraph words"
    );
}

#[test]
fn enter_inserts_newline_and_auto_indents_the_caret() {
    let mut document = doc("  if {");
    document.set_caret(Position::new(0, 6), false);
    document.execute_edit(EditIntent::AutoIndent { unit: "  ".into() });

    assert_eq!(document.text(), "  if {\n    ");
    assert_eq!(document.cursor, Position::new(1, 4));
    document.undo();
    assert_eq!(document.text(), "  if {");
}

#[test]
fn markdown_enter_continues_bullets_and_increments_numbered_items() {
    let mut bullet = Document::from_file("notes.md".into(), "  - first", 0);
    bullet.set_caret(Position::new(0, 9), false);
    bullet.execute_edit(EditIntent::AutoIndent { unit: "  ".into() });
    assert_eq!(bullet.text(), "  - first\n  - ");
    assert_eq!(bullet.cursor, Position::new(1, 4));

    let mut numbered = Document::from_file("notes.md".into(), "8. item", 0);
    numbered.set_caret(Position::new(0, 7), false);
    numbered.execute_edit(EditIntent::AutoIndent { unit: "  ".into() });
    assert_eq!(numbered.text(), "8. item\n9. ");
    assert_eq!(numbered.cursor, Position::new(1, 3));
}

#[test]
fn markdown_enter_exits_an_empty_list_item() {
    let mut document = Document::from_file("notes.md".into(), "  - ", 0);
    document.set_caret(Position::new(0, 4), false);
    document.execute_edit(EditIntent::AutoIndent { unit: "  ".into() });
    assert_eq!(document.text(), "  \n  ");
    assert_eq!(document.cursor, Position::new(1, 2));

    let mut plain_text = Document::from_file("notes.txt".into(), "- item", 0);
    plain_text.set_caret(Position::new(0, 6), false);
    plain_text.execute_edit(EditIntent::AutoIndent { unit: "  ".into() });
    assert_eq!(plain_text.text(), "- item\n");
}

#[test]
fn paste_distributes_or_broadcasts_replacements_across_selections() {
    let mut document = doc("a b");
    document.set_caret(Position::new(0, 1), false);
    document.execute_edit(EditIntent::AddCursor(Position::new(0, 3)));

    document.execute_edit(EditIntent::InsertMany(vec!["x".into(), "y".into()]));
    assert_eq!(document.text(), "ax by");
    document.undo();
    assert_eq!(document.text(), "a b");

    document.execute_edit(EditIntent::InsertMany(vec!["!".into()]));
    assert_eq!(document.text(), "a! b!");
    document.undo();
    assert_eq!(document.text(), "a b");
}

#[test]
fn cut_deletes_only_non_empty_selections() {
    let mut document = doc("one two");
    document.set_selection_set(SelectionSet::from_selections(
        vec![
            Selection {
                anchor: Anchor::new(0, AnchorAffinity::Before),
                head: Anchor::new(3, AnchorAffinity::After),
            },
            Selection::collapsed(Anchor::new(4, AnchorAffinity::After)),
        ],
        0,
    ));

    document.execute_edit(EditIntent::DeleteSelections);
    assert_eq!(document.text(), " two");
    document.undo();
    assert_eq!(document.text(), "one two");
}

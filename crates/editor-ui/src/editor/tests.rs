// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::*;
use gpui::{AppContext, TestAppContext};

use crate::editor::test_support::*;

#[test]
fn bracket_matching_finds_nested_pairs_at_or_next_to_the_caret() {
    let buffer = labonair_editor::EditorBuffer::from_text("λ call([first, (second)])");
    let snapshot = buffer.snapshot();
    let text = snapshot.text();
    let open = text.find('[').expect("opening bracket");
    let close = text.find(']').expect("closing bracket");
    assert_eq!(matching_bracket_pair(&snapshot, open), Some((open, close)));
    assert_eq!(matching_bracket_pair(&snapshot, close), Some((close, open)));

    let buffer = labonair_editor::EditorBuffer::from_text("λ [x]");
    let snapshot = buffer.snapshot();
    let text = snapshot.text();
    let open = text.find('[').expect("opening bracket");
    let close = text.find(']').expect("closing bracket");
    assert_eq!(
        matching_bracket_pair(&snapshot, snapshot.byte_len()),
        Some((close, open))
    );
}

#[test]
fn bracket_matching_ignores_non_brackets_unmatched_brackets_and_utf8_interiors() {
    let buffer = labonair_editor::EditorBuffer::from_text("name");
    assert_eq!(matching_bracket_pair(&buffer.snapshot(), 1), None);
    let buffer = labonair_editor::EditorBuffer::from_text("(open");
    assert_eq!(matching_bracket_pair(&buffer.snapshot(), 0), None);
    let buffer = labonair_editor::EditorBuffer::from_text("λ()");
    assert_eq!(matching_bracket_pair(&buffer.snapshot(), 1), None);
}

#[test]
fn vim_cursor_shape_follows_mode_and_inherits_the_editor_default() {
    let prefs = editor_prefs(|editor| {
        editor.editor_cursor_style = Some(EditorCursorStyle::Bar);
        editor.vim_cursor_shape_normal = Some(VimCursorShape::Block);
        editor.vim_cursor_shape_insert = Some(VimCursorShape::Inherit);
        editor.vim_cursor_shape_replace = Some(VimCursorShape::Underline);
        editor.vim_cursor_shape_visual = Some(VimCursorShape::Underline);
    });

    assert_eq!(effective_cursor_style(&prefs, None), EditorCursorStyle::Bar);
    assert_eq!(
        effective_cursor_style(&prefs, Some(VimMode::Normal)),
        EditorCursorStyle::Block
    );
    assert_eq!(
        effective_cursor_style(&prefs, Some(VimMode::Insert)),
        EditorCursorStyle::Bar
    );
    assert_eq!(
        effective_cursor_style(&prefs, Some(VimMode::VisualLine)),
        EditorCursorStyle::Underline
    );
    assert_eq!(
        effective_cursor_style(&prefs, Some(VimMode::Replace)),
        EditorCursorStyle::Underline
    );
}

#[test]
fn hollow_cursor_style_is_used_by_non_vim_and_inherited_vim_modes() {
    let prefs = editor_prefs(|editor| {
        editor.editor_cursor_style = Some(EditorCursorStyle::Hollow);
        editor.vim_cursor_shape_insert = Some(VimCursorShape::Inherit);
    });

    assert_eq!(
        effective_cursor_style(&prefs, None),
        EditorCursorStyle::Hollow
    );
    assert_eq!(
        effective_cursor_style(&prefs, Some(VimMode::Insert)),
        EditorCursorStyle::Hollow
    );
}

#[gpui::test]
fn toggle_preview_switches_between_source_and_preview(cx: &mut TestAppContext) {
    let view = setup(cx);
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.doc = Document::from_file("notes.md".into(), "# hi", 1);
            assert_eq!(view.view_mode(), ViewMode::Source);
            assert!(
                view.dispatch_registered_command(labonair_editor::command_ids::TOGGLE_PREVIEW, cx)
            );
            assert_eq!(view.view_mode(), ViewMode::Preview);
            assert!(view.preview_active());
            assert!(
                view.dispatch_registered_command(labonair_editor::command_ids::TOGGLE_PREVIEW, cx)
            );
            assert_eq!(view.view_mode(), ViewMode::Source);

            view.doc = Document::from_file("main.rs".into(), "fn main() {}", 1);
            assert!(!view.preview_active());
        });
    });
}

#[gpui::test]
fn view_groups_choose_their_content_form_independently(cx: &mut TestAppContext) {
    let view = setup(cx);
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.doc = Document::from_file("notes.md".into(), "# hi", 1);
            let first = view.active_group();
            let second = view.add_group(cx);
            assert_eq!(view.group_view_mode(second), ViewMode::Source);

            view.set_view_mode(ViewMode::Preview, cx);
            assert!(view.group_preview_active(second));
            assert!(!view.group_preview_active(first));

            assert!(view.focus_group(first, cx));
            assert_eq!(view.view_mode(), ViewMode::Source);
            assert!(view.group_preview_active(second));

            view.set_view_mode(ViewMode::Preview, cx);
            assert!(view.focus_group(second, cx));
            view.set_view_mode(ViewMode::Source, cx);
            assert!(view.group_preview_active(first));
            assert!(!view.group_preview_active(second));
        });
    });
}

#[gpui::test]
fn first_document_text_row_has_visible_layout_bounds(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Dark));
        let mut editor = EditorView::new(theme, cx);
        editor.doc = Document::from_file(
            "LICENSE".into(),
            "Apache License\nVersion 2.0, January 2004\n",
            1,
        );
        editor
    });

    let row_bounds = cx
        .debug_bounds("editor-first-text-row")
        .expect("the first document text row should be rendered");
    assert!(f32::from(row_bounds.size.width) > 0.0);
    assert!(f32::from(row_bounds.size.height) > 0.0);
    let text_area_height = cx.cx.update(|app| {
        view.read(app)
            .bounds
            .map(|bounds| f32::from(bounds.size.height))
    });
    assert!(
        text_area_height.is_some_and(|height| height > 0.0),
        "the editor text area must have a nonzero viewport height"
    );
    let first_line = cx.cx.update(|app| view.read(app).doc.snapshot().line(0));
    assert_eq!(first_line, "Apache License");
}

#[gpui::test]
fn manual_language_mode_refreshes_editor_owned_language_state(cx: &mut TestAppContext) {
    let view = setup(cx);
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.doc = Document::from_file("notes.txt".into(), "fn main() {}", 1);
            assert_eq!(view.doc.language, Language::PlainText);

            view.set_language_mode(Language::Rust, cx);

            assert_eq!(view.doc.language, Language::Rust);
            assert_eq!(view.syntax.language(), Language::Rust);
            assert_eq!(view.session_snapshot().language, "Rust");
            assert!(view.lsp.open);
        });
    });
}

#[gpui::test]
fn edits_set_dirty_and_emit(cx: &mut TestAppContext) {
    let view = setup(cx);
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.doc = Document::from_file("t.txt".into(), "abc", 1);
            v.doc.move_caret(Motion::DocEnd, false);
            v.edit(cx, |d| d.insert("d"));
            assert!(v.is_dirty());
            assert_eq!(v.doc.text(), "abcd");
        });
    });
}

#[gpui::test]
fn registered_read_only_command_locks_and_unlocks_the_document(cx: &mut TestAppContext) {
    let view = setup(cx);
    cx.update(|cx| {
        view.update(cx, |this, cx| {
            this.doc = Document::from_file("lock.txt".into(), "text", 1);

            assert!(this
                .dispatch_registered_command(labonair_editor::command_ids::TOGGLE_READ_ONLY, cx));
            assert!(this.doc.temporary_read_only());
            assert!(!this.doc.can_edit());

            assert!(this
                .dispatch_registered_command(labonair_editor::command_ids::TOGGLE_READ_ONLY, cx));
            assert!(!this.doc.temporary_read_only());
            assert!(this.doc.can_edit());
        });
    });
}

#[gpui::test]
fn live_prefs_toggle_vim_and_indent(cx: &mut TestAppContext) {
    let view = setup(cx);
    cx.update(|cx| {
        install_editor_prefs(cx, |e| {
            e.editor_indent_with_tabs = Some(false);
            e.editor_tab_size = Some(3);
            e.editor_modal_mode = Some(EditorModalMode::Vim);
        });
    });
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.apply_prefs(cx);
            assert!(v.vim.is_some(), "vim enabled via prefs");
            assert!(v.helix.is_none(), "Vim takes precedence over Helix");
            assert_eq!(v.indent_unit(), "   ");
            let key_context = v.keymap_context();
            assert!(key_context_matches(
                &key_context,
                "EditorVim && editor_mode == vim && modal_mode == normal",
            ));
        });
    });
    cx.update(|cx| {
        install_editor_prefs(cx, |e| {
            e.editor_modal_mode = Some(EditorModalMode::Helix);
            e.editor_indent_with_tabs = Some(true);
        });
    });
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.apply_prefs(cx);
            assert!(v.vim.is_none(), "vim disabled via prefs");
            assert!(v.helix.is_some(), "Helix enabled via prefs");
            assert_eq!(v.indent_unit(), "\t");
        });
    });
}

#[gpui::test]
fn registered_indent_commands_use_live_tab_settings(cx: &mut TestAppContext) {
    let view = setup(cx);
    cx.update(|cx| {
        install_editor_prefs(cx, |editor| {
            editor.editor_indent_with_tabs = Some(false);
            editor.editor_tab_size = Some(3);
        });
    });
    cx.update(|cx| {
        view.update(cx, |this, cx| {
            this.apply_prefs(cx);
            this.doc = Document::from_file("test.rs".into(), "line", 1);
            this.doc.cursor = Position::default();

            assert!(this.dispatch_registered_command(labonair_editor::command_ids::INDENT, cx));
            assert_eq!(this.doc.text(), "   line");
            assert!(this.dispatch_registered_command(labonair_editor::command_ids::OUTDENT, cx));
            assert_eq!(this.doc.text(), "line");
        });
    });

    cx.update(|cx| {
        install_editor_prefs(cx, |editor| {
            editor.editor_indent_with_tabs = Some(true);
        });
    });
    cx.update(|cx| {
        view.update(cx, |this, cx| {
            this.apply_prefs(cx);
            assert!(this.dispatch_registered_command(labonair_editor::command_ids::INDENT, cx));
            assert_eq!(this.doc.text(), "\tline");
            assert!(this.dispatch_registered_command(labonair_editor::command_ids::OUTDENT, cx));
            assert_eq!(this.doc.text(), "line");
        });
    });
}

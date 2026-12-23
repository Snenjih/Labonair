// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings fields of the editor area.

use super::*;

pub(super) fn fields() -> Vec<AnyField> {
    use FieldControl::{Float, Int, Segmented, Select, Switch, Text};
    vec![
        field!(
            editor.editor_tab_size,
            "editorTabSize",
            Int { min: 2, max: 8, step: 2 },
            "Tab size",
            "Spaces per indentation level."
        ),
        field!(
            editor.editor_word_wrap,
            "editorWordWrap",
            Switch,
            "Word wrap",
            "Wrap long lines to the viewport width."
        ),
        field!(
            editor.editor_line_numbers,
            "editorLineNumbers",
            Switch,
            "Line numbers",
            "Show the line-number gutter."
        ),
        field!(
            editor.editor_relative_line_numbers,
            "editorRelativeLineNumbers",
            Switch,
            "Relative line numbers",
            "Number lines relative to the cursor."
        ),
        field!(
            editor.editor_indent_with_tabs,
            "editorIndentWithTabs",
            Switch,
            "Indent with tabs",
            "Use tab characters instead of spaces."
        ),
        field!(
            editor.editor_auto_close_brackets,
            "editorAutoCloseBrackets",
            Switch,
            "Auto-close brackets",
            "Insert and skip over matching brackets and quotes while typing."
        ),
        field!(
            editor.editor_auto_surround,
            "editorAutoSurround",
            Switch,
            "Surround selections",
            "Wrap selected text when typing an opening bracket or quote."
        ),
        field!(
            editor.editor_drag_and_drop_selection,
            "editorDragAndDropSelection",
            Switch,
            "Drag selected text",
            "Move a selected range by dragging it to another place in the editor."
        ),
        field!(
            editor.editor_multi_cursor_modifier,
            "editorMultiCursorModifier",
            Select(&[
                ("alt", "Alt"),
                ("control", "Control"),
                ("platform", "Platform key (Command / Super)")
            ]),
            "Multi-cursor modifier",
            "Hold this modifier while clicking or dragging to add cursors or select a rectangle."
        ),
        field!(
            editor.editor_mouse_wheel_zoom,
            "editorMouseWheelZoom",
            Switch,
            "Modifier + mouse wheel zoom",
            "Zoom the editor font with the platform modifier and mouse wheel."
        ),
        field_with_details!(
            editor.editor_scroll_sensitivity,
            "editorScrollSensitivity",
            Float { min_centi: 25, max_centi: 500, step_centi: 25 },
            "Scroll sensitivity",
            "Scale normal mouse-wheel scrolling in the editor.",
            "×",
            "Applies while scrolling without Alt."
        ),
        field_with_details!(
            editor.editor_fast_scroll_sensitivity,
            "editorFastScrollSensitivity",
            Float { min_centi: 100, max_centi: 2000, step_centi: 100 },
            "Fast scroll sensitivity",
            "Scale editor scrolling while holding Alt.",
            "×",
            "Applies while scrolling with Alt held."
        ),
        field_with_details!(
            editor.editor_vertical_scroll_margin,
            "editorVerticalScrollMargin",
            Int { min: 0, max: 20, step: 1 },
            "Vertical scroll margin",
            "Keep this many rows around the cursor when it scrolls into view.",
            "lines",
            "The margin shrinks automatically for short editor viewports."
        ),
        field!(
            editor.editor_indentation_guides,
            "editorIndentationGuides",
            Switch,
            "Indentation guides",
            "Show vertical guides for indentation levels."
        ),
        field!(
            editor.editor_whitespace,
            "editorWhitespace",
            Select(&[
                ("none", "None"),
                ("selection", "Selection"),
                ("boundary", "Boundary"),
                ("all", "All")
            ]),
            "Whitespace",
            "Show spaces, tabs, and line endings in the editor."
        ),
        field!(
            editor.editor_whitespace_space,
            "editorWhitespaceSpace",
            Text,
            "Space marker",
            "Single character used to display spaces when whitespace is visible."
        ),
        field!(
            editor.editor_whitespace_tab,
            "editorWhitespaceTab",
            Text,
            "Tab marker",
            "Single character used to display tabs when whitespace is visible."
        ),
        field!(
            editor.editor_minimap,
            "editorMinimap",
            Select(&[
                ("never", "Never"),
                ("auto", "When the document overflows"),
                ("always", "Always")
            ]),
            "Minimap visibility",
            "Choose when a compact code overview appears at the editor edge."
        ),
        field!(
            editor.editor_minimap_display_in,
            "editorMinimapDisplayIn",
            Select(&[("active_editor", "Active editor"), ("all", "All editors")]),
            "Minimap in",
            "Choose whether the minimap appears only in the active editor or in every editor."
        ),
        field!(
            editor.image_viewer_unit,
            "imageViewerUnit",
            Select(&[("binary", "Binary (KiB, MiB)"), ("decimal", "Decimal (kB, MB)")]),
            "Image file size units",
            "Choose binary or decimal units for image metadata."
        ),
        field!(
            editor.editor_minimap_thumb,
            "editorMinimapThumb",
            Select(&[("always", "Always"), ("hover", "On hover")]),
            "Minimap viewport thumb",
            "Choose when the minimap viewport indicator is visible."
        ),
        field!(
            editor.editor_minimap_thumb_border,
            "editorMinimapThumbBorder",
            Select(&[
                ("left_open", "Left open"),
                ("all", "All sides"),
                ("none", "No border")
            ]),
            "Minimap thumb border",
            "Choose which border sides are drawn around the minimap viewport."
        ),
        field!(
            editor.editor_minimap_current_line_highlight,
            "editorMinimapCurrentLineHighlight",
            Select(&[
                ("inherit", "Use editor setting"),
                ("always", "Always"),
                ("never", "Never")
            ]),
            "Minimap current line",
            "Control the current-line background in the minimap."
        ),
        field_with_details!(
            editor.editor_minimap_max_width_columns,
            "editorMinimapMaxWidthColumns",
            Int { min: 20, max: 160, step: 1 },
            "Minimap maximum width",
            "Limit the minimap width in compact text columns.",
            "columns",
            "The minimap uses the smaller of this limit and the available editor width."
        ),
        field!(
            editor.editor_scrollbar_show,
            "editorScrollbarShow",
            Select(&[
                ("auto", "When needed"),
                ("system", "System default"),
                ("always", "Always"),
                ("never", "Never")
            ]),
            "Scrollbar visibility",
            "Choose when editor scrollbars are visible."
        ),
        field!(
            editor.editor_scrollbar_cursors,
            "editorScrollbarCursors",
            Switch,
            "Cursor markers",
            "Show each editor cursor in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_git_diff,
            "editorScrollbarGitDiff",
            Switch,
            "Git change markers",
            "Show added, modified, and deleted lines in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_search_results,
            "editorScrollbarSearchResults",
            Switch,
            "Search result markers",
            "Show in-buffer search matches in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_selected_text,
            "editorScrollbarSelectedText",
            Switch,
            "Selected text markers",
            "Show occurrences of selected text in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_selected_symbol,
            "editorScrollbarSelectedSymbol",
            Switch,
            "Selected symbol markers",
            "Show occurrences of the symbol at the cursor in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_diagnostics,
            "editorScrollbarDiagnostics",
            Select(&[
                ("all", "All severities"),
                ("information", "Information and above"),
                ("warning", "Warnings and errors"),
                ("error", "Errors only")
            ]),
            "Diagnostic markers",
            "Set the highest diagnostic severity shown in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_horizontal,
            "editorScrollbarHorizontal",
            Switch,
            "Horizontal scrollbar",
            "Show a horizontal scrollbar when unwrapped lines overflow."
        ),
        field!(
            editor.editor_scrollbar_vertical,
            "editorScrollbarVertical",
            Switch,
            "Vertical scrollbar",
            "Show a vertical scrollbar when the document overflows."
        ),
        field!(
            editor.editor_bracket_matching,
            "editorBracketMatching",
            Switch,
            "Bracket matching",
            "Highlight matching brackets when the caret is adjacent."
        ),
        field!(
            editor.editor_rulers,
            "editorRulers",
            Text,
            "Rulers",
            "Comma-separated display columns, for example 80,120."
        ),
        field!(
            editor.editor_scroll_beyond_last_line,
            "editorScrollBeyondLastLine",
            Switch,
            "Scroll beyond last line",
            "Allow blank space below the final line."
        ),
        field!(
            editor.editor_sticky_context,
            "editorStickyContext",
            Switch,
            "Sticky context",
            "Keep the current symbol context visible while scrolling."
        ),
        field!(
            editor.editor_diagnostics,
            "editorDiagnostics",
            Switch,
            "Diagnostics",
            "Show syntax and language-service diagnostics."
        ),
        field!(
            editor.editor_diagnostics_max_severity,
            "editorDiagnosticsMaxSeverity",
            Select(&[
                ("all", "All severities"),
                ("information", "Information and above"),
                ("warning", "Warnings and errors"),
                ("error", "Errors only")
            ]),
            "Diagnostic severity",
            "Set the highest severity shown in the editor and Error Lens."
        ),
        field!(
            editor.editor_lsp_document_colors,
            "editorLspDocumentColors",
            Select(&[("off", "Off"), ("inlay", "Inlay preview"), ("inline", "Inline tint")]),
            "Document colors",
            "Choose how colors reported by a language server appear in source files."
        ),
        field!(
            editor.editor_error_lens,
            "editorErrorLens",
            Switch,
            "Error Lens",
            "Show the highest-severity diagnostic message after its source line."
        ),
        field!(
            editor.editor_semantic_tokens,
            "editorSemanticTokens",
            Switch,
            "Semantic tokens",
            "Show semantic token colours when a local provider supports them."
        ),
        field!(
            editor.editor_code_lens,
            "editorCodeLens",
            Switch,
            "Code Lens",
            "Show language-server actions and metadata above declarations when supported."
        ),
        field!(
            editor.editor_inlay_hints,
            "editorInlayHints",
            Switch,
            "Inlay hints",
            "Show inline parameter and type hints when a language server supports them."
        ),
        field!(
            editor.editor_inlay_type_hints,
            "editorInlayTypeHints",
            Switch,
            "Type hints",
            "Show type annotations supplied as inlay hints."
        ),
        field!(
            editor.editor_inlay_parameter_hints,
            "editorInlayParameterHints",
            Switch,
            "Parameter hints",
            "Show parameter labels supplied as inlay hints."
        ),
        field!(
            editor.editor_inlay_other_hints,
            "editorInlayOtherHints",
            Switch,
            "Other hints",
            "Show inlay hints without a type or parameter classification."
        ),
        field!(
            editor.editor_inlay_show_background,
            "editorInlayShowBackground",
            Switch,
            "Hint background",
            "Draw a subtle background behind inline hints."
        ),
        field!(
            editor.editor_git_gutter,
            "editorGitGutter",
            Switch,
            "Git gutter",
            "Show line change markers from the Git review bridge."
        ),
        field!(
            editor.editor_git_word_diff,
            "editorGitWordDiff",
            Switch,
            "Git word diff",
            "Show intra-line Git change decorations without changing gutter markers."
        ),
        field!(
            editor.editor_diff_view_style,
            "editorDiffViewStyle",
            Segmented(&[("split", "Split"), ("unified", "Unified")]),
            "Diff view style",
            "Show diffs side by side or as one unified column."
        ),
        field_with_details!(
            editor.editor_minimum_split_diff_width,
            "editorMinimumSplitDiffWidth",
            Int { min: 0, max: 400, step: 10 },
            "Minimum split diff width",
            "Below this width a split diff renders unified until the view is wide enough again (0 = always split).",
            "columns",
            "Applies to open and new diff views."
        ),
        field!(
            editor.editor_diff_hunk_style,
            "editorDiffHunkStyle",
            Select(&[("stagedHollow", "Staged hollow"), ("unstagedHollow", "Unstaged hollow")]),
            "Diff hunk style",
            "Which hunks a diff draws as an outline instead of a filled block."
        ),
        field!(
            editor.editor_diff_show_stage_restore_buttons,
            "editorDiffShowStageRestoreButtons",
            Switch,
            "Diff stage and restore buttons",
            "Show Stage, Unstage and Restore controls on diff hunks."
        ),
        field!(
            editor.editor_diff_base,
            "editorDiffBase",
            Select(&[("head", "HEAD"), ("defaultBranch", "Default branch")]),
            "Diff base",
            "What the Diff command compares the working tree with."
        ),
        field!(
            editor.editor_diff_collapse_untracked,
            "editorDiffCollapseUntracked",
            Switch,
            "Collapse untracked files in diffs",
            "Fold untracked files the first time a diff lists them."
        ),
        field!(
            editor.editor_diff_solo_show_full_file,
            "editorDiffSoloShowFullFile",
            Switch,
            "Single-file diff shows full file",
            "Start a single-file diff with the whole file instead of only the changes."
        ),
        field_with_details!(
            editor.editor_diff_excerpt_context_lines,
            "editorDiffExcerptContextLines",
            Int { min: 0, max: 50, step: 1 },
            "Diff context lines",
            "Unchanged lines shown around each change in a diff.",
            "lines",
            "Applies to open and new diff views."
        ),
        field_with_details!(
            editor.editor_diff_expand_excerpt_lines,
            "editorDiffExpandExcerptLines",
            Int { min: 1, max: 100, step: 1 },
            "Diff expand step",
            "Lines revealed each time a diff expand control is clicked.",
            "lines",
            "Applies to open and new diff views."
        ),
        field!(
            editor.editor_git_blame_status,
            "editorGitBlameStatus",
            Switch,
            "Git blame in status bar",
            "Show author and commit information for the current line in the editor status bar."
        ),
        field!(
            editor.editor_completion,
            "editorCompletion",
            Switch,
            "Completion",
            "Enable local completion suggestions when supported."
        ),
        field!(
            editor.editor_hover,
            "editorHover",
            Switch,
            "Hover information",
            "Show local hover information when supported."
        ),
        field!(
            editor.editor_format_on_save,
            "editorFormatOnSave",
            Switch,
            "Format on save",
            "Apply the editor's local formatter before saving (off by default)."
        ),
        field!(
            editor.editor_auto_save,
            "editorAutoSave",
            Switch,
            "Auto save",
            "Save after a quiet period following edits (off by default)."
        ),
        field_with_details!(
            editor.editor_auto_save_delay,
            "editorAutoSaveDelay",
            Int { min: 250, max: 60000, step: 250 },
            "Auto-save delay",
            "Quiet period before auto-save.",
            "ms",
            "Only applies when auto save is enabled."
        ),
        field!(
            editor.editor_trim_trailing_whitespace,
            "editorTrimTrailingWhitespace",
            Switch,
            "Trim trailing whitespace",
            "Remove trailing spaces during save (off by default)."
        ),
        field!(
            editor.editor_insert_final_newline,
            "editorInsertFinalNewline",
            Switch,
            "Final newline",
            "Append a final newline during save (off by default)."
        ),
        field!(
            editor.editor_show_cursor_position,
            "editorShowCursorPosition",
            Switch,
            "Cursor position",
            "Show line and column in the editor status affordance."
        ),
        field!(
            editor.editor_show_selection_stats,
            "editorShowSelectionStats",
            Switch,
            "Selection statistics",
            "Show selected character and line counts."
        ),
        field!(
            editor.editor_show_outline,
            "editorShowOutline",
            Switch,
            "Code outline",
            "Expose the document symbol outline affordance."
        ),
        field!(
            editor.editor_selections_menu,
            "editorSelectionsMenu",
            Switch,
            "Selections menu",
            "Show selection and multi-cursor actions in the editor pane header."
        ),
        field!(
            editor.editor_toolbar_breadcrumbs,
            "editorToolbarBreadcrumbs",
            Switch,
            "Breadcrumbs",
            "Show the file path and current symbol in the editor pane header."
        ),
        field!(
            editor.editor_toolbar_quick_actions,
            "editorToolbarQuickActions",
            Switch,
            "Quick actions",
            "Show editor quick actions, including buffer search."
        ),
        field!(
            editor.editor_toolbar_code_actions,
            "editorToolbarCodeActions",
            Switch,
            "Code actions",
            "Show the code actions button when the active language service supports it."
        ),
        field_with_details!(
            editor.editor_autocomplete_debounce_ms,
            "editorAutocompleteDebounceMs",
            Int { min: 50, max: 2000, step: 50 },
            "Completion delay",
            "Debounce local completion requests.",
            "ms",
            "Only affects local completion providers."
        ),
        field_with_details!(
            editor.editor_inlay_edit_debounce_ms,
            "editorInlayEditDebounceMs",
            Int { min: 0, max: 10000, step: 50 },
            "Inlay edit delay",
            "Wait after an edit before requesting inlay hints.",
            "ms",
            "Applies to the active editor buffer."
        ),
        field_with_details!(
            editor.editor_inlay_scroll_debounce_ms,
            "editorInlayScrollDebounceMs",
            Int { min: 0, max: 2000, step: 10 },
            "Inlay scroll delay",
            "Wait after scrolling before requesting inlay hints for the viewport.",
            "ms",
            "Applies to the active editor buffer."
        ),
        field_with_details!(
            editor.editor_error_lens_delay_ms,
            "editorErrorLensDelayMs",
            Int { min: 0, max: 5000, step: 50 },
            "Error Lens delay",
            "Wait before updating inline diagnostic messages.",
            "ms",
            "Applies after diagnostics change."
        ),
        field_with_details!(
            editor.editor_error_lens_spacing,
            "editorErrorLensSpacing",
            Int { min: 0, max: 32, step: 1 },
            "Error Lens spacing",
            "Set the gap between source text and inline diagnostic messages.",
            "em",
            "Applies to the active editor buffer."
        ),
        field_with_details!(
            editor.editor_error_lens_minimum_column,
            "editorErrorLensMinimumColumn",
            Int { min: 0, max: 2000, step: 10 },
            "Error Lens minimum column",
            "Set the earliest display column for inline diagnostic messages.",
            "columns",
            "Applies to the active editor buffer."
        ),
        field_with_details!(
            editor.editor_max_file_size_mb,
            "editorMaxFileSizeMb",
            Int { min: 1, max: 512, step: 1 },
            "Maximum text file size",
            "Reject text loads above this size and keep them out of the edit buffer.",
            "MB",
            "Files above the limit remain unopened in the editor."
        ),
        field!(
            editor.editor_modal_mode,
            "editorMode",
            Segmented(&[("normal", "Normal"), ("vim", "Vim"), ("helix", "Helix")]),
            "Editor mode",
            "Choose normal, Vim, or selection-first Helix editing."
        ),
        field!(
            editor.editor_theme,
            "editorTheme",
            Select(&[
                ("auto", "Auto"),
                ("atomone", "Atom One"),
                ("aura", "Aura"),
                ("copilot", "Copilot"),
                ("github-dark", "GitHub Dark"),
                ("github-light", "GitHub Light"),
                ("nord", "Nord"),
                ("tokyo-night", "Tokyo Night"),
                ("xcode-dark", "Xcode Dark"),
                ("xcode-light", "Xcode Light")
            ]),
            "Syntax theme",
            "Editor colour scheme (auto follows the app theme)."
        ),
        field!(
            editor.vim_hlsearch,
            "vimHlsearch",
            Switch,
            "Vim: highlight search",
            "Highlight all matches of the last search pattern."
        ),
        field!(
            editor.vim_incsearch,
            "vimIncsearch",
            Switch,
            "Vim: incremental search",
            "Show search matches as you type."
        ),
        field!(
            editor.vim_smartcase,
            "vimSmartcase",
            Switch,
            "Vim: smart case",
            "Case-insensitive search unless the pattern has an uppercase letter."
        ),
        field!(
            editor.editor_highlight_current_line,
            "editorHighlightCurrentLine",
            Switch,
            "Highlight current line",
            "Tint the line the caret is on."
        ),
        field!(
            editor.editor_selection_highlight,
            "editorSelectionHighlight",
            Switch,
            "Highlight selected text",
            "Highlight other exact occurrences of the selected text in this buffer."
        ),
        field!(
            editor.editor_rounded_selection,
            "editorRoundedSelection",
            Switch,
            "Rounded selection corners",
            "Round the corners of text-selection backgrounds."
        ),
        field!(
            editor.editor_cursor_style,
            "editorCursorStyle",
            Select(&[
                ("block", "Block"),
                ("underline", "Underline"),
                ("hollow", "Hollow"),
                ("bar", "Bar")
            ]),
            "Cursor style",
            "Shape of the editor caret."
        ),
        field!(
            editor.vim_cursor_shape_normal,
            "vimCursorShapeNormal",
            Select(&[
                ("inherit", "Inherit editor style"),
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Vim: normal cursor shape",
            "Caret shape while Vim is in Normal mode."
        ),
        field!(
            editor.vim_cursor_shape_insert,
            "vimCursorShapeInsert",
            Select(&[
                ("inherit", "Inherit editor style"),
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Vim: insert cursor shape",
            "Caret shape while Vim is in Insert mode."
        ),
        field!(
            editor.vim_cursor_shape_replace,
            "vimCursorShapeReplace",
            Select(&[
                ("inherit", "Inherit editor style"),
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Vim: replace cursor shape",
            "Caret shape while Vim is in Replace mode."
        ),
        field!(
            editor.vim_cursor_shape_visual,
            "vimCursorShapeVisual",
            Select(&[
                ("inherit", "Inherit editor style"),
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Vim: visual cursor shape",
            "Caret shape while Vim is in Visual or Visual Line mode."
        ),
        field!(
            editor.editor_cursor_blink,
            "editorCursorBlink",
            Switch,
            "Cursor blink",
            "Blink the caret while the editor is focused."
        ),
        field_with_details!(
            editor.editor_cursor_blink_interval_ms,
            "editorCursorBlinkIntervalMs",
            Int { min: 100, max: 5000, step: 100 },
            "Cursor blink interval",
            "Time between caret blink phases.",
            "ms",
            "Only applies while the editor is focused."
        ),
        field!(
            editor.search_case_sensitive,
            "searchCaseSensitive",
            Switch,
            "Search: case sensitive",
            "Use case-sensitive matching for new searches."
        ),
        field!(
            editor.search_smart_case,
            "searchSmartCase",
            Switch,
            "Search: smart case",
            "Match case when the query contains uppercase letters."
        ),
        field!(
            editor.search_whole_word,
            "searchWholeWord",
            Switch,
            "Search: whole word",
            "Match complete words for new searches."
        ),
        field!(
            editor.search_regex,
            "searchRegex",
            Switch,
            "Search: regular expressions",
            "Treat new search queries as regular expressions."
        ),
        field!(
            editor.search_wrap,
            "searchWrap",
            Switch,
            "Search: wrap around",
            "Continue from the opposite end after reaching the last match."
        ),
        field!(
            editor.search_center_on_match,
            "searchCenterOnMatch",
            Switch,
            "Search: center current match",
            "Keep the active search result near the middle of the editor viewport."
        ),
        field!(
            editor.search_include_ignored,
            "searchIncludeIgnored",
            Switch,
            "Project search: include ignored files",
            "Include files excluded by Git and ignore rules in project results."
        ),
        field!(
            editor.search_on_type,
            "searchOnType",
            Switch,
            "Project search: search as you type",
            "Update project results while typing; turn off to search with Enter."
        ),
        field!(
            editor.search_seed_from_cursor,
            "searchSeedFromCursor",
            Select(&[
                ("always", "Always"),
                ("selection", "Selection"),
                ("never", "Never")
            ]),
            "Search: seed from buffer",
            "Choose whether a new search uses the selected text or word under the cursor."
        ),
    ]
}

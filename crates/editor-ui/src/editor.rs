// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! GPUI code-editor view.
//!
//! Renders and drives a [`labonair_editor::Document`]: viewport-based line
//! rendering with a line-number gutter, caret + selection, keyboard editing,
//! undo/redo, `Cmd-S` save (atomic write via
//! [`labonair_filesystem::file::save_editor_file_lifecycle_sync`]), a find /
//! replace bar (`Cmd-F`), and external-change detection with a reload banner.
//!
//! The view owns no file IO on the main thread — reads and writes run on
//! `cx.background_executor().spawn`. It emits [`EditorEvent`] for the hosting
//! Workspace to mirror the dirty flag and peek state onto its tab.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, px, AnyElement, App, AppContext, Bounds, ClickEvent, ClipboardItem, Context, Div,
    Entity, EventEmitter, FocusHandle, Focusable, Font, HighlightStyle, Hsla, InteractiveElement,
    IntoElement, KeyContext, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollWheelEvent, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Task, Window,
};
use labonair_commands_core::{CommandError, CommandId};
use labonair_filesystem::file::{
    load_editor_file_lifecycle_with_encoding_sync, save_editor_file_lifecycle_sync,
    stat_editor_file_sync, EditorFileError, EditorFileStat, EditorLifecycleLoad, StorageBom,
    StorageEncoding, StorageFileCapabilities, StorageFileIdentity, StorageFileSnapshot,
    StorageLineEnding, StorageSaveIntent,
};
use labonair_settings::content::editor::{
    EditorCursorStyle, EditorDiagnosticMaxSeverity, EditorDocumentColorMode,
    EditorMinimapCurrentLineHighlight, EditorMinimapDisplayIn, EditorMinimapThumb,
    EditorMinimapThumbBorder, EditorMinimapVisibility, EditorModalMode, EditorScrollbarVisibility,
    MultiCursorModifier, SearchSeedBehavior, VimCursorShape,
};
use labonair_settings::{EditorSettings, Settings as _, SettingsStore};

use labonair_editor::completion_context::{
    completion_kind_label, completion_range, next_completion_selection, parse_completion_snippet,
    MAX_COMPLETION_ITEMS,
};
use labonair_editor::language_service_view::{
    diagnostic_at_position, diagnostic_hover_text, diagnostic_menu_labels,
    document_color_at_position, document_color_hover_text, document_link_at_position,
    error_lens_for_line, inlay_hint_tooltip_at_position, language_service_controls_available,
    language_service_status_label, navigation_target_label,
    project_diagnostic_error_warning_counts, response_error_text, signature_help_render_eligible,
    SignatureHelpUiState,
};
use labonair_editor::{
    apply_text_policies,
    command_provider::{
        route_for_command, EditorCommandInvocation, EditorCommandRoute, EditorLanguageCommand,
        EditorUiCommand, LanguageSelection,
    },
    document::Motion,
    document_syntax,
    editing::{EditIntent, EditorCommand, EditorCommandResult},
    expand_emmet_abbreviation, find, find_all,
    lifecycle::{
        FileCapabilities, FileLifecycleEvent, FileState, LineEnding, ReloadDecision, SaveIntent,
    },
    map_range_through_edits, next_match_with_wrap, replace_all_checked, replace_one,
    word_at_cursor, Anchor, AnchorAffinity, AnchorRange, BufferSnapshot, CallHierarchyCall,
    CallHierarchyItem, CancellationToken, CodeLens, DisplayConfig, DisplayDiagnostic,
    DisplayDocumentColor, DisplayGitDecoration, DisplayMap, DisplayRow, DisplayRowKind,
    DisplaySemanticToken, DisplaySnapshot, DisplayTextProjection, Document, DocumentLink,
    DocumentVersion, Edit, EditorEditability, EditorSessionId, EditorSessionSnapshot,
    EditorViewSession, FoldRange, FoldingRange, GitBlameRequest, GitBlameSnapshot,
    GitDecorationProvider, GitDecorationRequest, GitDiscardPreview, GitEditorCommand,
    GitGutterError, GitGutterSnapshot, GitHunkAction, GitHunkActionKind, GitHunkStatus, Helix,
    HelixKey, HelixMode, HunkActionSink, InlayHint, InlayHintKind, KillRing, Language, LanguageId,
    LanguageServers, LanguageServiceCapabilities, LanguageServiceCommand,
    LanguageServiceEditRequest, LanguageServiceEditResponse, LanguageServiceRequest,
    LanguageServiceResponse, LanguageServiceResult, LanguageServiceRuntime,
    LanguageServiceRuntimeSnapshot, LanguageServiceRuntimeSource, LanguageServiceRuntimeStatus,
    LanguageServiceState, LocalLanguageServiceRequest, LspPosition, LspRange, Match,
    NavigationHistory, NavigationLocation, NavigationTarget, Position, ProjectDiagnosticRegistry,
    ProjectSearchHit, ProjectSearchQuery, ProjectSearchRequest, ProjectSearchResult,
    ProjectSearchSession, ProjectSearchSnapshot, Revision, SavePolicy, SearchError, SearchOptions,
    SearchQuery, Selection, SelectionSet, ServerLease, SyntaxHighlighter, TextRange, Viewport, Vim,
    VimKey, VimMode, VimOptions, WhitespaceMode,
};
use labonair_editor::{build_breadcrumb_state, BreadcrumbState};

use crate::preview::PreviewView;
use crate::preview_mode::{self, PreviewKind, ViewMode};
use crate::syntax_theme::EditorPalette;
use labonair_activity_ui::{try_activity_center, ActivityDraft, ActivityKind};
use labonair_notifications::{notification_center, Notification};
use labonair_theme::{modal_scrim, EditorSurface, FontRole, ThemeStore};
use labonair_ui_kit::{
    banner, button, button_disabled, context_menu, icon_button_builder, popover_menu, text_field,
    text_field_surface, text_input, ButtonSize, ButtonVariant, HeaderAction, HeaderContribution,
    IconButtonShape, IconName, InputEvent, InputState, ListItem, MenuItem, Palette, Severity,
    SubmenuHoverSource, TextFieldState, Tooltip,
};
use preview::GroupPreview;

mod chrome;
mod command_invocations;
mod construct;
mod display;
mod editing;
mod file_io;
mod find;
mod git;
mod groups;
mod input;
mod language_services;
mod language_views;
mod minimap;
mod mirror;
mod navigation;
mod preview;
mod prompts;
mod render;
mod scrollbars;
mod scrolling;
#[cfg(test)]
mod test_support;

use chrome::*;
use display::*;
use find::*;
use git::*;
use input::*;
use language_services::*;
use minimap::*;
use scrollbars::*;
use scrolling::*;
mod events;
pub use events::EditorEvent;

/// Immutable source data crossing from the Editor owner into its Workspace
/// preview host. The rope snapshot is cheap to clone and remains revisioned.
#[derive(Clone, Debug)]
pub struct EditorBufferSnapshot {
    pub path: Option<PathBuf>,
    pub language: Language,
    pub snapshot: BufferSnapshot,
}

pub struct EditorView {
    doc: Document,
    theme: Entity<ThemeStore>,
    focus_handle: FocusHandle,
    /// Content-area bounds from the last paint (window-relative).
    bounds: Option<Bounds<Pixels>>,
    /// First visible buffer line.
    scroll_top: usize,
    /// Absolute display-row top when smooth scrolling crosses wrapped lines.
    scroll_visual_top: Option<usize>,
    /// Fractional vertical displacement within the first visible line.
    scroll_offset_y: f32,
    /// Remaining wheel motion for discrete mouse-wheel events.
    scroll_animation_remaining_y: f32,
    /// Timestamp of the last wheel-easing frame; `Some` while animating.
    scroll_animation_last_frame: Option<std::time::Instant>,
    /// Horizontal display-column offset for long unwrapped lines.
    scroll_left: usize,
    /// Editor-owned folded logical ranges, persisted through the editor session
    /// contract and embedded by Workspace in its outer session snapshot.
    folds: Vec<FoldRange>,
    /// Server fold ranges are refreshed for each document generation. Empty
    /// or unavailable results fall back to the local symbol ranges.
    server_fold_ranges: Vec<FoldRange>,
    selection_menu_anchor: Option<Point<Pixels>>,
    editor_controls_anchor: Option<Point<Pixels>>,
    diagnostics_menu_anchor: Option<Point<Pixels>>,
    line_ending_menu_anchor: Option<Point<Pixels>>,
    encoding_menu_anchor: Option<Point<Pixels>>,
    /// Source/Preview mode and preview entity of each view group, so panes
    /// onto one document choose their content form independently.
    group_previews: HashMap<labonair_editor::EditorGroupId, GroupPreview>,
    /// Bumped whenever the file is (re)loaded from disk; previews synced at an
    /// older epoch refresh.
    preview_epoch: u64,
    selection_drag: Option<EditorSelectionDrag>,
    text_drag: Option<EditorTextDrag>,
    outline_open: bool,
    breadcrumb_visible_override: Option<bool>,
    diagnostics_enabled_override: Option<bool>,
    inline_diagnostics_enabled_override: Option<bool>,
    line_numbers_enabled_override: Option<bool>,
    minimap_enabled_override: Option<bool>,
    semantic_tokens_enabled_override: Option<bool>,
    selections_menu_enabled_override: Option<bool>,
    modal_mode_override: Option<EditorModalMode>,
    /// The view groups onto this editor's one document. The Workspace shows
    /// each group in its own pane (ADR 0002); there is no editor-internal
    /// layout.
    editor_groups: labonair_editor::EditorGroups,
    /// Independent selection, fold, and viewport state for each group.
    editor_group_views: HashMap<labonair_editor::EditorGroupId, EditorViewSession>,
    /// Cached glyph metrics `(char_width, line_height)` in px.
    metrics: (f32, f32),
    /// Optional per-view font-size adjustment from modifier-wheel zoom.
    font_size_override: Option<u32>,
    font_zoom_remainder: f32,
    gutter_width: f32,
    /// Document-wide display coordinates are reused across paints until the
    /// buffer revision, display settings, or folds change.
    display_layout_cache: Option<DisplayLayoutCache>,
    /// Tree-sitter symbols are likewise stable for one buffer revision and
    /// language. The render path uses this for outline, folds, breadcrumbs,
    /// and sticky context instead of parsing the document repeatedly.
    symbol_cache: Option<SymbolCache>,
    scrollbar_occurrence_cache: Option<ScrollbarOccurrenceCache>,
    minimap_occurrence_cache: Option<MinimapOccurrenceCache>,
    selection_highlight_cache: Option<SelectionHighlightCache>,
    find: FindState,
    kill_ring: KillRing,
    pending_navigation: Option<Position>,
    pending_lsp_navigation: Option<LspPosition>,
    navigation_history: NavigationHistory,
    /// Tree-sitter syntax highlighter for the current document.
    syntax: SyntaxHighlighter,
    /// Vim keybinding state machine — `None` when Vim mode is off.
    vim: Option<Vim>,
    helix: Option<Helix>,
    /// Live editor settings mirror (font/indent/line-numbers), refreshed from
    /// the layered `SettingsStore`.
    prefs: EditorSettings,
    inlay_hints_enabled_override: Option<bool>,
    code_lens_enabled_override: Option<bool>,
    /// Editor-owned hover text and its window-relative pointer anchor. It is
    /// populated by diagnostics, inlay hints, or settings-schema descriptions.
    hover: Option<(Point<Pixels>, SharedString)>,
    error_lens_task: Option<Task<()>>,
    error_lens_revision: Option<Revision>,
    git: GitState,
    text_context_menu: Option<Point<Pixels>>,
    character_palette_open: bool,
    character_palette_group_open: Option<&'static str>,
    lsp: LanguageServices,
    go_to_line_requested: bool,
    go_to_line_input: Option<Entity<InputState>>,
    emmet_requested: bool,
    emmet_input: Option<Entity<InputState>>,
    emmet_range: Option<AnchorRange>,
    emmet_preview: Option<String>,
    emmet_error: Option<String>,
    cursor_blink_on: bool,
    editor_focused: bool,
    minimap_hovered: bool,
    /// Restored after the asynchronous file load has established a valid
    /// document length. Dropping it on a path mismatch is corruption-safe.
    pending_session: Option<EditorSessionSnapshot>,
    recovery_prompt: Option<labonair_editor::UnsavedBufferRecovery>,
    autosave: Option<Task<()>>,
    _blink: Task<()>,
}

/// The current editor-settings snapshot (all-defaults before the store exists).
fn current_prefs(cx: &App) -> EditorSettings {
    EditorSettings::try_get(cx).cloned().unwrap_or_else(|| {
        EditorSettings::from_settings(&labonair_settings::SettingsContent::default())
    })
}

fn vim_options(p: &EditorSettings) -> VimOptions {
    VimOptions {
        number: p.line_numbers(),
        relativenumber: p.relative_line_numbers(),
        hlsearch: p.vim_hlsearch(),
        incsearch: p.vim_incsearch(),
        smartcase: p.vim_smartcase(),
        expandtab: !p.indent_with_tabs(),
        tabstop: p.tab_size() as usize,
        shiftwidth: p.tab_size() as usize,
    }
}

impl EditorView {
    /// Publish the active modal state to GPUI's keymap context tree. User
    /// bindings can scope actions with predicates such as
    /// `Editor && editor_mode == helix && modal_mode == select`.
    fn keymap_context(&self) -> KeyContext {
        let mut context = KeyContext::default();
        context.add("Editor");
        if self.lsp.navigation_results.is_some() {
            context.add("NavigationResults");
        }
        if self.lsp.call_hierarchy_open {
            context.add("CallHierarchyPicker");
        }

        let (editor_mode, modal_mode) = if let Some(vim) = &self.vim {
            context.add("EditorVim");
            let modal_mode = match vim.mode() {
                VimMode::Normal => "normal",
                VimMode::Insert => "insert",
                VimMode::Replace => "replace",
                VimMode::Visual => "visual",
                VimMode::VisualLine => "visual_line",
                VimMode::Command => "command",
            };
            ("vim", modal_mode)
        } else if let Some(helix) = &self.helix {
            context.add("EditorHelix");
            let modal_mode = match helix.mode() {
                HelixMode::Select => "select",
                HelixMode::Insert => "insert",
            };
            ("helix", modal_mode)
        } else {
            ("normal", "normal")
        };
        context.set("editor_mode", editor_mode);
        context.set("modal_mode", modal_mode);
        if !self.lsp.completion_visible {
            if self.doc.has_next_snippet_tabstop() {
                context.add("EditorSnippetNext");
            }
            if self.doc.has_previous_snippet_tabstop() {
                context.add("EditorSnippetPrevious");
            }
        }
        context
    }

    /// Editor-owned editability state consumed by the Workspace tab menu.
    pub fn editability(&self) -> Option<EditorEditability> {
        self.doc.editability()
    }

    /// The preview this tab's file type has, if any.
    pub fn preview_kind(&self) -> Option<PreviewKind> {
        self.doc.path.as_deref().and_then(preview_mode::classify)
    }

    /// Execute a typed Editor command from the canonical command registry.
    /// Workspace supplies only the active view and never interprets the
    /// document or split-tree state itself.
    pub(crate) fn execute_command(
        &mut self,
        command: EditorCommand,
        cx: &mut Context<Self>,
    ) -> EditorCommandResult {
        match command {
            EditorCommand::Edit(intent) => {
                let revision_before = self.editor_revision();
                let dirty_before = self.doc.is_dirty();
                let selections_before = self.doc.selection_set();
                let result = self.doc.execute_edit(intent);
                self.finish_command(
                    revision_before,
                    dirty_before,
                    selections_before,
                    result.changed,
                    cx,
                );
                result
            }
        }
    }

    /// Return an immutable typed snapshot for the Workspace preview adapter.
    pub fn buffer_snapshot(&self) -> EditorBufferSnapshot {
        EditorBufferSnapshot {
            path: self.doc.path.clone(),
            language: self.doc.language,
            snapshot: self.doc.snapshot(),
        }
    }

    fn emit_buffer_changed(&self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::BufferChanged(self.buffer_snapshot()));
    }

    fn finish_command(
        &mut self,
        revision_before: Revision,
        dirty_before: bool,
        selections_before: labonair_editor::SelectionSet,
        changed: bool,
        cx: &mut Context<Self>,
    ) {
        let revision_changed = self.editor_revision() != revision_before;
        let selection_changed = self.doc.selection_set() != selections_before;
        if !(changed || revision_changed || selection_changed) {
            return;
        }
        self.cursor_blink_on = true;
        self.ensure_cursor_visible(cx);
        self.refresh_matches();
        cx.emit(EditorEvent::Changed);
        if revision_changed {
            self.emit_buffer_changed(cx);
        }
        if !dirty_before && self.doc.is_dirty() {
            cx.emit(EditorEvent::Edited);
        }
        if revision_changed {
            self.sync_language_service_document(cx);
            self.refresh_git(cx);
        }
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// Whether this tab's file is a settings.json the schema-hover helper
    /// applies to: the user file (`~/.config/labonair/config.json`)
    /// or a project file (`<root>/.labonair/settings.json`).
    fn is_settings_json(&self) -> bool {
        let Some(path) = &self.doc.path else {
            return false;
        };
        if *path == labonair_settings::user_settings_path() {
            return true;
        }
        path.file_name().and_then(|n| n.to_str()) == Some("settings.json")
            && path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                == Some(".labonair")
    }

    fn should_render_text_area(&self) -> bool {
        match self.doc.file_state() {
            FileState::Loading | FileState::Binary | FileState::TooLarge => false,
            FileState::Missing | FileState::Error(_) => self.doc.is_dirty(),
            _ => true,
        }
    }
}

impl EventEmitter<EditorEvent> for EditorView {}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn matching_bracket_pair(
    snapshot: &BufferSnapshot,
    cursor_offset: usize,
) -> Option<(usize, usize)> {
    for bracket_offset in [Some(cursor_offset), cursor_offset.checked_sub(1)]
        .into_iter()
        .flatten()
    {
        if let Some(mate_offset) = snapshot.matching_bracket(bracket_offset) {
            return Some((bracket_offset, mate_offset));
        }
    }
    None
}

fn effective_cursor_style(prefs: &EditorSettings, vim_mode: Option<VimMode>) -> EditorCursorStyle {
    let shape = match vim_mode {
        None => return prefs.cursor_style(),
        Some(VimMode::Normal | VimMode::Command) => prefs.vim_cursor_shape_normal(),
        Some(VimMode::Insert) => prefs.vim_cursor_shape_insert(),
        Some(VimMode::Replace) => prefs.vim_cursor_shape_replace(),
        Some(VimMode::Visual | VimMode::VisualLine) => prefs.vim_cursor_shape_visual(),
    };
    match shape {
        VimCursorShape::Inherit => prefs.cursor_style(),
        VimCursorShape::Block => EditorCursorStyle::Block,
        VimCursorShape::Underline => EditorCursorStyle::Underline,
        VimCursorShape::Bar => EditorCursorStyle::Bar,
    }
}

fn notify(cx: &mut App, title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    notification_center(cx).update(cx, |center, cx| {
        center.push(
            Notification::error(title.clone(), "The editor operation failed.")
                .source("editor")
                .details(body.clone())
                .dedupe_key(format!("editor:{title}:{body}"))
                .toast_for(std::time::Duration::from_secs(8)),
            cx,
        );
    });
}

fn notify_info(cx: &mut App, title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    notification_center(cx).update(cx, |center, cx| {
        center.push(
            Notification::info(title.clone(), body.clone())
                .source("editor")
                .details(body.clone())
                .dedupe_key(format!("editor:info:{title}:{body}")),
            cx,
        );
    });
}

#[cfg(test)]
mod tests;

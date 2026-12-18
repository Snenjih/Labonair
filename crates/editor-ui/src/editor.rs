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
    canvas, div, px, AnyElement, App, AppContext, Bounds, ClickEvent, ClipboardItem, Context,
    Entity, EventEmitter, FocusHandle, Focusable, HighlightStyle, InteractiveElement, IntoElement,
    KeyContext, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, Render, ScrollWheelEvent, SharedString,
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
    CallHierarchyItem, CancellationToken, CodeLens, DisplayConfig, DisplayMap, DisplayRowKind,
    DisplaySnapshot, Document, DocumentColor, DocumentColorValue, DocumentLink, DocumentVersion,
    Edit, EditorEditability, EditorSessionId, EditorSessionSnapshot, EditorViewSession, FoldRange,
    FoldingRange, GitBlameRequest, GitBlameSnapshot, GitDecorationProvider, GitDecorationRequest,
    GitDiscardPreview, GitEditorCommand, GitGutterError, GitGutterSnapshot, GitHunkAction,
    GitHunkActionKind, GitHunkStatus, Helix, HelixKey, HelixMode, HunkActionSink, InlayHint,
    InlayHintKind, KillRing, Language, LanguageId, LanguageServers, LanguageServiceCapabilities,
    LanguageServiceCommand, LanguageServiceEditRequest, LanguageServiceEditResponse,
    LanguageServiceRequest, LanguageServiceResponse, LanguageServiceResult, LanguageServiceRuntime,
    LanguageServiceRuntimeSnapshot, LanguageServiceRuntimeSource, LanguageServiceRuntimeStatus,
    LanguageServiceSnapshot, LanguageServiceState, LocalLanguageServiceRequest, LspPosition,
    LspRange, Match, NavigationHistory, NavigationLocation, NavigationTarget, Position,
    ProjectBufferCandidate, ProjectDiagnosticRegistry, ProjectReplacePlan, ProjectReplaceRequest,
    ProjectSearchHit, ProjectSearchQuery, ProjectSearchRequest, ProjectSearchResult,
    ProjectSearchSession, ProjectSearchSnapshot, Revision, SavePolicy, SearchError, SearchOptions,
    SearchQuery, Selection, SelectionSet, ServerLease, SnippetSession, SyntaxHighlighter,
    TextRange, Viewport, Vim, VimKey, VimMode, VimOptions, WhitespaceMode,
};
use labonair_editor::{build_breadcrumb_state, BreadcrumbState};

use crate::preview::PreviewView;
use crate::preview_mode::{self, PreviewKind, ViewMode};
use crate::syntax_theme::EditorPalette;
use labonair_activity_ui::{try_activity_center, ActivityDraft, ActivityKind};
use labonair_notifications::{notification_center, Notification};
use labonair_theme::{modal_scrim, FontRole, ThemeStore};
use labonair_ui_kit::{
    banner, button, button_disabled, context_menu, icon_button_builder, popover_menu, text_field,
    text_field_surface, text_input, ButtonSize, ButtonVariant, HeaderAction, HeaderContribution,
    IconButtonShape, IconName, InputEvent, InputState, ListItem, MenuItem, Palette, Severity,
    SubmenuHoverSource, TextFieldState, Tooltip,
};

mod chrome;
mod command_invocations;
mod display;
mod file_io;
mod find;
mod git;
mod groups;
mod input;
mod language_services;
mod language_views;
mod navigation;
mod prompts;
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
    /// Source (text) or Preview content form of this tab.
    view_mode: ViewMode,
    preview: Option<Entity<PreviewView>>,
    /// What the preview entity currently shows: path + buffer revision.
    preview_synced: Option<(PathBuf, Revision)>,
    /// The file was (re)loaded since the preview last synced.
    preview_disk_dirty: bool,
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

    pub fn new(theme: Entity<ThemeStore>, cx: &mut Context<Self>) -> Self {
        Self::new_with_language_services(theme, Arc::new(LanguageServiceRuntime::default()), cx)
    }

    pub fn new_with_language_services(
        theme: Entity<ThemeStore>,
        language_services: Arc<LanguageServiceRuntime>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_project_diagnostics(
            theme,
            language_services,
            ProjectDiagnosticRegistry::default(),
            cx,
        )
    }

    pub fn new_with_project_diagnostics(
        theme: Entity<ThemeStore>,
        language_services: Arc<LanguageServiceRuntime>,
        diagnostic_registry: ProjectDiagnosticRegistry,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<SettingsStore>(|this, cx| this.apply_prefs(cx))
            .detach();
        let prefs = current_prefs(cx);
        let vim = prefs.vim_mode().then(|| Vim::new(vim_options(&prefs)));
        let helix = (!prefs.vim_mode() && prefs.helix_mode()).then(Helix::new);
        language_services.set_presentation_policy(
            prefs.diagnostics(),
            prefs.completion(),
            prefs.hover(),
            prefs.semantic_tokens(),
        );
        let language_service_snapshot =
            language_services.snapshot(Language::PlainText, DocumentVersion::new(0), 0);

        cx.on_release(|this, _| this.close_language_service_document())
            .detach();

        // Drive the blinking caret. The interval/on-off preference is re-read
        // every tick so an `editorCursorBlink*` change takes effect on the
        // next toggle; the repaint is skipped unless this editor is focused,
        // so idle/background editors stay quiet.
        let blink = cx.spawn(async move |view, cx| loop {
            let (ms, blink_pref) = view
                .read_with(cx, |_, cx| current_prefs(cx))
                .map(|p| (p.cursor_blink_interval_ms(), p.cursor_blink()))
                .unwrap_or((530, true));
            cx.background_executor()
                .timer(std::time::Duration::from_millis(ms))
                .await;
            if view
                .update(cx, |this, cx| {
                    this.cursor_blink_on = !this.cursor_blink_on;
                    if blink_pref && this.editor_focused {
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        });
        Self {
            doc: Document::empty(),
            theme,
            focus_handle: cx.focus_handle(),
            bounds: None,
            scroll_top: 0,
            scroll_visual_top: None,
            scroll_offset_y: 0.0,
            scroll_animation_remaining_y: 0.0,
            scroll_animation_last_frame: None,
            scroll_left: 0,
            folds: Vec::new(),
            server_fold_ranges: Vec::new(),
            selection_menu_anchor: None,
            editor_controls_anchor: None,
            diagnostics_menu_anchor: None,
            line_ending_menu_anchor: None,
            encoding_menu_anchor: None,
            view_mode: ViewMode::Source,
            preview: None,
            preview_synced: None,
            preview_disk_dirty: false,
            selection_drag: None,
            text_drag: None,
            outline_open: false,
            breadcrumb_visible_override: None,
            diagnostics_enabled_override: None,
            inline_diagnostics_enabled_override: None,
            line_numbers_enabled_override: None,
            minimap_enabled_override: None,
            semantic_tokens_enabled_override: None,
            selections_menu_enabled_override: None,
            modal_mode_override: None,
            editor_groups: labonair_editor::EditorGroups::default(),
            editor_group_views: HashMap::new(),
            metrics: (8.0, 18.0),
            font_size_override: None,
            font_zoom_remainder: 0.0,
            gutter_width: 48.0,
            display_layout_cache: None,
            symbol_cache: None,
            scrollbar_occurrence_cache: None,
            minimap_occurrence_cache: None,
            selection_highlight_cache: None,
            find: FindState {
                search: None,
                buffer_search_open: false,
                buffer_search_input: None,
                project_search: ProjectSearchSession::default(),
            },
            kill_ring: KillRing::default(),
            pending_navigation: None,
            pending_lsp_navigation: None,
            navigation_history: NavigationHistory::default(),
            syntax: SyntaxHighlighter::new(Language::PlainText),
            vim,
            helix,
            prefs,
            inlay_hints_enabled_override: None,
            code_lens_enabled_override: None,
            hover: None,
            error_lens_task: None,
            error_lens_revision: None,
            git: GitState {
                gutter: GitGutterSnapshot::unavailable("", Revision::default()),
                provider: None,
                action_sink: None,
                session_id: None,
                refresh_generation: 0,
                blame: None,
                blame_request: None,
                blame_generation: 0,
                blame_task: None,
                blame_enabled_override: None,
                context_menu: None,
                discard_confirmation: None,
            },
            text_context_menu: None,
            character_palette_open: false,
            character_palette_group_open: None,
            lsp: LanguageServices {
                runtime: language_services.clone(),
                base_runtime: language_services,
                servers: None,
                server_target: None,
                lease: None,
                server_events: None,
                open_language: LanguageId::new(Language::PlainText),
                diagnostic_registry,
                call_hierarchy_navigator: None,
                document_link_navigator: None,
                snapshot: language_service_snapshot,
                state: LanguageServiceState::new(DocumentVersion::new(0)),
                uri: None,
                generation: 0,
                open: false,
                diagnostic_index: 0,
                diagnostics_revision: None,
                completion_visible: false,
                completion_request: None,
                completion_selected: 0,
                completion_request_serial: None,
                completion_position: None,
                hover_request: None,
                hover_position: None,
                inlay_hints_request: None,
                inlay_hints_request_serial: None,
                inlay_hints_request_range: None,
                code_lenses: Vec::new(),
                code_lens_request_serial: None,
                document_links: Vec::new(),
                document_link_request_serial: None,
                signature_help_state: SignatureHelpUiState::Hidden,
                signature_help_request_serial: None,
                signature_help_position: None,
                navigation_request_serial: None,
                navigation_position: None,
                navigation_results: None,
                navigation_results_title: String::new(),
                navigation_results_selected: 0,
                navigation_result_direct: true,
                project_diagnostics: None,
                project_diagnostics_show_warnings: true,
                workspace_symbols_request_serial: None,
                folding_ranges_request_serial: None,
                request_serial: 0,
                code_actions: None,
                call_hierarchy_root: None,
                call_hierarchy_calls: Vec::new(),
                call_hierarchy_direction: CallHierarchyDirection::Incoming,
                call_hierarchy_open: false,
                call_hierarchy_loading: false,
                call_hierarchy_request_serial: None,
                rename_requested: false,
                rename_input: None,
                workspace_symbol_requested: false,
                workspace_symbol_input: None,
                format_on_save_in_flight: false,
                synced_server_status: None,
                save_intent_after_format: None,
            },
            go_to_line_requested: false,
            go_to_line_input: None,
            emmet_requested: false,
            emmet_input: None,
            emmet_range: None,
            emmet_preview: None,
            emmet_error: None,
            cursor_blink_on: true,
            editor_focused: false,
            minimap_hovered: false,
            pending_session: None,
            recovery_prompt: None,
            autosave: None,
            _blink: blink,
        }
    }

    /// Editor-owned editability state consumed by the Workspace tab menu.
    pub fn editability(&self) -> Option<EditorEditability> {
        self.doc.editability()
    }

    /// The preview this tab's file type has, if any.
    pub fn preview_kind(&self) -> Option<PreviewKind> {
        self.doc.path.as_deref().and_then(preview_mode::classify)
    }

    pub fn view_mode(&self) -> ViewMode {
        self.view_mode
    }

    /// Whether the Preview content form is what this tab currently shows.
    fn preview_active(&self) -> bool {
        self.view_mode == ViewMode::Preview && self.preview_kind().is_some()
    }

    /// Switch between Source and Preview. Types without a preview, and
    /// binary types without a text form, keep their only mode.
    pub fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        let Some(kind) = self.preview_kind() else {
            notify_info(cx, "Preview", "This file type has no preview.");
            return;
        };
        let mode = if kind.has_source_form() {
            mode
        } else {
            ViewMode::Preview
        };
        if self.view_mode != mode {
            self.view_mode = mode;
            self.preview_synced = None;
            cx.notify();
        }
    }

    /// Image-viewer command (zoom in/out/fit/100%) for the active preview.
    pub fn perform_preview_image_action(
        &mut self,
        action: crate::preview::PreviewImageAction,
        viewport_width: f32,
        viewport_height: f32,
        cx: &mut Context<Self>,
    ) {
        if !self.preview_active() {
            return;
        }
        if let Some(preview) = self.preview.clone() {
            preview.update(cx, |p, cx| {
                p.perform_image_action(action, viewport_width, viewport_height, cx)
            });
        }
    }

    /// Bring the preview entity in line with the file / buffer revision.
    /// Called from render while Preview mode is active; cheap when in sync.
    fn sync_preview(&mut self, cx: &mut Context<Self>) -> Option<Entity<PreviewView>> {
        let path = self.doc.path.clone()?;
        let kind = preview_mode::classify(&path)?;
        let view = match &self.preview {
            Some(view) => view.clone(),
            None => {
                let theme = self.theme.clone();
                let view = cx.new(|cx| PreviewView::new(theme, cx).embedded());
                self.preview = Some(view.clone());
                view
            }
        };
        if kind.follows_buffer() && matches!(self.doc.file_state(), FileState::Loading) {
            return Some(view);
        }
        let revision = self.editor_revision();
        let up_to_date = self
            .preview_synced
            .as_ref()
            .is_some_and(|(p, r)| *p == path && (!kind.follows_buffer() || *r == revision));
        if up_to_date && !self.preview_disk_dirty {
            return Some(view);
        }
        let same_path = self
            .preview_synced
            .as_ref()
            .is_some_and(|(p, _)| *p == path);
        let snapshot = self.doc.snapshot();
        let language = self.doc.language;
        view.update(cx, |preview, cx| match kind {
            PreviewKind::Markdown => {
                preview.set_editor_source(Some(path.clone()), language, snapshot, cx)
            }
            PreviewKind::Svg => preview.set_editor_svg_source(Some(path.clone()), snapshot, cx),
            PreviewKind::Tabular => {
                preview.set_editor_tabular_source(Some(path.clone()), snapshot, cx)
            }
            PreviewKind::Image | PreviewKind::Pdf | PreviewKind::External => {
                if same_path {
                    preview.reload(cx);
                } else {
                    preview.set_url(path.to_string_lossy().into_owned(), cx);
                }
            }
        });
        self.preview_synced = Some((path, revision));
        self.preview_disk_dirty = false;
        Some(view)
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

    /// Dispatch a command registered by the Editor capability.
    ///
    /// Workspace resolves the active view and forwards the stable command ID;
    /// route selection and the associated edit, split, language, or Git
    /// behavior stay inside the Editor owner.
    pub fn dispatch_registered_command(&mut self, id: CommandId, cx: &mut Context<Self>) -> bool {
        let Some(route) = route_for_command(id) else {
            return false;
        };
        match route {
            EditorCommandRoute::Edit(intent) => {
                let intent = match (id, intent) {
                    (labonair_editor::command_ids::INDENT, EditIntent::Indent { .. }) => {
                        EditIntent::Indent {
                            unit: self.indent_unit(),
                        }
                    }
                    (labonair_editor::command_ids::OUTDENT, EditIntent::Outdent { .. }) => {
                        EditIntent::Outdent {
                            unit: self.indent_unit(),
                        }
                    }
                    (_, intent) => intent,
                };
                let _ = self.execute_command(EditorCommand::Edit(intent), cx);
            }
            EditorCommandRoute::Language(command) => {
                self.execute_language_command(command, cx);
            }
            EditorCommandRoute::Git(command) => self.execute_git_command(command, cx),
            EditorCommandRoute::Ui(EditorUiCommand::GoToLinePrompt) => {
                self.go_to_line_requested = true;
                cx.notify();
            }
            EditorCommandRoute::Ui(EditorUiCommand::GoToWorkspaceSymbol) => {
                self.lsp.workspace_symbol_requested = true;
                self.lsp.workspace_symbol_input = None;
                self.lsp.workspace_symbols_request_serial = None;
                self.lsp.navigation_results = None;
                self.lsp.project_diagnostics = None;
                cx.notify();
            }
            EditorCommandRoute::Ui(EditorUiCommand::ExpandEmmetAbbreviation) => {
                self.emmet_requested = true;
                self.emmet_input = None;
                self.emmet_range = None;
                self.emmet_preview = None;
                self.emmet_error = None;
                cx.notify();
            }
            EditorCommandRoute::Ui(EditorUiCommand::GoBack) => self.navigate_history_back(cx),
            EditorCommandRoute::Ui(EditorUiCommand::GoForward) => self.navigate_history_forward(cx),
            EditorCommandRoute::Ui(EditorUiCommand::ToggleSearchSelection) => {
                self.toggle_search_selection_scope(cx);
            }
            EditorCommandRoute::Ui(EditorUiCommand::ToggleReadOnly) => {
                if self.doc.toggle_temporary_read_only() {
                    cx.emit(EditorEvent::Changed);
                    cx.notify();
                }
            }
            EditorCommandRoute::Ui(EditorUiCommand::NextSnippetTabstop) => {
                if !self.doc.next_snippet_tabstop() {
                    return false;
                }
                self.ensure_cursor_visible(cx);
                cx.notify();
            }
            EditorCommandRoute::Ui(EditorUiCommand::PreviousSnippetTabstop) => {
                if !self.doc.previous_snippet_tabstop() {
                    return false;
                }
                self.ensure_cursor_visible(cx);
                cx.notify();
            }
            EditorCommandRoute::Ui(EditorUiCommand::TogglePreview) => {
                let next = match self.view_mode {
                    ViewMode::Source => ViewMode::Preview,
                    ViewMode::Preview => ViewMode::Source,
                };
                self.set_view_mode(next, cx);
            }
            EditorCommandRoute::Ui(EditorUiCommand::ToggleBreadcrumb) => {
                self.breadcrumb_visible_override = Some(!self.breadcrumbs_visible());
                cx.notify();
            }
            EditorCommandRoute::Ui(EditorUiCommand::ToggleInlayHints) => {
                self.toggle_inlay_hints(cx);
            }
            EditorCommandRoute::Ui(EditorUiCommand::Rewrap) => {
                let columns = self.content_width_columns();
                let columns = if columns <= 1 { 80 } else { columns };
                let _ =
                    self.execute_command(EditorCommand::Edit(EditIntent::Rewrap { columns }), cx);
            }
            EditorCommandRoute::Ui(EditorUiCommand::KillRingCut) => self.kill_ring_cut(cx),
            EditorCommandRoute::Ui(EditorUiCommand::KillRingYank) => self.kill_ring_yank(cx),
            EditorCommandRoute::Ui(EditorUiCommand::ShowCharacterPalette) => {
                self.character_palette_open = true;
                self.character_palette_group_open = None;
                cx.notify();
            }
            EditorCommandRoute::Ui(
                command @ (EditorUiCommand::Fold
                | EditorUiCommand::FoldAll
                | EditorUiCommand::FoldAtLevel(_)
                | EditorUiCommand::FoldRecursive
                | EditorUiCommand::UnfoldAll
                | EditorUiCommand::UnfoldLines
                | EditorUiCommand::UnfoldRecursive),
            ) => self.execute_fold_command(command, cx),
        }
        true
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

    fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Document)) {
        self.cursor_blink_on = true;
        let revision_before = self.editor_revision();
        let dirty_before = self.doc.is_dirty();
        f(&mut self.doc);
        self.ensure_cursor_visible(cx);
        self.refresh_matches();
        cx.emit(EditorEvent::Changed);
        if !dirty_before && self.doc.is_dirty() {
            cx.emit(EditorEvent::Edited);
        }
        if self.editor_revision() != revision_before {
            self.emit_buffer_changed(cx);
            self.sync_language_service_document(cx);
            self.refresh_git(cx);
            if let Some(trigger) = self.signature_help_trigger() {
                self.request_signature_help(Some(trigger), cx);
            }
        }
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// Debounce autosave by replacing the previous delayed task. The task
    /// re-reads the setting and dirty state at execution time, so changing a
    /// setting or resolving a conflict cancels the pending write safely.
    fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.auto_save() || !self.doc.is_dirty() || self.doc.path.is_none() {
            self.autosave = None;
            return;
        }
        let delay = self.prefs.auto_save_delay_ms();
        self.autosave = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(delay))
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.prefs.auto_save() && this.doc.is_dirty() {
                    this.save(cx);
                }
            });
        }));
    }

    fn navigate(&mut self, motion: Motion, extend: bool, cx: &mut Context<Self>) {
        self.cursor_blink_on = true;
        self.execute_command(EditorCommand::Edit(EditIntent::Move { motion, extend }), cx);
        self.dismiss_language_popovers();
    }

    /// The current selection text, if any (for "Ask AI about Selection").
    pub fn selected_text(&self) -> Option<String> {
        self.doc.selected_text().filter(|s| !s.is_empty())
    }

    /// Byte range of the current primary selection for buffer-search scope.
    pub fn search_selection_range(&self) -> Option<TextRange> {
        let (start, end) = self.doc.selection()?;
        let snapshot = self.doc.snapshot();
        let range = TextRange::new(
            snapshot.position_to_byte(start),
            snapshot.position_to_byte(end),
        );
        (!range.is_empty()).then_some(range)
    }

    /// Toggle selection-limited matching for the active buffer-search query.
    pub fn toggle_search_selection_scope(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(search) = &self.find.search else {
            return false;
        };
        let selection_range = if search.query.selection_range.is_some() {
            None
        } else {
            let Some(selection_range) = search.selection_seed else {
                return false;
            };
            Some(selection_range)
        };
        let query = search.query.clone().with_selection_range(selection_range);
        let _ = self.search_set(query, cx);
        true
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.clipboard_selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.clipboard_selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.execute_command(EditorCommand::Edit(EditIntent::DeleteSelections), cx);
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
            if !text.is_empty() {
                self.paste_text(&text, cx);
            }
        }
    }

    fn kill_ring_cut(&mut self, cx: &mut Context<Self>) {
        if !self.doc.can_edit() {
            return;
        }
        let snapshot = self.doc.snapshot();
        let text = self
            .doc
            .kill_to_line_end_ranges()
            .into_iter()
            .map(|range| snapshot.text_range(range))
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            return;
        }
        self.kill_ring.push(text);
        self.execute_command(EditorCommand::Edit(EditIntent::KillToLineEnd), cx);
    }

    fn kill_ring_yank(&mut self, cx: &mut Context<Self>) {
        if !self.doc.can_edit() {
            return;
        }
        let Some(text) = self.kill_ring.yank() else {
            return;
        };
        let replacements = vec![text; self.doc.selection_set().len()];
        self.execute_command(
            EditorCommand::Edit(EditIntent::InsertMany(replacements)),
            cx,
        );
    }

    fn clipboard_selection_text(&self) -> Option<String> {
        let snapshot = self.doc.snapshot();
        let selected = self
            .doc
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .filter(|range| !range.is_empty())
            .map(|range| snapshot.text_range(range))
            .collect::<Vec<_>>();
        (!selected.is_empty()).then(|| selected.join("\n"))
    }

    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let selection_count = self.doc.selection_set().len();
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let lines = normalized
            .split('\n')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let replacements = if selection_count > 1 && lines.len() == selection_count {
            lines
        } else {
            vec![normalized; selection_count]
        };
        self.execute_command(
            EditorCommand::Edit(EditIntent::InsertMany(replacements)),
            cx,
        );
    }

    fn should_render_text_area(&self) -> bool {
        match self.doc.file_state() {
            FileState::Loading | FileState::Binary | FileState::TooLarge => false,
            FileState::Missing | FileState::Error(_) => self.doc.is_dirty(),
            _ => true,
        }
    }

    /// Paint a non-focused view group as a read-only mirror of the shared
    /// document, for a Workspace pane whose group is not the interactive one.
    /// It shows the group's own scroll position (wheel scrolls it) and the
    /// same revision as the live text area, without syntax colours. Pressing
    /// it focuses the group; the Workspace then swaps which pane hosts the
    /// interactive text area.
    pub fn mirror_element(
        &mut self,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.read(cx);
        let palette = Palette::from_theme(theme);
        let bg = theme.background();
        let font = theme.buffer_font();
        let font_px = self.effective_font_size(cx) as f32;
        let line_h = theme.line_height_px(FontRole::Editor, font_px);
        let snapshot = self.doc.snapshot();
        let line_count = snapshot.line_count();
        let first_line = self
            .editor_group_views
            .get(&group)
            .map_or(0, |view| view.scroll_top)
            .min(line_count.saturating_sub(1));
        let gutter_digits = line_count.to_string().len().max(3);
        let display = self.display_snapshot(&snapshot);
        let rows = display
            .rows
            .iter()
            .filter(|row| row.logical_line() >= first_line)
            .take(200)
            .map(|row| {
                div()
                    .h(px(line_h))
                    .flex()
                    .items_center()
                    .text_size(px(font_px))
                    .font(font.clone())
                    .text_color(palette.fg)
                    .child(
                        div()
                            .w(px(gutter_digits as f32 * font_px * 0.62 + 12.0))
                            .flex_shrink_0()
                            .text_color(palette.muted)
                            .child(SharedString::from(format!("{}", row.logical_line() + 1))),
                    )
                    .child(SharedString::from(row.text(&snapshot)))
            });
        let body = div()
            .id(("editor-mirror", group.value()))
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(bg)
            .children(rows)
            .on_scroll_wheel(
                cx.listener(move |this, ev: &gpui::ScrollWheelEvent, _window, cx| {
                    let delta = ev.delta.pixel_delta(px(line_h));
                    let lines = (f32::from(delta.y) / line_h).round() as isize;
                    if lines == 0 {
                        return;
                    }
                    let max = this.doc.snapshot().line_count().saturating_sub(1);
                    if let Some(view) = this.editor_group_views.get_mut(&group) {
                        view.scroll_top = view.scroll_top.saturating_add_signed(-lines).min(max);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                    if this.focus_editor_group(group) {
                        cx.emit(EditorEvent::GroupFocused(group));
                        cx.emit(EditorEvent::Changed);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .into_any_element()
    }

    fn symbols_for_snapshot(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
    ) -> Arc<[labonair_editor::DocumentSymbol]> {
        Arc::clone(&self.symbol_cache_for(snapshot).symbols)
    }

    fn symbol_cache_for(&mut self, snapshot: &labonair_editor::BufferSnapshot) -> &SymbolCache {
        let language = self.doc.language;
        let cached = self
            .symbol_cache
            .take()
            .filter(|cache| cache.revision == snapshot.revision() && cache.language == language);
        let cache = cached.unwrap_or_else(|| {
            let syntax = document_syntax(language, snapshot);
            SymbolCache {
                revision: snapshot.revision(),
                language,
                symbols: Arc::from(syntax.symbols),
                folding_ranges: Arc::from(syntax.folding_ranges),
            }
        });
        self.symbol_cache.insert(cache)
    }

    fn syntax_folding_ranges_for_snapshot(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
    ) -> Arc<[FoldRange]> {
        Arc::clone(&self.symbol_cache_for(snapshot).folding_ranges)
    }

    fn sticky_context_label(&self, symbols: &[labonair_editor::DocumentSymbol]) -> Option<String> {
        if !self.prefs.sticky_context() {
            return None;
        }
        symbols
            .iter()
            .filter(|symbol| symbol.line <= self.doc.cursor.line)
            .max_by_key(|symbol| symbol.line)
            .map(|symbol| format!("{}  ·  line {}", symbol.name, symbol.line + 1))
    }
}

impl EventEmitter<EditorEvent> for EditorView {}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.lsp.synced_server_status != Some(self.lsp.snapshot.status) {
            let weak = cx.weak_entity();
            cx.defer(move |cx| {
                weak.update(cx, |this, cx| this.sync_language_server_activity(cx))
                    .ok();
            });
        }
        self.ensure_rename_input(window, cx);
        self.ensure_go_to_line_input(window, cx);
        self.ensure_workspace_symbol_input(window, cx);
        self.ensure_emmet_input(window, cx);
        let theme = self.theme.read(cx);
        let colors = theme.theme().editor_surface();
        let bg = theme.editor_background();
        let fg = colors.foreground;
        let muted = theme.muted_foreground();
        let accent = theme.accent();
        let selection_bg = theme.theme().interaction.selection;
        let gutter_bg = colors.gutter_background;
        let font = theme.buffer_font();
        let font_px = self.effective_font_size(cx) as f32;
        let line_h = theme.line_height_px(FontRole::Editor, font_px);

        let font_id = cx.text_system().resolve_font(&font);
        let char_w = cx
            .text_system()
            .ch_advance(font_id, px(font_px))
            .map(f32::from)
            .unwrap_or(font_px * 0.6)
            .max(1.0);
        self.metrics = (char_w, line_h);

        let snapshot = self.doc.snapshot();
        self.lsp.snapshot = self.lsp.runtime.snapshot(
            self.doc.language,
            DocumentVersion::from_revision(snapshot.revision()),
            self.lsp.generation,
        );
        let line_count = snapshot.line_count();
        let digits = line_count.to_string().len().max(3);
        self.gutter_width = digits as f32 * char_w + 16.0;
        self.clamp_scroll();

        let display = self.display_snapshot(&snapshot);
        let wrapping = self.display_config().wrap_columns.is_some();
        let first_visual = display.rows.first().map(|row| row.visual_row).unwrap_or(0);
        let scroll_offset_y = self.scroll_offset_y;
        let content_w = (display.viewport.width_columns as f32 * char_w).max(char_w);
        let display_rows = display.rows.clone();
        let visible_lines = display_rows
            .iter()
            .map(|row| row.logical_line())
            .collect::<Vec<_>>();
        let visible_start_line = visible_lines.iter().copied().min().unwrap_or(0);
        let visible_end_line = visible_lines.iter().copied().max().unwrap_or(0);
        let git_decorations =
            if self.prefs.git_gutter() && self.git_snapshot_is_current(&self.git.gutter) {
                self.git.gutter.display_decorations(&snapshot, &display)
            } else {
                Default::default()
            };
        let git_inline_decorations =
            git_inline_decorations_for_view(&self.prefs, &self.git.gutter, &snapshot, &display);
        let service_state = self.lsp.state.snapshot();
        let visible_diagnostics = service_state
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                scrollbar_shows_diagnostic(
                    diagnostic.severity,
                    self.prefs.diagnostics_max_severity(),
                )
            })
            .cloned()
            .collect::<Vec<_>>();
        let diagnostic_decorations = if self.diagnostics_enabled() {
            display.diagnostic_decorations(&snapshot, &visible_diagnostics)
        } else {
            Vec::new()
        };
        let semantic_decorations = if self.semantic_tokens_enabled() {
            display.semantic_token_decorations(&snapshot, &service_state.semantic_tokens)
        } else {
            Vec::new()
        };
        let document_color_decorations = if self.prefs.lsp_document_colors()
            != EditorDocumentColorMode::Off
            && service_state.version == DocumentVersion::from_revision(snapshot.revision())
        {
            display.document_color_decorations(&snapshot, &service_state.document_colors)
        } else {
            Vec::new()
        };

        let sel = self.doc.selection();
        let selections = self.doc.selection_set();
        let cursor = self.doc.cursor;
        let bracket_pair_positions = if self.prefs.bracket_matching() {
            matching_bracket_pair(&snapshot, snapshot.position_to_byte(cursor)).map(
                |(first, second)| {
                    [
                        snapshot.byte_to_position(first),
                        snapshot.byte_to_position(second),
                    ]
                },
            )
        } else {
            None
        };
        let gutter_width = self.gutter_width;

        // Syntax highlighting: parse once per revision, keep only the
        // spans covering the visible line range, and repaint with the palette
        // resolved from the active app theme.
        let palette = EditorPalette::resolve(theme.editor_theme(), theme);
        let ui_palette = Palette::from_theme(theme);
        let rename_input = self.lsp.rename_input.clone();
        let go_to_line_input = self.go_to_line_input.clone();
        let workspace_symbol_input = self.lsp.workspace_symbol_input.clone();
        let emmet_input = self.emmet_input.clone();
        let symbols = self.symbols_for_snapshot(&snapshot);
        let syntax_ranges = self.syntax_folding_ranges_for_snapshot(&snapshot);
        let fold_candidates = fold_candidates(
            &self.server_fold_ranges,
            &symbols,
            &syntax_ranges,
            &snapshot,
        );
        let sticky_context = self.sticky_context_label(&symbols);
        let sticky_height = if sticky_context.is_some() { 24.0 } else { 0.0 };
        let ruler_columns = self
            .prefs
            .rulers()
            .split([',', ' ', ';'])
            .filter_map(|value| value.trim().parse::<usize>().ok())
            .filter(|column| *column > 0)
            .collect::<Vec<_>>();
        let visible_start = snapshot.line_start_byte(visible_start_line);
        let visible_end = snapshot
            .line_end_byte(visible_end_line)
            .saturating_add(1)
            .min(snapshot.byte_len());
        self.syntax.update(&snapshot, visible_start..visible_end);
        let selection_highlights = if self.prefs.selection_highlight() {
            self.doc
                .selected_text()
                .map(|text| self.selection_highlights(&snapshot, &text))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let rounded_selection = self.prefs.rounded_selection();

        // Gutter rows. Line-number visibility follows the editor preferences
        //; Vim's `:set number` overrides them while Vim mode is on.
        let gutter = display_rows.iter().map(|display_row| {
            let line = display_row.logical_line();
            let on_cursor = line == cursor.line;
            let git_marker = git_decorations
                .iter()
                .find(|decoration| decoration.visual_row == display_row.visual_row);
            let continuation = display_row.continuation;
            let label = if continuation {
                String::new()
            } else if let Some(number) = display_row.relative_line_number {
                number.to_string()
            } else {
                display_row
                    .line_number
                    .map_or_else(String::new, |n| n.to_string())
            };
            let row_top = (display_row.visual_row.saturating_sub(first_visual) as f32) * line_h
                - scroll_offset_y;
            let mut row = div()
                .absolute()
                .top(px(row_top))
                .left_0()
                .w(px(gutter_width))
                .h(px(line_h))
                .flex()
                .items_center()
                .justify_end()
                .pr(px(8.0))
                .text_size(px(font_px))
                .font(font.clone())
                .text_color(if on_cursor {
                    colors.active_line_number
                } else {
                    colors.line_number
                })
                .child(SharedString::from(
                    if matches!(display_row.kind, DisplayRowKind::FoldPlaceholder { .. }) {
                        format!("› {label}")
                    } else {
                        label
                    },
                ));
            if !continuation {
                if let Some(marker) = fold_marker_for_line(&fold_candidates, &self.folds, line) {
                    let fold_view = cx.entity();
                    let fold_icon = if marker.folded {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    };
                    let fold_tooltip = if marker.folded {
                        "Expand folded region"
                    } else {
                        "Fold region"
                    };
                    row = row.child(
                        button(
                            ("editor-fold-marker", line),
                            ui_palette,
                            ButtonVariant::Subtle,
                            ButtonSize::IconXs,
                        )
                        .tab_index(0)
                        .tooltip(move |window, cx| Tooltip::new(fold_tooltip).build(window, cx))
                        .child(fold_icon.svg(ui_palette.muted).size(px(14.0)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_, _: &MouseDownEvent, _window, cx| cx.stop_propagation()),
                        )
                        .on_click(move |_, _, cx| {
                            fold_view.update(cx, |this, cx| {
                                this.toggle_fold_range(marker.range, cx);
                            });
                        }),
                    );
                }
            }
            if let Some(decoration) = git_marker {
                let marker_color = match decoration.status {
                    GitHunkStatus::Added | GitHunkStatus::Untracked => accent,
                    GitHunkStatus::Modified => accent.opacity(0.75),
                    GitHunkStatus::Deleted => accent.opacity(0.45),
                };
                row = row.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(3.0))
                        .h(px(line_h))
                        .bg(marker_color),
                );
                let hunk_id = decoration.hunk_id.clone();
                let revision = snapshot.revision();
                row = row.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                        this.git.context_menu = Some((ev.position, hunk_id.clone(), revision));
                        this.git.discard_confirmation = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            }
            row
        });

        // Text + selection rows.
        let diagnostics_enabled = self.diagnostics_enabled();
        let inline_diagnostics_enabled = self.inline_diagnostics_enabled();
        let code_lens_enabled = self.code_lens_enabled();
        let text_rows = display_rows.iter().map(|display_row| {
            let line = display_row.logical_line();
            let row_top = (display_row.visual_row.saturating_sub(first_visual) as f32) * line_h
                - scroll_offset_y;
            let projection = display_row.text_projection(&snapshot);
            let source_content = display_row.text(&snapshot);
            let mut row = div()
                .absolute()
                .top(px(row_top))
                .left(px(0.0))
                .h(px(line_h))
                .flex()
                .items_start()
                .text_size(px(font_px))
                .line_height(px(line_h))
                .font(font.clone())
                .text_color(fg);
            #[cfg(test)]
            if display_row.visual_row == first_visual {
                row = row.debug_selector(|| "editor-first-text-row".to_string());
            }
            row = if wrapping {
                row.w(px(content_w))
            } else {
                row.items_center().whitespace_nowrap()
            };
            row = row.on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                    this.text_context_menu = Some(ev.position);
                    this.git.context_menu = None;
                    this.git.discard_confirmation = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            );

            // Selection and search highlights are painted in display columns,
            // so wrapped rows and horizontal scrolling share one coordinate system.
            if let DisplayRowKind::Text {
                start_column,
                end_column,
                ..
            } = display_row.kind
            {
                let first_visible_column = start_column.saturating_add(display.viewport.left_column);
                if self.prefs.inlay_show_background() {
                    for hint in &display_row.inline_hints {
                        let hint_width = hint.label.chars().count()
                            + usize::from(hint.padding_left)
                            + usize::from(hint.padding_right);
                        let hint_column = hint
                            .display_column
                            .saturating_sub(display.viewport.left_column);
                        row = row.child(
                            div()
                                .absolute()
                                .left(px(hint_column as f32 * char_w))
                                .top(px(2.0))
                                .w(px((hint_width as f32 * char_w).max(2.0)))
                                .h(px((line_h - 4.0).max(1.0)))
                                .rounded(px(2.0))
                                .bg(accent.opacity(0.1)),
                        );
                    }
                }
                for column in display_row
                    .indent_guides
                    .iter()
                    .copied()
                    .filter(|column| *column >= first_visible_column)
                {
                    row = row.child(
                        div()
                            .absolute()
                            .left(px(
                                column.saturating_sub(first_visible_column) as f32 * char_w,
                            ))
                            .top_0()
                            .w(px(1.0))
                            .h(px(line_h))
                            .bg(colors.indent_guide),
                    );
                }
                for matched in &selection_highlights {
                    if line < matched.start.line || line > matched.end.line {
                        continue;
                    }
                    let match_start = if line == matched.start.line {
                        matched.start.column
                    } else {
                        0
                    };
                    let match_end = if line == matched.end.line {
                        matched.end.column
                    } else {
                        snapshot.line_len(line)
                    };
                    let lo = match_start.max(start_column);
                    let hi = match_end.min(end_column);
                    if hi > lo {
                        let display_start = display_row
                            .display_column_for_source_position(Position::new(line, lo))
                            .unwrap_or_else(|| lo.saturating_sub(start_column))
                            .saturating_sub(display.viewport.left_column);
                        let display_end = display_row
                            .display_column_for_source_position(Position::new(line, hi))
                            .unwrap_or_else(|| hi.saturating_sub(start_column))
                            .saturating_sub(display.viewport.left_column);
                        row = row.child(
                            div()
                                .absolute()
                                .left(px(display_start as f32 * char_w))
                                .top_0()
                                .w(px(
                                    ((display_end.saturating_sub(display_start)) as f32 * char_w)
                                        .max(2.0),
                                ))
                                .h(px(line_h))
                                .bg(colors.selection_match),
                        );
                    }
                }
                if let Some(selection) = sel {
                    if let Some((start, end)) =
                        selection_columns_on_line(selection, line, snapshot.line_len(line))
                    {
                    let lo = start.max(start_column);
                    let hi = end.min(end_column);
                    if hi > lo {
                        let display_start = display_row
                            .display_column_for_source_position(Position::new(line, lo))
                            .unwrap_or_else(|| lo.saturating_sub(start_column))
                            .saturating_sub(display.viewport.left_column);
                        let display_end = display_row
                            .display_column_for_source_position(Position::new(line, hi))
                            .unwrap_or_else(|| hi.saturating_sub(start_column))
                            .saturating_sub(display.viewport.left_column);
                        let selection = div()
                            .absolute()
                            .left(px(display_start as f32 * char_w))
                            .top_0()
                            .w(px(
                                ((display_end.saturating_sub(display_start)) as f32 * char_w)
                                    .max(2.0),
                            ))
                            .h(px(line_h));
                        let selection = if rounded_selection {
                            selection.rounded(px(2.0))
                        } else {
                            selection
                        };
                        row = row.child(selection.bg(selection_bg));
                    }
                    }
                }
                if let Some(search) = &self.find.search {
                    for matched in &search.matches {
                        if matched.start.line != line || matched.end.line != line {
                            continue;
                        }
                        let lo = matched.start.column.max(start_column);
                        let hi = matched.end.column.min(end_column);
                        if hi > lo {
                            let display_start = display_row
                                .display_column_for_source_position(Position::new(line, lo))
                                .unwrap_or_else(|| lo.saturating_sub(start_column))
                                .saturating_sub(display.viewport.left_column);
                            let display_end = display_row
                                .display_column_for_source_position(Position::new(line, hi))
                                .unwrap_or_else(|| hi.saturating_sub(start_column))
                                .saturating_sub(display.viewport.left_column);
                            row = row.child(
                                div()
                                    .absolute()
                                    .left(px(display_start as f32 * char_w))
                                    .top_0()
                                    .w(px(((display_end.saturating_sub(display_start)) as f32 * char_w).max(2.0)))
                                    .h(px(line_h))
                                    .bg(if search.active_match_is(*matched) {
                                        colors.search_match_active
                                    } else {
                                        colors.search_match
                                    }),
                            );
                        }
                    }
                }
                for token in display.whitespace_tokens(&snapshot, display_row, &selections) {
                    let marker_column = snapshot.byte_to_position(token.range.start).column;
                    if marker_column < start_column || marker_column >= end_column {
                        continue;
                    }
                    let display_column = display_row
                        .display_column_for_source_position(Position::new(line, marker_column))
                        .unwrap_or_else(|| marker_column.saturating_sub(start_column))
                        .saturating_sub(display.viewport.left_column);
                    row = row.child(
                        div()
                            .absolute()
                            .left(px(display_column as f32 * char_w + 2.0))
                            .top(px(line_h * 0.25))
                            .text_size(px((font_px * 0.55).max(5.0)))
                            .text_color(colors.invisible)
                            .child(SharedString::from(token.marker.to_string())),
                    );
                }
            }

            // Syntax-highlighted line text.
            let full_line = matches!(
                display_row.kind,
                DisplayRowKind::Text { start_column: 0, end_column, .. } if end_column == snapshot.line_len(line)
            );
            let runs = full_line.then(|| self.syntax.line_runs(&snapshot, line));
            let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
            for position in bracket_pair_positions
                .into_iter()
                .flatten()
                .filter(|position| position.line == line)
            {
                if let Some(range) = projection.project_source_range(
                    position.column,
                    position.column.saturating_add(1),
                ) {
                    highlights.push((
                        range,
                        HighlightStyle {
                            background_color: Some(colors.bracket_match),
                            ..Default::default()
                        },
                    ));
                }
            }
            let mut byte = 0usize;
            for run in runs.as_deref().unwrap_or_default() {
                let len = run.text.len();
                if let Some(kind) = run.kind {
                    let start_column = source_content[..byte].chars().count();
                    let end_column = source_content[..byte + len].chars().count();
                    let range = projection.project_source_range(start_column, end_column);
                    if let Some(range) = range {
                    highlights.push((
                        range,
                        HighlightStyle {
                            color: Some(palette.color(kind)),
                            ..Default::default()
                        },
                    ));
                    }
                }
                byte += len;
            }
            highlights.extend(projection.inlay_hint_ranges.iter().cloned().map(|range| {
                (
                    range,
                    HighlightStyle {
                        color: Some(muted),
                        ..Default::default()
                    },
                )
            }));
            let text = if highlights.is_empty() {
                div()
                    .child(SharedString::from(projection.text.clone()))
                    .into_any_element()
            } else {
                StyledText::new(SharedString::from(projection.text.clone()))
                    .with_highlights(highlights)
                    .into_any_element()
            };
            let text = if wrapping {
                div()
                    .w(px(content_w))
                    .line_height(px(line_h))
                    .child(text)
                    .into_any_element()
            } else {
                text
            };
            for token in semantic_decorations
                .iter()
                .filter(|token| token.visual_row == display_row.visual_row)
            {
                let token_color = if token.token_type.contains("type") {
                    ui_palette.info
                } else if token.token_type.contains("function") {
                    ui_palette.warning
                } else {
                    ui_palette.selected_accent
                };
                row = row.child(
                    div()
                        .absolute()
                        .left(px(token.start_column as f32 * char_w))
                        .bottom_0()
                        .w(px(
                            token
                                .end_column
                                .saturating_sub(token.start_column)
                                .max(1) as f32
                                * char_w,
                        ))
                        .h(px(1.0))
                        .bg(token_color.opacity(0.65)),
                );
            }
            for decoration in document_color_decorations
                .iter()
                .filter(|color| color.visual_row == display_row.visual_row)
            {
                let color_value = decoration.color;
                let packed_rgb = (u32::from(color_value.red) << 16)
                    | (u32::from(color_value.green) << 8)
                    | u32::from(color_value.blue);
                let color: gpui::Hsla = gpui::rgb(packed_rgb).into();
                let color = color.opacity(f32::from(color_value.alpha) / 255.0);
                let start = decoration.start_column as f32 * char_w;
                let width = (decoration.end_column - decoration.start_column) as f32 * char_w;
                match self.prefs.lsp_document_colors() {
                    EditorDocumentColorMode::Off => {}
                    EditorDocumentColorMode::Inline => {
                        row = row.child(
                            div()
                                .absolute()
                                .left(px(start))
                                .top_0()
                                .w(px(width))
                                .h(px(line_h))
                                .bg(color.opacity(0.2)),
                        );
                    }
                    EditorDocumentColorMode::Inlay => {
                        let size = char_w.min(line_h);
                        row = row.child(
                            div()
                                .absolute()
                                .left(px(
                                    decoration.end_column as f32 * char_w + (char_w - size) * 0.5,
                                ))
                                .top(px((line_h - size) * 0.5))
                                .w(px(size))
                                .h(px(size))
                                .rounded(px(2.0))
                                .border_1()
                                .border_color(ui_palette.border)
                                .bg(color),
                        );
                    }
                }
            }
            for diagnostic in diagnostic_decorations
                .iter()
                .filter(|diagnostic| diagnostic.visual_row == display_row.visual_row)
            {
                let (diagnostic_color, underline_height) = match diagnostic.severity {
                    labonair_editor::language_services::DiagnosticSeverity::Error => {
                        (ui_palette.error, 2.0)
                    }
                    labonair_editor::language_services::DiagnosticSeverity::Warning => {
                        (ui_palette.warning, 1.5)
                    }
                    labonair_editor::language_services::DiagnosticSeverity::Information
                    | labonair_editor::language_services::DiagnosticSeverity::Hint => {
                        (ui_palette.info, 1.0)
                    }
                };
                row = row.child(
                    div()
                        .absolute()
                        .left(px(diagnostic.start_column as f32 * char_w))
                        .bottom_0()
                        .w(px(
                            (diagnostic
                                .end_column
                                .saturating_sub(diagnostic.start_column)
                                .max(1) as f32)
                                * char_w,
                        ))
                        .h(px(underline_height))
                        .bg(diagnostic_color.opacity(0.9)),
                );
            }
            for decoration in git_inline_decorations
                .iter()
                .filter(|decoration| decoration.visual_row == display_row.visual_row)
            {
                let color = match decoration.kind {
                    labonair_editor::git::GitInlineChangeKind::Inserted => accent.opacity(0.55),
                    labonair_editor::git::GitInlineChangeKind::Replaced => accent.opacity(0.7),
                    labonair_editor::git::GitInlineChangeKind::Deleted => accent.opacity(0.45),
                };
                let width = if decoration.start_column == decoration.end_column {
                    3.0
                } else {
                    ((decoration.end_column - decoration.start_column) as f32 * char_w).max(3.0)
                };
                row = row.child(
                    div()
                        .absolute()
                        .left(px(decoration.start_column as f32 * char_w))
                        .bottom_0()
                        .w(px(width))
                        .h(px(2.0))
                        .bg(color),
                );
            }
            row = row.child(text);
            for link in self
                .lsp.document_links
                .iter()
                .filter(|link| link.range.start.line == line && link.range.end.line == line)
            {
                let start = link.range.start.to_position(&snapshot);
                let end = link.range.end.to_position(&snapshot);
                let start_column = display_row
                    .display_column_for_source_position(start)
                    .unwrap_or(start.column)
                    .saturating_sub(display.viewport.left_column);
                let end_column = display_row
                    .display_column_for_source_position(end)
                    .unwrap_or(end.column)
                    .saturating_sub(display.viewport.left_column);
                let width = end_column.saturating_sub(start_column) as f32 * char_w;
                if width > 0.0 {
                    row = row.child(
                        div()
                            .absolute()
                            .left(px(start_column as f32 * char_w))
                            .bottom_0()
                            .w(px(width))
                            .h(px(1.0))
                            .bg(accent.opacity(0.85)),
                    );
                }
            }
            let is_final_text_segment = match display_row.kind {
                DisplayRowKind::Text { end_column, .. } => end_column >= snapshot.line_len(line),
                DisplayRowKind::FoldPlaceholder { .. } => false,
            };
            if is_final_text_segment && code_lens_enabled {
                let display_end = display_row
                    .display_column_for_source_position(Position::new(
                        line,
                        snapshot.line_len(line),
                    ))
                    .unwrap_or(snapshot.line_len(line))
                    .saturating_sub(display.viewport.left_column);
                let mut left = (display_end as f32 * char_w + 8.0).max(0.0);
                for (index, lens) in self
                    .lsp.code_lenses
                    .iter()
                    .enumerate()
                    .filter(|(_, lens)| lens.range.start.line == line)
                {
                    let Some(command) = lens.command.clone() else {
                        continue;
                    };
                    let title = command.title.clone();
                    let tooltip = format!("Run Code Lens: {title}");
                    let width = (title.chars().count() as f32 * char_w * 0.7 + 18.0).max(32.0);
                    row = row.child(
                        button(
                            ("editor-code-lens", index),
                            ui_palette,
                            ButtonVariant::Subtle,
                            ButtonSize::Xs,
                        )
                        .child(title)
                        .tooltip(move |window, cx| {
                            Tooltip::new(tooltip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.execute_code_lens(command.clone(), cx);
                        }))
                        .absolute()
                        .left(px(left))
                        .top_0()
                        .h(px(line_h)),
                    );
                    left += width;
                }
            }
            if inline_diagnostics_enabled
                && diagnostics_enabled
                && self.error_lens_revision == Some(snapshot.revision())
                && is_final_text_segment
            {
                if let Some((severity, message)) = error_lens_for_line(
                    &visible_diagnostics,
                    line,
                    self.prefs.diagnostics_max_severity(),
                ) {
                    let line_length = snapshot.line_len(line);
                    let (row_start, _) = match display_row.kind {
                        DisplayRowKind::Text {
                            start_column,
                            end_column,
                            ..
                        } => (start_column, end_column),
                        DisplayRowKind::FoldPlaceholder { .. } => (0, 0),
                    };
                    let source_end = display_row
                        .display_column_for_source_position(Position::new(line, line_length))
                        .unwrap_or_else(|| line_length.saturating_sub(row_start));
                    let trailing_hint_width = display_row
                        .inline_hints
                        .iter()
                        .filter(|hint| hint.source_column == line_length)
                        .map(|hint| {
                            hint.label.chars().count()
                                + usize::from(hint.padding_left)
                                + usize::from(hint.padding_right)
                        })
                        .sum::<usize>();
                    let minimum_column = (self.prefs.error_lens_minimum_column() as usize)
                        .saturating_sub(row_start);
                    let lens_column = source_end
                        .saturating_add(trailing_hint_width)
                        .max(minimum_column);
                    let left = (lens_column as f32 * char_w
                        - display.viewport.left_column as f32 * char_w
                        + self.prefs.error_lens_spacing() as f32 * font_px)
                        .max(0.0);
                    let available = (content_w - left).max(0.0);
                    if available > 0.0 {
                        let lens_color = match severity {
                            labonair_editor::language_services::DiagnosticSeverity::Error => {
                                ui_palette.error
                            }
                            labonair_editor::language_services::DiagnosticSeverity::Warning => {
                                ui_palette.warning
                            }
                            labonair_editor::language_services::DiagnosticSeverity::Information
                            | labonair_editor::language_services::DiagnosticSeverity::Hint => {
                                ui_palette.info
                            }
                        };
                        row = row.child(
                            div()
                                .absolute()
                                .left(px(left))
                                .top_0()
                                .h(px(line_h))
                                .max_w(px(available))
                                .flex()
                                .items_center()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_size(px((font_px * 0.85).max(8.0)))
                                .text_color(lens_color.opacity(0.9))
                                .child(SharedString::from(message)),
                        );
                    }
                }
            }
            row
        });

        // Caret + current-line band use the same display map as mouse mapping.
        self.editor_focused = self.focus_handle.is_focused(window);
        let caret_point = display.position_to_display(cursor);
        // An editor without focus (inactive pane, modal on top) keeps its caret
        // as a non-blinking outline so only the focused editor looks active.
        let caret_active =
            self.focus_handle.contains_focused(window, cx) && window.is_window_active();
        let show_caret = !self.prefs.cursor_blink() || !self.editor_focused || self.cursor_blink_on;
        let caret = show_caret
            .then_some(caret_point)
            .flatten()
            .map(|(visual_row, column)| {
                let cursor_style = if caret_active {
                    effective_cursor_style(&self.prefs, self.vim.as_ref().map(Vim::mode))
                } else {
                    EditorCursorStyle::Hollow
                };
                let (top, width, height, bg_color) = match cursor_style {
                    EditorCursorStyle::Bar => (0.0, 2.0, line_h, colors.caret),
                    EditorCursorStyle::Underline => {
                        ((line_h - 2.0).max(0.0), char_w.max(2.0), 2.0, colors.caret)
                    }
                    EditorCursorStyle::Block => {
                        (0.0, char_w.max(2.0), line_h, colors.caret.opacity(0.6))
                    }
                    EditorCursorStyle::Hollow => {
                        (0.0, char_w.max(2.0), line_h, colors.caret.opacity(0.0))
                    }
                };
                let caret = div()
                    .absolute()
                    .top(px((visual_row.saturating_sub(first_visual) as f32)
                        * line_h
                        - scroll_offset_y
                        + top))
                    .left(px(column as f32 * char_w))
                    .w(px(width))
                    .h(px(height));
                if cursor_style == EditorCursorStyle::Hollow {
                    caret.border_1().border_color(colors.caret)
                } else {
                    caret.bg(bg_color)
                }
            });

        let current_line = (self.prefs.highlight_current_line() && caret_active)
            .then(|| {
                caret_point.map(|(visual_row, _)| {
                    div()
                        .absolute()
                        .top(px((visual_row.saturating_sub(first_visual) as f32)
                            * line_h
                            - scroll_offset_y))
                        .left(px(0.0))
                        .right(px(0.0))
                        .h(px(line_h))
                        .bg(colors.active_line)
                })
            })
            .flatten();

        let weak = cx.weak_entity();
        let probe = canvas(
            move |bounds, _window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.bounds != Some(bounds) {
                        this.bounds = Some(bounds);
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let _ = window;

        let mut text_area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(probe)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(gutter_bg)
                    .w(px(gutter_width))
                    .children(gutter),
            )
            .child(
                div()
                    .absolute()
                    .top(px(sticky_height))
                    .bottom_0()
                    .left(px(gutter_width))
                    .right_0()
                    .overflow_hidden()
                    .cursor_text()
                    .children(current_line)
                    .children(text_rows)
                    .children(caret),
            )
            .child(self.render_scrollbars(&display, ui_palette, sticky_height, cx));
        if snapshot.byte_len() == 0 {
            text_area = text_area.child(
                div()
                    .absolute()
                    .top(px(sticky_height))
                    .left(px(gutter_width + 12.0))
                    .h(px(line_h))
                    .flex()
                    .items_center()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(ui_palette.muted)
                    .child("Empty file · start typing"),
            );
        }
        for column in &ruler_columns {
            text_area = text_area.child(
                div()
                    .absolute()
                    .top(px(sticky_height))
                    .bottom_0()
                    .left(px(
                        (*column as f32 - display.viewport.left_column as f32) * char_w
                    ))
                    .w(px(1.0))
                    .bg(ui_palette.border.opacity(0.7)),
            );
        }
        if let Some(label) = sticky_context {
            text_area = text_area.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(gutter_width))
                    .right_0()
                    .h(px(sticky_height))
                    .flex()
                    .items_center()
                    .px_2()
                    .bg(ui_palette.card.opacity(0.96))
                    .border_b_1()
                    .border_color(ui_palette.border)
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(ui_palette.muted)
                    .font(font.clone())
                    .child(SharedString::from(label)),
            );
        }

        let editor_surface = text_area.into_any_element();

        let preview_active = self.preview_active();
        let preview_view = if preview_active {
            self.sync_preview(cx)
        } else {
            None
        };
        let file_status = if preview_active {
            None
        } else {
            self.render_file_status(cx)
        };
        let show_text_area = !preview_active && self.should_render_text_area();
        let minimap = minimap_policy_visible(
            self.minimap_visibility(),
            self.prefs.minimap_display_in(),
            self.editor_focused,
            display.total_rows > display.viewport.height_rows,
        );
        let minimap_width = minimap_width_pixels(self.prefs.minimap_max_width_columns());
        let mut buffer_surface = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0();
        if self.prefs.toolbar_quick_actions()
            && self.find.buffer_search_open
            && !self.preview_active()
        {
            buffer_surface =
                buffer_surface.children(self.render_buffer_search_bar(ui_palette, window, cx));
        }
        if let Some(preview_view) = preview_view {
            buffer_surface = buffer_surface.child(
                div()
                    .id("editor-preview-surface")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(preview_view),
            );
        }
        if show_text_area {
            let mut editor_surface_container = div().relative().flex().flex_1().min_w_0().min_h_0();
            if minimap {
                editor_surface_container = editor_surface_container.pr(px(minimap_width));
            }
            editor_surface_container = editor_surface_container.child(editor_surface);
            if minimap {
                editor_surface_container = editor_surface_container
                    .child(self.render_minimap(&snapshot, &display, ui_palette, cx));
            }
            buffer_surface = buffer_surface.child(editor_surface_container);
        }
        if self.prefs.show_outline() || self.outline_open {
            buffer_surface = buffer_surface.child(self.render_outline(&symbols, ui_palette, cx));
        }

        div()
            .id("editor")
            .track_focus(&self.focus_handle)
            .key_context(self.keymap_context())
            .flex()
            .flex_col()
            .size_full()
            .relative()
            .bg(bg)
            .when(matches!(self.doc.file_state(), FileState::Conflict), |d| {
                d.child(self.render_conflict_banner(cx))
            })
            .children(self.render_recovery_banner(cx))
            .children(file_status)
            .children(self.render_language_service_status(cx))
            .child(buffer_surface)
            .children(self.render_selection_menu(ui_palette, cx))
            .children(self.render_editor_controls_menu(ui_palette, cx))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if this.preview_active()
                        || !this
                            .bounds
                            .is_some_and(|bounds| bounds.contains(&ev.position))
                    {
                        return;
                    }
                    let multi_cursor = multi_cursor_modifier_active(
                        this.prefs.multi_cursor_modifier(),
                        ev.modifiers.alt,
                        ev.modifiers.control,
                        ev.modifiers.platform,
                    );
                    if (ev.modifiers.platform || ev.modifiers.control) && !multi_cursor {
                        let position = this.position_at(ev.position);
                        let target = this
                            .document_link_at_position(position)
                            .and_then(|link| link.target.clone());
                        if let (Some(target), Some(navigate)) =
                            (target, this.lsp.document_link_navigator.clone())
                        {
                            navigate(target, window, cx);
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                    }
                    window.focus(&this.focus_handle);
                    if !this.begin_text_drag(ev.position, ev.modifiers.shift, multi_cursor) {
                        this.begin_selection_drag(ev.position, ev.modifiers.shift, multi_cursor);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                if ev.pressed_button == Some(MouseButton::Left) && this.text_drag.is_some() {
                    this.update_text_drag(ev.position);
                    cx.notify();
                } else if ev.pressed_button == Some(MouseButton::Left)
                    && this.selection_drag.is_some()
                {
                    this.update_selection_drag(ev.position);
                    cx.notify();
                } else if this.selection_drag.is_none() && this.text_drag.is_none() {
                    this.update_hover(ev.position, cx);
                    let position = this.position_at(ev.position);
                    this.schedule_language_hover(position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _window, cx| {
                    this.finish_text_drag(ev.position, cx);
                    this.finish_selection_drag();
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _window, cx| {
                    this.finish_text_drag(ev.position, cx);
                    this.finish_selection_drag();
                    cx.notify();
                }),
            )
            .children(self.render_language_service_overlay(cx))
            .children(self.render_signature_help(cx))
            .children(
                rename_input
                    .as_ref()
                    .map(|input| self.render_rename_dialog(input, ui_palette, window, cx)),
            )
            .children(
                go_to_line_input
                    .as_ref()
                    .map(|input| self.render_go_to_line_dialog(input, ui_palette, window, cx)),
            )
            .children(
                workspace_symbol_input.as_ref().map(|input| {
                    self.render_workspace_symbol_dialog(input, ui_palette, window, cx)
                }),
            )
            .children(
                emmet_input
                    .as_ref()
                    .map(|input| self.render_emmet_dialog(input, ui_palette, window, cx)),
            )
            .children(self.render_hover_tooltip(cx))
            .children(self.render_git_context_menu(cx))
            .children(self.render_text_context_menu(cx))
            .children(self.render_character_palette(window, cx))
            .children(self.render_git_discard_confirmation(cx))
            .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, window, cx| {
                let (dy, discrete_wheel) = match ev.delta {
                    gpui::ScrollDelta::Lines(p) => (p.y, true),
                    gpui::ScrollDelta::Pixels(p) => {
                        (f32::from(p.y) / this.metrics.1.max(1.0), false)
                    }
                };
                if should_zoom_font_on_scroll(
                    this.prefs.mouse_wheel_zoom(),
                    ev.modifiers.platform,
                    ev.modifiers.control,
                ) {
                    let steps = font_zoom_steps(&mut this.font_zoom_remainder, dy);
                    this.adjust_font_size(steps, cx);
                    cx.stop_propagation();
                    let _ = window;
                    return;
                }
                this.font_zoom_remainder = 0.0;
                let delta_pixels = scroll_wheel_pixel_delta(
                    dy,
                    ev.modifiers.alt,
                    this.prefs.scroll_sensitivity(),
                    this.prefs.fast_scroll_sensitivity(),
                    this.metrics.1,
                );
                if delta_pixels != 0.0 {
                    if discrete_wheel {
                        this.scroll_by_wheel_pixels(-delta_pixels, window, cx);
                    } else {
                        this.scroll_by_pixels(-delta_pixels, cx);
                    }
                }
            }))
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
mod tests {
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
                assert!(view
                    .dispatch_registered_command(labonair_editor::command_ids::TOGGLE_PREVIEW, cx));
                assert_eq!(view.view_mode(), ViewMode::Preview);
                assert!(view.preview_active());
                assert!(view
                    .dispatch_registered_command(labonair_editor::command_ids::TOGGLE_PREVIEW, cx));
                assert_eq!(view.view_mode(), ViewMode::Source);

                view.doc = Document::from_file("main.rs".into(), "fn main() {}", 1);
                assert!(!view.preview_active());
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

                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::TOGGLE_READ_ONLY,
                    cx
                ));
                assert!(this.doc.temporary_read_only());
                assert!(!this.doc.can_edit());

                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::TOGGLE_READ_ONLY,
                    cx
                ));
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
}

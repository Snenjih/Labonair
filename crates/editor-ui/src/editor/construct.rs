// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Construction of an [`EditorView`] and its language-service wiring.

use super::*;

impl EditorView {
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
            group_previews: HashMap::new(),
            preview_epoch: 0,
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
}

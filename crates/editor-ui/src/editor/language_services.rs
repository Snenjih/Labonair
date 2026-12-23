// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Language-service session of one editor: document sync, requests,
//! responses and their revision-safe projection.

use super::*;

mod completion;
mod diagnostics;
mod edits;
mod hints;
mod local_server;
mod navigation_results;

/// Language-service runtime, its result projection and the UI state of
/// in-flight requests.
pub(super) struct LanguageServices {
    /// Editor-owned language-service runtime and its revision-safe result
    /// projection. Workspace only injects the runtime at composition time.
    pub(super) runtime: Arc<LanguageServiceRuntime>,
    /// The injected runtime, used while no server is attached.
    pub(super) base_runtime: Arc<LanguageServiceRuntime>,
    pub(super) servers: Option<LanguageServers>,
    /// Document the current server attachment was requested for.
    pub(super) server_target: Option<(PathBuf, Language)>,
    pub(super) lease: Option<ServerLease>,
    pub(super) server_events: Option<Task<()>>,
    pub(super) open_language: LanguageId,
    pub(super) diagnostic_registry: ProjectDiagnosticRegistry,
    pub(super) call_hierarchy_navigator: Option<CallHierarchyNavigator>,
    pub(super) document_link_navigator: Option<DocumentLinkNavigator>,
    pub(super) snapshot: LanguageServiceRuntimeSnapshot,
    pub(super) state: LanguageServiceState,
    pub(super) uri: Option<String>,
    pub(super) generation: u64,
    pub(super) open: bool,
    pub(super) diagnostic_index: usize,
    pub(super) diagnostics_revision: Option<Revision>,
    pub(super) completion_visible: bool,
    pub(super) completion_request: Option<Task<()>>,
    pub(super) completion_selected: usize,
    pub(super) completion_request_serial: Option<u64>,
    pub(super) completion_position: Option<LspPosition>,
    pub(super) hover_request: Option<Task<()>>,
    pub(super) hover_position: Option<Position>,
    pub(super) inlay_hints_request: Option<Task<()>>,
    pub(super) inlay_hints_request_serial: Option<u64>,
    pub(super) inlay_hints_request_range: Option<LspRange>,
    pub(super) code_lenses: Vec<CodeLens>,
    pub(super) code_lens_request_serial: Option<u64>,
    pub(super) document_links: Vec<DocumentLink>,
    pub(super) document_link_request_serial: Option<u64>,
    pub(super) signature_help_state: SignatureHelpUiState,
    pub(super) signature_help_request_serial: Option<u64>,
    pub(super) signature_help_position: Option<LspPosition>,
    pub(super) navigation_request_serial: Option<u64>,
    pub(super) navigation_position: Option<LspPosition>,
    pub(super) navigation_results: Option<Vec<NavigationTarget>>,
    pub(super) navigation_results_title: String,
    pub(super) navigation_results_selected: usize,
    pub(super) navigation_result_direct: bool,
    pub(super) project_diagnostics: Option<Vec<ProjectDiagnosticResult>>,
    pub(super) project_diagnostics_show_warnings: bool,
    pub(super) workspace_symbols_request_serial: Option<u64>,
    pub(super) folding_ranges_request_serial: Option<u64>,
    pub(super) request_serial: u64,
    pub(super) code_actions: Option<Vec<labonair_editor::CodeAction>>,
    pub(super) call_hierarchy_root: Option<CallHierarchyItem>,
    pub(super) call_hierarchy_calls: Vec<CallHierarchyCall>,
    pub(super) call_hierarchy_direction: CallHierarchyDirection,
    pub(super) call_hierarchy_open: bool,
    pub(super) call_hierarchy_loading: bool,
    pub(super) call_hierarchy_request_serial: Option<u64>,
    pub(super) rename_requested: bool,
    pub(super) rename_input: Option<Entity<InputState>>,
    pub(super) workspace_symbol_requested: bool,
    pub(super) workspace_symbol_input: Option<Entity<InputState>>,
    pub(super) format_on_save_in_flight: bool,
    /// Server status last mirrored into the activity indicator, so the
    /// per-render sync only touches the registry on a transition.
    pub(super) synced_server_status: Option<LanguageServiceRuntimeStatus>,
    pub(super) save_intent_after_format: Option<SaveIntent>,
}

pub(super) type CallHierarchyNavigator = Rc<dyn Fn(String, LspPosition, &mut Window, &mut App)>;
pub(super) type DocumentLinkNavigator = Rc<dyn Fn(String, &mut Window, &mut App)>;

#[derive(Clone, Debug)]
pub(super) struct ProjectDiagnosticResult {
    pub(super) severity: labonair_editor::DiagnosticSeverity,
    pub(super) target: NavigationTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LanguageServiceRequestSlot {
    Other,
    Completion,
    SignatureHelp,
    Navigation,
    WorkspaceSymbols,
    TypeDefinition,
    CallHierarchy,
    CodeLens,
    DocumentLinks,
    InlayHints,
    FoldingRanges,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum CallHierarchyDirection {
    #[default]
    Incoming,
    Outgoing,
}

pub(super) fn signature_help_message(
    palette: Palette,
    message: impl Into<SharedString>,
) -> impl IntoElement {
    div()
        .px_2()
        .pb_2()
        .whitespace_normal()
        .text_size(palette.text(12.0))
        .text_color(palette.muted)
        .child(message.into())
}

impl EditorView {
    /// Inject the Workspace-owned file-opening path for call-hierarchy rows.
    pub fn set_call_hierarchy_navigator(
        &mut self,
        navigator: impl Fn(String, LspPosition, &mut Window, &mut App) + 'static,
    ) {
        self.lsp.call_hierarchy_navigator = Some(Rc::new(navigator));
    }

    /// Inject the Workspace-owned safe navigation path for LSP document links.
    pub fn set_document_link_navigator(
        &mut self,
        navigator: impl Fn(String, &mut Window, &mut App) + 'static,
    ) {
        self.lsp.document_link_navigator = Some(Rc::new(navigator));
    }

    /// Mirror the shared language server's lifecycle into the statusbar
    /// activity indicator. Keyed by server so many editors on one server
    /// announce a single entry.
    pub(super) fn sync_language_server_activity(&mut self, cx: &mut Context<Self>) {
        let Some(center) = try_activity_center(cx) else {
            return;
        };
        let snapshot = &self.lsp.snapshot;
        if snapshot.source != LanguageServiceRuntimeSource::LocalProcess
            || self.lsp.synced_server_status == Some(snapshot.status)
        {
            return;
        }
        self.lsp.synced_server_status = Some(snapshot.status);
        let server = snapshot.server.as_str();
        let key = format!("lsp:{server}");
        let draft = match snapshot.status {
            LanguageServiceRuntimeStatus::Starting => Some(
                ActivityDraft::new(
                    ActivityKind::LanguageServer,
                    "editor",
                    format!("Starting {server}\u{2026}"),
                )
                .key(key.clone()),
            ),
            LanguageServiceRuntimeStatus::Crashed => {
                let mut draft = ActivityDraft::new(
                    ActivityKind::Failure,
                    "editor",
                    format!("{server} stopped unexpectedly"),
                )
                .key(key.clone());
                if let Some(detail) = &snapshot.detail {
                    draft = draft.tooltip(detail.clone());
                }
                Some(draft)
            }
            _ => None,
        };
        center.update(cx, |center, cx| match draft {
            Some(draft) => {
                center.begin(draft, cx);
            }
            None => center.finish_key(&key, cx),
        });
    }

    pub fn language_service_snapshot(&self) -> LanguageServiceRuntimeSnapshot {
        self.lsp.snapshot.clone()
    }

    /// Execute a language-service command using the current immutable
    /// document snapshot. Requests stay on the Editor runtime boundary and
    /// are never interpreted by Workspace or the shell.
    pub(crate) fn execute_language_command(
        &mut self,
        command: EditorLanguageCommand,
        cx: &mut Context<Self>,
    ) {
        match command {
            EditorLanguageCommand::TriggerCompletion => {
                self.dismiss_completion();
                self.schedule_completion(cx);
            }
            EditorLanguageCommand::ShowIncomingCalls => {
                self.start_call_hierarchy(cx);
            }
            EditorLanguageCommand::ToggleCallHierarchyDirection => {
                self.toggle_call_hierarchy_direction(cx);
            }
            EditorLanguageCommand::GoToDefinition => self.request_navigation(
                LanguageServiceRequest::Definition {
                    position: self.current_lsp_position(),
                },
                "Go to Definition",
                true,
                cx,
            ),
            EditorLanguageCommand::GoToDeclaration => self.request_navigation(
                LanguageServiceRequest::Declaration {
                    position: self.current_lsp_position(),
                },
                "Go to Declaration",
                true,
                cx,
            ),
            EditorLanguageCommand::GoToImplementation => self.request_navigation(
                LanguageServiceRequest::Implementation {
                    position: self.current_lsp_position(),
                },
                "Go to Implementation",
                true,
                cx,
            ),
            EditorLanguageCommand::PeekDefinition => self.request_navigation(
                LanguageServiceRequest::Definition {
                    position: self.current_lsp_position(),
                },
                "Peek Definition",
                false,
                cx,
            ),
            EditorLanguageCommand::GoToTypeDefinition => {
                self.request_navigation(
                    LanguageServiceRequest::TypeDefinition {
                        position: self.current_lsp_position(),
                    },
                    "Go to Type Definition",
                    true,
                    cx,
                );
            }
            EditorLanguageCommand::GoToReferences => {
                self.request_navigation(
                    LanguageServiceRequest::References {
                        position: self.current_lsp_position(),
                    },
                    "References",
                    false,
                    cx,
                );
            }
            EditorLanguageCommand::Rename => {
                self.lsp.rename_requested = true;
                self.lsp.completion_visible = false;
                cx.notify();
            }
            EditorLanguageCommand::CodeAction => {
                self.lsp.code_actions = None;
                self.request_language_service(
                    LanguageServiceRequest::CodeActions {
                        range: self.current_lsp_range(),
                    },
                    cx,
                );
            }
            EditorLanguageCommand::FormatDocument => {
                self.request_language_service(LanguageServiceRequest::Formatting, cx);
            }
            EditorLanguageCommand::FormatSelection => {
                let Some((start, end)) = self.doc.selection() else {
                    notify_info(
                        cx,
                        "Format selection",
                        "Select a range before formatting it.",
                    );
                    return;
                };
                let snapshot = self.doc.snapshot();
                self.request_language_edit(
                    LanguageServiceEditRequest::FormatSelection {
                        range: LspRange::from_text_range(
                            &snapshot,
                            TextRange::new(
                                snapshot.position_to_byte(start),
                                snapshot.position_to_byte(end),
                            ),
                        ),
                    },
                    cx,
                );
            }
            EditorLanguageCommand::OrganizeImports => {
                self.request_language_edit(LanguageServiceEditRequest::OrganizeImports, cx);
            }
            EditorLanguageCommand::RestartLanguageServer => {
                self.control_language_service(true, cx);
            }
            EditorLanguageCommand::StopLanguageServer => {
                self.control_language_service(false, cx);
            }
            EditorLanguageCommand::ShowDiagnostics => self.show_diagnostics(cx),
            EditorLanguageCommand::NextDiagnostic => self.navigate_diagnostic(true, cx),
            EditorLanguageCommand::PreviousDiagnostic => self.navigate_diagnostic(false, cx),
        }
    }

    pub(super) fn current_lsp_position(&self) -> LspPosition {
        let snapshot = self.doc.snapshot();
        LspPosition::from_position(&snapshot, self.doc.cursor)
    }

    pub(super) fn current_lsp_range(&self) -> LspRange {
        let snapshot = self.doc.snapshot();
        let (start, end) = self
            .doc
            .selection()
            .unwrap_or((self.doc.cursor, self.doc.cursor));
        LspRange::from_text_range(
            &snapshot,
            TextRange::new(
                snapshot.position_to_byte(start),
                snapshot.position_to_byte(end),
            ),
        )
    }

    pub(super) fn control_language_service(&mut self, restart: bool, cx: &mut Context<Self>) {
        let runtime = self.lsp.runtime.clone();
        let language = LanguageId::new(self.doc.language);
        cx.spawn(async move |this, cx| {
            let result = if restart {
                runtime.restart_process(language).await
            } else {
                runtime.stop_process(language).await
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    // A server reports its failure once, through its events.
                    if this.lsp.snapshot.source == LanguageServiceRuntimeSource::LocalProcess {
                        tracing::debug!(%error, "language server document sync failed");
                    } else {
                        notify(cx, "Language service", &error.to_string());
                    }
                }
                let snapshot = this.doc.snapshot();
                this.lsp.snapshot = runtime.snapshot(
                    this.doc.language,
                    DocumentVersion::from_revision(snapshot.revision()),
                    this.lsp.generation,
                );
                this.sync_language_server_activity(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn language_service_uri(&self) -> String {
        self.doc
            .path
            .as_ref()
            .map(|path| labonair_editor::file_uri(path))
            .unwrap_or_else(|| "untitled://labonair/editor".to_string())
    }

    /// Release document-owned language-service and project-diagnostic state
    /// before the Workspace drops a tab.
    pub fn prepare_for_close(&mut self) {
        self.close_language_service_document();
        self.lsp.server_target = None;
        self.lsp.server_events = None;
        self.lsp.lease = None;
    }

    pub(super) fn close_language_service_document(&mut self) {
        let Some(uri) = self.lsp.uri.take() else {
            return;
        };
        self.lsp.diagnostic_registry.remove_document(&uri);
        if !self.lsp.open {
            return;
        }
        self.lsp.open = false;
        let language = self.lsp.open_language;
        let _ = self
            .lsp
            .runtime
            .close_document_in_background(uri, language, |_| {});
    }

    pub(super) fn sync_language_service_document(&mut self, cx: &mut Context<Self>) {
        self.follow_language_server(cx);
        let uri = self.language_service_uri();
        let was_open = self.lsp.open && self.lsp.uri.as_deref() == Some(uri.as_str());
        let snapshot = self.doc.snapshot();
        self.lsp.snapshot = self.lsp.runtime.snapshot(
            self.doc.language,
            DocumentVersion::from_revision(snapshot.revision()),
            self.lsp.generation,
        );
        self.sync_language_server_activity(cx);
        let version = DocumentVersion::from_revision(snapshot.revision());
        let generation = self.lsp.generation.saturating_add(1);
        self.lsp.generation = generation;
        if let Some(path) = self.doc.path.clone() {
            self.lsp
                .diagnostic_registry
                .update_document(path, uri.clone(), Vec::new());
        }
        self.server_fold_ranges.clear();
        self.lsp.folding_ranges_request_serial = None;
        self.hover = None;
        self.lsp.hover_request = None;
        self.lsp.hover_position = None;
        self.error_lens_task = None;
        self.error_lens_revision = None;
        self.lsp.inlay_hints_request = None;
        self.lsp.inlay_hints_request_serial = None;
        self.lsp.inlay_hints_request_range = None;
        self.lsp.code_lenses.clear();
        self.lsp.code_lens_request_serial = None;
        self.lsp.document_links.clear();
        self.lsp.document_link_request_serial = None;
        self.lsp.uri = Some(uri.clone());
        self.lsp.open = true;
        self.lsp.open_language = LanguageId::new(self.doc.language);
        self.lsp.state.set_document_generation(version, generation);
        self.lsp.diagnostics_revision = None;
        self.diagnostics_menu_anchor = None;
        self.lsp.completion_visible = false;
        self.lsp.completion_request = None;
        self.lsp.completion_selected = 0;
        self.lsp.completion_request_serial = None;
        self.lsp.completion_position = None;
        self.lsp.signature_help_state = SignatureHelpUiState::Hidden;
        self.lsp.signature_help_request_serial = None;
        self.lsp.signature_help_position = None;
        self.lsp.code_actions = None;
        self.lsp.call_hierarchy_root = None;
        self.lsp.call_hierarchy_calls.clear();
        self.lsp.call_hierarchy_open = false;
        self.lsp.call_hierarchy_loading = false;
        self.lsp.call_hierarchy_request_serial = None;
        self.lsp.rename_requested = false;
        self.lsp.rename_input = None;
        self.lsp.format_on_save_in_flight = false;
        self.lsp.save_intent_after_format = None;
        let language = LanguageId::new(self.doc.language);
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let runtime = self.lsp.runtime.clone();
        if was_open {
            let _ = runtime.change_document_in_background(
                uri.clone(),
                language,
                snapshot,
                version,
                generation,
                move |result| {
                    let _ = sender.send(result);
                },
            );
        } else {
            let _ = runtime.open_document_in_background(
                uri.clone(),
                language,
                snapshot,
                version,
                generation,
                move |result| {
                    let _ = sender.send(result);
                },
            );
        }
        cx.spawn(async move |this, cx| {
            let result = receiver.await.unwrap_or_else(|_| {
                Err(labonair_editor::LanguageServiceError::ProviderFailed(
                    "language-service synchronization was cancelled".into(),
                ))
            });
            let _ = this.update(cx, |this, cx| {
                if this.lsp.uri.as_deref() != Some(uri.as_str())
                    || this.lsp.generation != generation
                {
                    return;
                }
                if let Err(error) = result {
                    this.lsp.snapshot = runtime.snapshot(this.doc.language, version, generation);
                    notify(cx, "Language service", &error.to_string());
                } else {
                    this.lsp.snapshot = runtime.snapshot(this.doc.language, version, generation);
                    this.request_language_service(LanguageServiceRequest::Diagnostics, cx);
                    if this.lsp.snapshot.source == LanguageServiceRuntimeSource::LocalProcess
                        && this.lsp.snapshot.capabilities.folding_ranges
                    {
                        this.request_language_service(LanguageServiceRequest::FoldingRanges, cx);
                    }
                    if this.lsp.snapshot.source == LanguageServiceRuntimeSource::LocalProcess
                        && this.lsp.snapshot.capabilities.document_symbols
                    {
                        this.request_language_service(LanguageServiceRequest::DocumentSymbols, cx);
                    }
                    if this.code_lens_enabled()
                        && this.lsp.snapshot.capabilities.code_lens
                        && this.lsp.snapshot.capabilities.execute_command
                    {
                        this.request_code_lenses(cx);
                    }
                    if this.lsp.snapshot.capabilities.document_links {
                        this.request_document_links(cx);
                    }
                    if this.prefs.lsp_document_colors() != EditorDocumentColorMode::Off
                        && this.lsp.snapshot.capabilities.document_colors
                    {
                        this.request_language_service(LanguageServiceRequest::DocumentColors, cx);
                    }
                    this.schedule_inlay_hints(this.prefs.inlay_edit_debounce_ms(), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Dispatch any Editor language-service request without blocking GPUI.
    pub(crate) fn request_language_service(
        &mut self,
        request: LanguageServiceRequest,
        cx: &mut Context<Self>,
    ) {
        let request_range = match &request {
            LanguageServiceRequest::InlayHints { range } => Some(*range),
            _ => None,
        };
        let (slot, request_position) = match &request {
            LanguageServiceRequest::Completion { position, .. } => {
                (LanguageServiceRequestSlot::Completion, Some(*position))
            }
            LanguageServiceRequest::SignatureHelp { position, .. } => {
                (LanguageServiceRequestSlot::SignatureHelp, Some(*position))
            }
            LanguageServiceRequest::Definition { position }
            | LanguageServiceRequest::Declaration { position }
            | LanguageServiceRequest::Implementation { position }
            | LanguageServiceRequest::References { position } => {
                (LanguageServiceRequestSlot::Navigation, Some(*position))
            }
            LanguageServiceRequest::WorkspaceSymbols { .. } => {
                (LanguageServiceRequestSlot::WorkspaceSymbols, None)
            }
            LanguageServiceRequest::TypeDefinition { position } => {
                (LanguageServiceRequestSlot::TypeDefinition, Some(*position))
            }
            LanguageServiceRequest::PrepareCallHierarchy { position } => {
                (LanguageServiceRequestSlot::CallHierarchy, Some(*position))
            }
            LanguageServiceRequest::IncomingCalls { .. }
            | LanguageServiceRequest::OutgoingCalls { .. } => {
                (LanguageServiceRequestSlot::CallHierarchy, None)
            }
            LanguageServiceRequest::CodeLenses
            | LanguageServiceRequest::ResolveCodeLens { .. }
            | LanguageServiceRequest::ExecuteCommand { .. } => {
                (LanguageServiceRequestSlot::CodeLens, None)
            }
            LanguageServiceRequest::DocumentLinks
            | LanguageServiceRequest::ResolveDocumentLink { .. } => {
                (LanguageServiceRequestSlot::DocumentLinks, None)
            }
            LanguageServiceRequest::InlayHints { .. } => {
                (LanguageServiceRequestSlot::InlayHints, None)
            }
            LanguageServiceRequest::FoldingRanges => {
                (LanguageServiceRequestSlot::FoldingRanges, None)
            }
            _ => (LanguageServiceRequestSlot::Other, None),
        };
        self.lsp.request_serial = self.lsp.request_serial.saturating_add(1);
        let request_serial = self.lsp.request_serial;
        match slot {
            LanguageServiceRequestSlot::Completion => {
                self.lsp.completion_request_serial = Some(request_serial);
                self.lsp.completion_position = request_position;
            }
            LanguageServiceRequestSlot::SignatureHelp => {
                self.lsp.signature_help_request_serial = Some(request_serial);
                self.lsp.signature_help_position = request_position;
            }
            LanguageServiceRequestSlot::Navigation | LanguageServiceRequestSlot::TypeDefinition => {
                self.lsp.navigation_request_serial = Some(request_serial);
                self.lsp.navigation_position = request_position;
            }
            LanguageServiceRequestSlot::WorkspaceSymbols => {
                self.lsp.workspace_symbols_request_serial = Some(request_serial);
            }
            LanguageServiceRequestSlot::InlayHints => {
                self.lsp.inlay_hints_request_serial = Some(request_serial);
                self.lsp.inlay_hints_request_range = request_range;
            }
            LanguageServiceRequestSlot::FoldingRanges => {
                self.lsp.folding_ranges_request_serial = Some(request_serial);
            }
            LanguageServiceRequestSlot::CallHierarchy => {
                self.lsp.call_hierarchy_request_serial = Some(request_serial);
            }
            LanguageServiceRequestSlot::CodeLens => {
                self.lsp.code_lens_request_serial = Some(request_serial);
            }
            LanguageServiceRequestSlot::DocumentLinks => {
                self.lsp.document_link_request_serial = Some(request_serial);
            }
            LanguageServiceRequestSlot::Other => {}
        }
        let snapshot = self.doc.snapshot();
        let version = DocumentVersion::from_revision(snapshot.revision());
        let generation = self.lsp.generation;
        let input = LocalLanguageServiceRequest {
            uri: self.language_service_uri(),
            snapshot,
            version,
            generation,
            request,
            cancellation: CancellationToken::default(),
        };
        let (sender, receiver) = tokio::sync::oneshot::channel::<LanguageServiceResult>();
        let runtime = self.lsp.runtime.clone();
        let _ = runtime.request_in_background(
            LanguageId::new(self.doc.language),
            input,
            move |result| {
                let _ = sender.send(result);
            },
        );
        let weak = cx.weak_entity();
        cx.spawn(async move |_this, cx| {
            let Ok(result) = receiver.await else { return };
            let _ = weak.update(cx, |this, cx| {
                if this.lsp.generation != result.generation
                    || this.editor_revision().value() != result.version.value()
                    || !this.is_current_language_service_request(
                        slot,
                        request_serial,
                        request_position,
                    )
                {
                    return;
                }
                let response = result.response.clone();
                let accepted = this.lsp.state.apply(result);
                if accepted
                    || (response.is_err()
                        && (matches!(
                            slot,
                            LanguageServiceRequestSlot::Completion
                                | LanguageServiceRequestSlot::SignatureHelp
                                | LanguageServiceRequestSlot::TypeDefinition
                                | LanguageServiceRequestSlot::WorkspaceSymbols
                                | LanguageServiceRequestSlot::CallHierarchy
                                | LanguageServiceRequestSlot::CodeLens
                                | LanguageServiceRequestSlot::DocumentLinks
                        ) || this.lsp.format_on_save_in_flight))
                {
                    this.apply_language_service_response(response, slot, cx);
                    this.lsp.snapshot = runtime.snapshot(this.doc.language, version, generation);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn is_current_language_service_request(
        &self,
        slot: LanguageServiceRequestSlot,
        request_serial: u64,
        request_position: Option<LspPosition>,
    ) -> bool {
        match slot {
            LanguageServiceRequestSlot::Other => true,
            LanguageServiceRequestSlot::Completion => {
                self.lsp.completion_request_serial == Some(request_serial)
                    && self.lsp.completion_position == request_position
                    && request_position
                        .is_some_and(|position| self.current_lsp_position() == position)
            }
            LanguageServiceRequestSlot::SignatureHelp => {
                self.lsp.signature_help_request_serial == Some(request_serial)
                    && self.lsp.signature_help_position == request_position
                    && request_position
                        .is_some_and(|position| self.current_lsp_position() == position)
            }
            LanguageServiceRequestSlot::Navigation | LanguageServiceRequestSlot::TypeDefinition => {
                self.lsp.navigation_request_serial == Some(request_serial)
                    && self.lsp.navigation_position == request_position
                    && request_position
                        .is_some_and(|position| self.current_lsp_position() == position)
            }
            LanguageServiceRequestSlot::WorkspaceSymbols => {
                self.lsp.workspace_symbols_request_serial == Some(request_serial)
            }
            LanguageServiceRequestSlot::CallHierarchy => {
                self.lsp.call_hierarchy_request_serial == Some(request_serial)
                    && request_position
                        .is_none_or(|position| self.current_lsp_position() == position)
            }
            LanguageServiceRequestSlot::CodeLens => {
                self.lsp.code_lens_request_serial == Some(request_serial)
            }
            LanguageServiceRequestSlot::DocumentLinks => {
                self.lsp.document_link_request_serial == Some(request_serial)
            }
            LanguageServiceRequestSlot::InlayHints => {
                self.lsp.inlay_hints_request_serial == Some(request_serial)
                    && self.lsp.inlay_hints_request_range == Some(self.visible_inlay_range())
            }
            LanguageServiceRequestSlot::FoldingRanges => {
                self.lsp.folding_ranges_request_serial == Some(request_serial)
            }
        }
    }

    pub(super) fn request_language_edit(
        &mut self,
        request: LanguageServiceEditRequest,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.doc.snapshot();
        let version = DocumentVersion::from_revision(snapshot.revision());
        let generation = self.lsp.generation;
        let runtime = self.lsp.runtime.clone();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = runtime.request_edit_in_background(
            labonair_editor::BackgroundEditRequest {
                uri: self.language_service_uri(),
                language: LanguageId::new(self.doc.language),
                snapshot,
                version,
                generation,
                request,
                cancellation: CancellationToken::default(),
            },
            move |result| {
                let _ = sender.send(result);
            },
        );
        let weak = cx.weak_entity();
        cx.spawn(async move |_this, cx| {
            let Ok(result) = receiver.await else { return };
            let _ = weak.update(cx, |this, cx| {
                if this.lsp.generation != result.generation
                    || this.editor_revision().value() != result.version.value()
                {
                    return;
                }
                match result.response {
                    Ok(LanguageServiceEditResponse::Formatting(edits))
                    | Ok(LanguageServiceEditResponse::OrganizeImports(edits)) => {
                        if edits.is_empty() {
                            notify_info(cx, "Editor", "No changes are needed here.");
                        } else {
                            this.apply_service_edits(edits, cx);
                        }
                    }
                    Err(error) => notify(cx, "Editor operation unavailable", &error.to_string()),
                }
            });
        })
        .detach();
    }

    pub(super) fn apply_language_service_response(
        &mut self,
        response: Result<LanguageServiceResponse, labonair_editor::LanguageServiceError>,
        slot: LanguageServiceRequestSlot,
        cx: &mut Context<Self>,
    ) {
        let Ok(response) = response else {
            if slot == LanguageServiceRequestSlot::Completion {
                self.dismiss_completion();
            }
            if slot == LanguageServiceRequestSlot::SignatureHelp {
                self.lsp.state.clear_signature_help();
                self.lsp.signature_help_state = match &response {
                    Err(labonair_editor::LanguageServiceError::UnsupportedCapability(_))
                    | Err(labonair_editor::LanguageServiceError::UnsupportedLanguage(_)) => {
                        SignatureHelpUiState::Unavailable(response_error_text(&response))
                    }
                    Err(_) => SignatureHelpUiState::Error(response_error_text(&response)),
                    Ok(_) => SignatureHelpUiState::Hidden,
                };
            }
            if self.lsp.format_on_save_in_flight {
                // Keep the one-shot guard set while re-entering `save`; the
                // fallback write must not start an endless format request.
                let intent = self
                    .lsp
                    .save_intent_after_format
                    .unwrap_or(SaveIntent::Normal);
                notify_info(
                    cx,
                    "Format on save",
                    "The language service could not format this document; saving the current text.",
                );
                self.save_with_intent(intent, cx);
            } else if slot == LanguageServiceRequestSlot::TypeDefinition {
                notify(
                    cx,
                    "Type Definition unavailable",
                    &response_error_text(&response),
                );
            } else if slot == LanguageServiceRequestSlot::Navigation {
                self.lsp.navigation_results = None;
                notify(
                    cx,
                    &self.lsp.navigation_results_title,
                    &response_error_text(&response),
                );
                cx.notify();
            } else if slot == LanguageServiceRequestSlot::WorkspaceSymbols {
                self.lsp.workspace_symbols_request_serial = None;
                self.lsp.navigation_results = None;
                notify(
                    cx,
                    "Workspace Symbols unavailable",
                    &response_error_text(&response),
                );
                cx.notify();
            } else if slot == LanguageServiceRequestSlot::FoldingRanges {
                self.server_fold_ranges.clear();
                cx.notify();
            } else if slot == LanguageServiceRequestSlot::CallHierarchy {
                self.lsp.call_hierarchy_loading = false;
                notify(
                    cx,
                    "Call hierarchy unavailable",
                    &response_error_text(&response),
                );
                cx.notify();
            } else if slot == LanguageServiceRequestSlot::CodeLens {
                self.lsp.code_lenses.clear();
                notify(cx, "Code Lens unavailable", &response_error_text(&response));
                cx.notify();
            } else if slot == LanguageServiceRequestSlot::DocumentLinks {
                self.lsp.document_links.clear();
                cx.notify();
            }
            return;
        };
        match response {
            LanguageServiceResponse::Diagnostics(_) => {
                self.lsp.diagnostics_revision = Some(self.editor_revision());
                if let (Some(path), Some(uri)) = (self.doc.path.clone(), self.lsp.uri.clone()) {
                    self.lsp.diagnostic_registry.update_document(
                        path,
                        uri,
                        self.lsp.state.snapshot().diagnostics,
                    );
                    cx.emit(EditorEvent::ProjectDiagnosticsChanged);
                }
                self.schedule_error_lens(cx);
            }
            LanguageServiceResponse::Definition(targets)
            | LanguageServiceResponse::TypeDefinition(targets) => {
                self.present_navigation_results(targets, self.lsp.navigation_result_direct, cx);
            }
            LanguageServiceResponse::References(targets) => {
                self.present_navigation_results(targets, false, cx);
            }
            LanguageServiceResponse::WorkspaceSymbols(targets) => {
                self.lsp.workspace_symbols_request_serial = None;
                self.present_navigation_results(targets, false, cx);
            }
            LanguageServiceResponse::CallHierarchyItems(items) => {
                let Some(item) = items.into_iter().next() else {
                    self.lsp.call_hierarchy_root = None;
                    self.lsp.call_hierarchy_loading = false;
                    notify_info(cx, "Call hierarchy", "No callable symbol was found here.");
                    cx.notify();
                    return;
                };
                self.lsp.call_hierarchy_root = Some(item.clone());
                self.lsp.call_hierarchy_direction = CallHierarchyDirection::Incoming;
                self.lsp.call_hierarchy_loading = true;
                self.request_language_service(LanguageServiceRequest::IncomingCalls { item }, cx);
            }
            LanguageServiceResponse::CallHierarchyCalls(calls) => {
                self.lsp.call_hierarchy_calls = calls;
                self.lsp.call_hierarchy_loading = false;
                cx.notify();
            }
            LanguageServiceResponse::CodeLenses(lenses) => {
                self.lsp.code_lenses = if self.code_lens_enabled() {
                    lenses
                        .into_iter()
                        .filter(|lens| lens.command.is_some())
                        .collect()
                } else {
                    Vec::new()
                };
                cx.notify();
            }
            LanguageServiceResponse::DocumentLinks(links) => {
                self.lsp.document_links = links
                    .into_iter()
                    .filter(|link| link.target.is_some())
                    .collect();
                cx.notify();
            }
            LanguageServiceResponse::Formatting(edits) => {
                let save_after_format = self.lsp.format_on_save_in_flight;
                let intent = self
                    .lsp
                    .save_intent_after_format
                    .unwrap_or(SaveIntent::Normal);
                self.apply_service_edits(edits, cx);
                if save_after_format {
                    // Re-enter save once with the formatting result already
                    // applied. `save` clears this guard before writing.
                    self.save_with_intent(intent, cx);
                }
            }
            LanguageServiceResponse::CodeActions(actions) if actions.len() == 1 => {
                self.apply_service_edits(actions[0].edits.clone(), cx);
            }
            LanguageServiceResponse::CodeActions(actions) => {
                if actions.is_empty() {
                    notify_info(cx, "Code actions", "No code actions are available here.");
                } else {
                    self.lsp.code_actions = Some(actions);
                    cx.notify();
                }
            }
            LanguageServiceResponse::Rename(edits) if edits.is_empty() => {
                notify_info(cx, "Rename", "No rename edits are available here.");
            }
            LanguageServiceResponse::Rename(edits) => {
                self.apply_service_edits(edits, cx);
            }
            LanguageServiceResponse::Completion(list) if list.items.is_empty() => {
                self.lsp.completion_visible = false;
                self.lsp.completion_selected = 0;
                notify_info(cx, "Completion", "No completion items are available here.");
            }
            LanguageServiceResponse::Completion(list) => {
                self.lsp.completion_selected = self
                    .lsp
                    .completion_selected
                    .min(list.items.len().min(MAX_COMPLETION_ITEMS).saturating_sub(1));
                self.lsp.completion_visible = true;
                cx.notify();
            }
            LanguageServiceResponse::SignatureHelp(Some(_)) => {
                self.lsp.signature_help_state = SignatureHelpUiState::Ready;
                cx.notify();
            }
            LanguageServiceResponse::SignatureHelp(None) => {
                self.lsp.signature_help_state = SignatureHelpUiState::Empty;
                cx.notify();
            }
            LanguageServiceResponse::FoldingRanges(ranges) => {
                self.server_fold_ranges = fold_ranges_from_lsp(&ranges, &self.doc.snapshot());
                cx.notify();
            }
            _ => {}
        }
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Language-service session of one editor: document sync, requests,
//! responses and their revision-safe projection.

use super::*;

mod local_server;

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

pub(super) const MAX_COMPLETION_ITEMS: usize = 50;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SignatureHelpUiState {
    Hidden,
    Loading,
    Ready,
    Empty,
    Unavailable(String),
    Error(String),
}

pub(super) fn next_completion_selection(current: usize, item_count: usize, delta: isize) -> usize {
    if item_count == 0 {
        return 0;
    }
    let current = current.min(item_count - 1) as isize;
    (current + delta).rem_euclid(item_count as isize) as usize
}

pub(super) fn signature_help_render_eligible(
    state: &LanguageServiceSnapshot,
    status: &SignatureHelpUiState,
    requested_position: Option<LspPosition>,
    current_position: LspPosition,
    current_version: DocumentVersion,
    current_generation: u64,
) -> bool {
    !matches!(status, SignatureHelpUiState::Hidden)
        && requested_position == Some(current_position)
        && state.version == current_version
        && state.generation == current_generation
}

pub(super) fn response_error_text(
    response: &Result<LanguageServiceResponse, labonair_editor::LanguageServiceError>,
) -> String {
    response
        .as_ref()
        .err()
        .map(ToString::to_string)
        .unwrap_or_else(|| "language service returned an invalid response".to_string())
}

pub(super) fn language_service_controls_available(
    snapshot: &LanguageServiceRuntimeSnapshot,
) -> bool {
    snapshot.source == LanguageServiceRuntimeSource::LocalProcess
        && !matches!(
            snapshot.status,
            LanguageServiceRuntimeStatus::Disabled | LanguageServiceRuntimeStatus::Unsupported
        )
}

pub(super) fn language_service_status_label(status: LanguageServiceRuntimeStatus) -> &'static str {
    match status {
        LanguageServiceRuntimeStatus::Disabled => "Disabled",
        LanguageServiceRuntimeStatus::Starting => "Starting",
        LanguageServiceRuntimeStatus::Running => "Running",
        LanguageServiceRuntimeStatus::Crashed => "Crashed",
        LanguageServiceRuntimeStatus::Fallback => "Stopped",
        LanguageServiceRuntimeStatus::Unsupported => "Unsupported",
    }
}

pub(super) fn diagnostic_at_position<'a>(
    diagnostics: &'a [labonair_editor::Diagnostic],
    snapshot: &labonair_editor::BufferSnapshot,
    position: Position,
    maximum: EditorDiagnosticMaxSeverity,
) -> Option<&'a labonair_editor::Diagnostic> {
    let offset = snapshot.position_to_byte(position);
    diagnostics
        .iter()
        .filter(|diagnostic| scrollbar_shows_diagnostic(diagnostic.severity, maximum))
        .filter(|diagnostic| {
            let range = diagnostic.range.to_text_range(snapshot);
            range.start <= offset && offset <= range.end
        })
        .min_by_key(|diagnostic| {
            let range = diagnostic.range.to_text_range(snapshot);
            (diagnostic.severity, range.end.saturating_sub(range.start))
        })
}

pub(super) fn document_link_at_position<'a>(
    links: &'a [DocumentLink],
    snapshot: &BufferSnapshot,
    position: Position,
) -> Option<&'a DocumentLink> {
    let offset = snapshot.position_to_byte(position);
    links.iter().find(|link| {
        let range = link.range.to_text_range(snapshot);
        range.start <= offset && offset < range.end
    })
}

pub(super) fn error_lens_for_line(
    diagnostics: &[labonair_editor::Diagnostic],
    line: usize,
    maximum: EditorDiagnosticMaxSeverity,
) -> Option<(
    labonair_editor::language_services::DiagnosticSeverity,
    String,
)> {
    let diagnostic = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.range.start.line == line
                && scrollbar_shows_diagnostic(diagnostic.severity, maximum)
        })
        .min_by_key(|diagnostic| diagnostic.severity)?;
    let message = diagnostic
        .message
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!message.is_empty()).then_some((diagnostic.severity, message))
}

pub(super) fn navigation_target_label(target: &NavigationTarget) -> String {
    let file = target
        .uri
        .as_deref()
        .and_then(|uri| uri.rsplit('/').next())
        .unwrap_or("Current file");
    let position = target.selection_range.start;
    format!(
        "{} · {}:{}:{}",
        target.name,
        file,
        position.line.saturating_add(1),
        position.character.saturating_add(1)
    )
}

pub(super) fn diagnostic_hover_text(diagnostic: &labonair_editor::Diagnostic) -> String {
    let severity = match diagnostic.severity {
        labonair_editor::language_services::DiagnosticSeverity::Error => "Error",
        labonair_editor::language_services::DiagnosticSeverity::Warning => "Warning",
        labonair_editor::language_services::DiagnosticSeverity::Information => "Information",
        labonair_editor::language_services::DiagnosticSeverity::Hint => "Hint",
    };
    let code = diagnostic
        .code
        .as_deref()
        .map(|code| format!(" ({code})"))
        .unwrap_or_default();
    format!(
        "{severity}{code}: {}\n{}",
        diagnostic.message,
        diagnostic.source.as_str()
    )
}

pub(super) fn document_color_at_position(
    colors: &[DocumentColor],
    snapshot: &labonair_editor::BufferSnapshot,
    position: Position,
) -> Option<DocumentColorValue> {
    let offset = snapshot.position_to_byte(position);
    colors.iter().find_map(|color| {
        let range = color.range.to_text_range(snapshot);
        (range.start <= offset && offset <= range.end).then_some(color.color)
    })
}

pub(super) fn document_color_hover_text(color: DocumentColorValue) -> String {
    if color.alpha == u8::MAX {
        format!("#{:02X}{:02X}{:02X}", color.red, color.green, color.blue)
    } else {
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            color.red, color.green, color.blue, color.alpha
        )
    }
}

pub(super) fn diagnostic_error_warning_counts(
    diagnostics: &[labonair_editor::Diagnostic],
) -> (usize, usize) {
    use labonair_editor::language_services::DiagnosticSeverity;

    diagnostics
        .iter()
        .fold((0, 0), |(errors, warnings), diagnostic| {
            match diagnostic.severity {
                DiagnosticSeverity::Error => (errors + 1, warnings),
                DiagnosticSeverity::Warning => (errors, warnings + 1),
                DiagnosticSeverity::Information | DiagnosticSeverity::Hint => (errors, warnings),
            }
        })
}

pub(super) fn project_diagnostic_error_warning_counts(
    registry: &ProjectDiagnosticRegistry,
) -> (usize, usize) {
    let diagnostics = registry
        .snapshot()
        .into_iter()
        .map(|row| row.diagnostic)
        .collect::<Vec<_>>();
    diagnostic_error_warning_counts(&diagnostics)
}

pub(super) fn diagnostic_menu_labels(
    diagnostic: &labonair_editor::Diagnostic,
    snapshot: &BufferSnapshot,
) -> (String, String) {
    use labonair_editor::language_services::DiagnosticSeverity;

    let position = diagnostic.range.start.to_position(snapshot);
    let severity = match diagnostic.severity {
        DiagnosticSeverity::Error => "Error",
        DiagnosticSeverity::Warning => "Warning",
        DiagnosticSeverity::Information => "Information",
        DiagnosticSeverity::Hint => "Hint",
    };
    let label = format!("{}:{} · {severity}", position.line + 1, position.column + 1);
    let detail = diagnostic
        .code
        .as_deref()
        .map(|code| format!("{code}: {}", diagnostic.message))
        .unwrap_or_else(|| diagnostic.message.clone())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (label, detail)
}

pub(super) fn completion_kind_label(kind: labonair_editor::CompletionKind) -> &'static str {
    match kind {
        labonair_editor::CompletionKind::Keyword => "keyword",
        labonair_editor::CompletionKind::Function => "function",
        labonair_editor::CompletionKind::Variable => "variable",
        labonair_editor::CompletionKind::Type => "type",
        labonair_editor::CompletionKind::Field => "field",
        labonair_editor::CompletionKind::Snippet => "snippet",
        labonair_editor::CompletionKind::Text => "text",
    }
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

pub(super) fn inlay_hint_tooltip_at_position<'a>(
    hints: &'a [InlayHint],
    snapshot: &labonair_editor::BufferSnapshot,
    position: Position,
    kind_visible: impl Fn(InlayHintKind) -> bool,
) -> Option<&'a str> {
    hints
        .iter()
        .filter(|hint| kind_visible(hint.kind))
        .find_map(|hint| {
            (hint.position.to_position(snapshot) == position)
                .then_some(hint.tooltip.as_deref())
                .flatten()
        })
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

    pub(super) fn start_call_hierarchy(&mut self, cx: &mut Context<Self>) {
        self.lsp.call_hierarchy_open = true;
        self.lsp.call_hierarchy_loading = true;
        self.lsp.call_hierarchy_root = None;
        self.lsp.call_hierarchy_calls.clear();
        self.lsp.call_hierarchy_direction = CallHierarchyDirection::Incoming;
        self.request_language_service(
            LanguageServiceRequest::PrepareCallHierarchy {
                position: self.current_lsp_position(),
            },
            cx,
        );
        cx.notify();
    }

    pub(super) fn request_navigation(
        &mut self,
        request: LanguageServiceRequest,
        title: &str,
        direct_single_result: bool,
        cx: &mut Context<Self>,
    ) {
        self.lsp.workspace_symbols_request_serial = None;
        self.lsp.navigation_results = None;
        self.lsp.project_diagnostics = None;
        self.lsp.navigation_results_title = title.to_string();
        self.lsp.navigation_results_selected = 0;
        self.lsp.navigation_result_direct = direct_single_result;
        self.request_language_service(request, cx);
    }

    pub(super) fn execute_code_lens(
        &mut self,
        command: LanguageServiceCommand,
        cx: &mut Context<Self>,
    ) {
        self.request_language_service(
            LanguageServiceRequest::ExecuteCommand {
                command: command.command,
                arguments: command.arguments,
            },
            cx,
        );
    }

    pub(super) fn toggle_call_hierarchy_direction(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.lsp.call_hierarchy_root.clone() else {
            self.start_call_hierarchy(cx);
            return;
        };
        self.lsp.call_hierarchy_direction = match self.lsp.call_hierarchy_direction {
            CallHierarchyDirection::Incoming => CallHierarchyDirection::Outgoing,
            CallHierarchyDirection::Outgoing => CallHierarchyDirection::Incoming,
        };
        self.lsp.call_hierarchy_open = true;
        self.lsp.call_hierarchy_loading = true;
        self.lsp.call_hierarchy_calls.clear();
        let request = match self.lsp.call_hierarchy_direction {
            CallHierarchyDirection::Incoming => LanguageServiceRequest::IncomingCalls { item },
            CallHierarchyDirection::Outgoing => LanguageServiceRequest::OutgoingCalls { item },
        };
        self.request_language_service(request, cx);
        cx.notify();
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

    pub(super) fn show_diagnostics(&mut self, cx: &mut Context<Self>) {
        let diagnostics = self
            .lsp
            .diagnostic_registry
            .snapshot()
            .into_iter()
            .map(|row| {
                let severity = row.diagnostic.severity;
                let severity_name = match severity {
                    labonair_editor::DiagnosticSeverity::Error => "Error",
                    labonair_editor::DiagnosticSeverity::Warning => "Warning",
                    labonair_editor::DiagnosticSeverity::Information => "Information",
                    labonair_editor::DiagnosticSeverity::Hint => "Hint",
                };
                ProjectDiagnosticResult {
                    severity,
                    target: NavigationTarget {
                        name: format!("{severity_name}: {}", row.diagnostic.message),
                        uri: Some(row.uri),
                        range: row.diagnostic.range,
                        selection_range: row.diagnostic.range,
                    },
                }
            })
            .collect::<Vec<_>>();
        if diagnostics.is_empty() {
            notify_info(
                cx,
                "Project Diagnostics",
                "No problems in open editor buffers.",
            );
            return;
        }
        self.lsp.project_diagnostics = Some(diagnostics);
        self.lsp.project_diagnostics_show_warnings = true;
        self.lsp.navigation_results_title = "Project Diagnostics".into();
        self.lsp.navigation_result_direct = false;
        self.lsp.navigation_results_selected = 0;
        self.refresh_visible_project_diagnostics();
        cx.notify();
    }

    pub(super) fn refresh_visible_project_diagnostics(&mut self) {
        let Some(diagnostics) = self.lsp.project_diagnostics.as_ref() else {
            return;
        };
        let targets = diagnostics
            .iter()
            .filter(|result| {
                self.lsp.project_diagnostics_show_warnings
                    || result.severity != labonair_editor::DiagnosticSeverity::Warning
            })
            .map(|result| result.target.clone())
            .collect::<Vec<_>>();
        self.lsp.navigation_results_selected = self
            .lsp
            .navigation_results_selected
            .min(targets.len().saturating_sub(1));
        self.lsp.navigation_results = Some(targets);
    }

    pub(super) fn toggle_project_diagnostic_warnings(&mut self, cx: &mut Context<Self>) {
        if self.lsp.project_diagnostics.is_none() {
            return;
        }
        self.lsp.project_diagnostics_show_warnings = !self.lsp.project_diagnostics_show_warnings;
        self.lsp.navigation_results_selected = 0;
        self.refresh_visible_project_diagnostics();
        cx.notify();
    }

    pub(super) fn request_project_diagnostic_refresh(&mut self, cx: &mut Context<Self>) {
        if self.lsp.project_diagnostics.is_some() {
            cx.emit(EditorEvent::ProjectDiagnosticsRefreshRequested);
        }
    }

    /// Re-run the diagnostic request for this open document. Pull-capable
    /// language servers fetch a fresh result; push-only servers continue to
    /// update the shared registry from their normal publish notifications.
    pub fn refresh_project_diagnostics(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.lsp.open || self.lsp.uri.is_none() {
            return false;
        }
        self.request_language_service(LanguageServiceRequest::Diagnostics, cx);
        true
    }

    pub(super) fn navigate_diagnostic(&mut self, forward: bool, cx: &mut Context<Self>) {
        let diagnostics = self
            .lsp
            .state
            .snapshot()
            .diagnostics
            .into_iter()
            .filter(|diagnostic| {
                scrollbar_shows_diagnostic(
                    diagnostic.severity,
                    self.prefs.diagnostics_max_severity(),
                )
            })
            .collect::<Vec<_>>();
        if diagnostics.is_empty() {
            notify_info(
                cx,
                "Editor diagnostics",
                "No diagnostics for the current document.",
            );
            return;
        }
        if forward {
            self.lsp.diagnostic_index = (self.lsp.diagnostic_index + 1) % diagnostics.len();
        } else if self.lsp.diagnostic_index == 0 {
            self.lsp.diagnostic_index = diagnostics.len() - 1;
        } else {
            self.lsp.diagnostic_index -= 1;
        }
        let position = diagnostics[self.lsp.diagnostic_index]
            .range
            .start
            .to_position(&self.doc.snapshot());
        self.doc.set_caret(position, false);
        self.ensure_cursor_visible(cx);
        cx.emit(EditorEvent::Changed);
        cx.notify();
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

    pub(super) fn present_navigation_results(
        &mut self,
        targets: Vec<NavigationTarget>,
        direct_single_result: bool,
        cx: &mut Context<Self>,
    ) {
        self.lsp.project_diagnostics = None;
        if targets.is_empty() {
            self.lsp.navigation_results = None;
            notify_info(
                cx,
                &self.lsp.navigation_results_title,
                "No locations were found.",
            );
            return;
        }
        if direct_single_result && targets.len() == 1 {
            let target = &targets[0];
            let is_current_document = target
                .uri
                .as_deref()
                .is_none_or(|uri| self.lsp.uri.as_deref() == Some(uri));
            if is_current_document {
                self.goto_lsp_position(target.selection_range.start, cx);
                return;
            }
        }
        self.lsp.navigation_results_selected = 0;
        self.lsp.navigation_results = Some(targets);
        cx.notify();
    }

    pub(super) fn move_navigation_result_selection(
        &mut self,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let Some(targets) = &self.lsp.navigation_results else {
            return;
        };
        if targets.is_empty() {
            return;
        }
        let count = targets.len();
        self.lsp.navigation_results_selected = if delta < 0 {
            if self.lsp.navigation_results_selected == 0 {
                count - 1
            } else {
                self.lsp.navigation_results_selected - 1
            }
        } else {
            (self.lsp.navigation_results_selected + 1) % count
        };
        cx.notify();
    }

    pub(super) fn select_navigation_result(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self
            .lsp
            .navigation_results
            .as_ref()
            .and_then(|targets| targets.get(index))
            .cloned()
        else {
            return;
        };
        self.lsp.navigation_results = None;
        self.lsp.project_diagnostics = None;
        let target_uri = target.uri.clone().or_else(|| self.lsp.uri.clone());
        if target_uri.as_deref() == self.lsp.uri.as_deref() {
            self.goto_lsp_position(target.selection_range.start, cx);
        } else if let (Some(uri), Some(navigate)) =
            (target_uri, self.lsp.call_hierarchy_navigator.clone())
        {
            navigate(uri, target.selection_range.start, window, cx);
        } else {
            notify_info(
                cx,
                &self.lsp.navigation_results_title,
                "This location cannot be opened from the current workspace.",
            );
        }
        cx.notify();
    }

    pub(super) fn completion_range(&self, snapshot: &labonair_editor::BufferSnapshot) -> TextRange {
        let line = snapshot.line(self.doc.cursor.line);
        let chars = line.chars().collect::<Vec<_>>();
        let end = self.doc.cursor.column.min(chars.len());
        let start = chars[..end]
            .iter()
            .rposition(|ch| !(ch.is_alphanumeric() || *ch == '_'))
            .map_or(0, |index| index + 1);
        TextRange::new(
            snapshot.position_to_byte(Position::new(self.doc.cursor.line, start)),
            snapshot.position_to_byte(Position::new(self.doc.cursor.line, end)),
        )
    }

    pub(super) fn parse_completion_snippet(&self, template: &str) -> SnippetSession {
        let snapshot = self.doc.snapshot();
        let cursor = self.doc.cursor;
        let line = snapshot.line(cursor.line).to_owned();
        let current_word = word_at_cursor(&line, cursor.column).unwrap_or_default();
        let selected_text = self.doc.selected_text().unwrap_or_default();
        let file_path = self.doc.file_path().map(std::path::Path::to_path_buf);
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

    pub(super) fn signature_help_trigger(&self) -> Option<char> {
        let line = self.doc.snapshot().line(self.doc.cursor.line);
        line.chars()
            .nth(self.doc.cursor.column.saturating_sub(1))
            .filter(|character| matches!(character, '(' | ','))
    }

    pub(super) fn request_signature_help(&mut self, trigger: Option<char>, cx: &mut Context<Self>) {
        if !self.lsp.open {
            self.lsp.signature_help_state = SignatureHelpUiState::Unavailable(
                "No language service is active for this document.".to_string(),
            );
            self.lsp.signature_help_position = None;
            cx.notify();
            return;
        }
        let position = self.current_lsp_position();
        self.lsp.signature_help_state = SignatureHelpUiState::Loading;
        self.lsp.signature_help_position = Some(position);
        self.request_language_service(
            LanguageServiceRequest::SignatureHelp { position, trigger },
            cx,
        );
    }

    pub(super) fn move_completion_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let item_count = self
            .lsp
            .state
            .snapshot()
            .completion
            .map(|list| list.items.len().min(MAX_COMPLETION_ITEMS))
            .unwrap_or(0);
        if item_count == 0 {
            return;
        }
        self.lsp.completion_selected =
            next_completion_selection(self.lsp.completion_selected, item_count, delta);
        cx.notify();
    }

    pub(super) fn dismiss_completion(&mut self) {
        self.lsp.completion_visible = false;
        self.lsp.completion_selected = 0;
        self.lsp.completion_request_serial = None;
        self.lsp.completion_position = None;
    }

    pub(super) fn dismiss_language_popovers(&mut self) {
        self.dismiss_completion();
        self.lsp.signature_help_state = SignatureHelpUiState::Hidden;
        self.lsp.signature_help_request_serial = None;
        self.lsp.signature_help_position = None;
    }

    pub(super) fn apply_completion_item(&mut self, index: usize, cx: &mut Context<Self>) {
        let state = self.lsp.state.snapshot();
        let current_version = DocumentVersion::from_revision(self.editor_revision());
        if state.version != current_version
            || state.generation != self.lsp.generation
            || self.lsp.completion_position != Some(self.current_lsp_position())
        {
            self.dismiss_completion();
            return;
        }
        let Some(item) = state
            .completion
            .and_then(|list| list.items.get(index).cloned())
        else {
            self.dismiss_completion();
            return;
        };
        let snapshot = self.doc.snapshot();
        let range = if let Some(lsp_range) = item.text_edit_range {
            let range = lsp_range.to_text_range(&snapshot);
            if labonair_editor::LspRange::from_text_range(&snapshot, range) != lsp_range {
                self.dismiss_completion();
                return;
            }
            range
        } else {
            self.completion_range(&snapshot)
        };
        if range.start > range.end || range.end > snapshot.byte_len() {
            self.dismiss_completion();
            return;
        }
        let before = self.editor_revision();
        let dirty_before = self.doc.is_dirty();
        let selections = self.doc.selection_set();
        let applied = if item.text_format == labonair_editor::CompletionTextFormat::Snippet {
            let snippet = self.parse_completion_snippet(&item.insert_text);
            self.doc.apply_snippet(range, snippet)
        } else {
            self.doc.apply_edits(
                vec![Edit::new(range, item.insert_text)],
                selections.clone(),
                labonair_editor::EditSource::Completion,
                Some("Completion".to_string()),
            )
        };
        if applied {
            self.dismiss_completion();
            self.finish_command(before, dirty_before, self.doc.selection_set(), true, cx);
        }
    }

    pub(super) fn apply_code_action(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(action) = self
            .lsp
            .code_actions
            .as_ref()
            .and_then(|actions| actions.get(index))
            .cloned()
        else {
            self.lsp.code_actions = None;
            return;
        };
        self.lsp.code_actions = None;
        self.apply_service_edits(action.edits, cx);
    }

    pub(super) fn schedule_completion(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.completion() {
            return;
        }
        let delay = self.prefs.autocomplete_debounce_ms();
        self.lsp.completion_request = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(u64::from(delay)))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.lsp.completion_request = None;
                this.request_language_service(
                    LanguageServiceRequest::Completion {
                        position: this.current_lsp_position(),
                        trigger: None,
                    },
                    cx,
                );
            });
        }));
    }

    pub(super) fn schedule_inlay_hints(&mut self, delay_ms: u64, cx: &mut Context<Self>) {
        if !self.inlay_hints_enabled()
            || !self.lsp.open
            || !self.lsp.snapshot.capabilities.inlay_hints
        {
            return;
        }
        self.lsp.inlay_hints_request_serial = None;
        self.lsp.inlay_hints_request_range = None;
        self.lsp.inlay_hints_request = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(delay_ms))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.lsp.inlay_hints_request = None;
                this.request_visible_inlay_hints(cx);
            });
        }));
    }

    pub(super) fn request_visible_inlay_hints(&mut self, cx: &mut Context<Self>) {
        if !self.inlay_hints_enabled()
            || !self.lsp.open
            || !self.lsp.snapshot.capabilities.inlay_hints
        {
            return;
        }
        let range = self.visible_inlay_range();
        self.request_language_service(LanguageServiceRequest::InlayHints { range }, cx);
    }

    pub(super) fn visible_inlay_range(&self) -> LspRange {
        let snapshot = self.doc.snapshot();
        let start_line = self.scroll_top.min(snapshot.line_count().saturating_sub(1));
        let end_line = start_line
            .saturating_add(self.visible_rows().max(1))
            .min(snapshot.line_count().saturating_sub(1));
        LspRange {
            start: LspPosition::from_position(&snapshot, Position::new(start_line, 0)),
            end: LspPosition::from_position(
                &snapshot,
                Position::new(end_line, snapshot.line_len(end_line)),
            ),
        }
    }

    /// Debounced hover requests keep pointer movement cheap while exposing
    /// the same typed LSP hover result used by the local process and syntax
    /// fallback providers.
    pub(super) fn schedule_language_hover(&mut self, position: Position, cx: &mut Context<Self>) {
        if !self.prefs.hover() || self.lsp.hover_position == Some(position) {
            return;
        }
        self.lsp.hover_position = Some(position);
        self.lsp.hover_request = None;
        self.lsp.state.clear_hover();
        self.lsp.hover_request = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(450))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.lsp.hover_request = None;
                if this.lsp.hover_position != Some(position) {
                    return;
                }
                let snapshot = this.doc.snapshot();
                this.request_language_service(
                    LanguageServiceRequest::Hover {
                        position: LspPosition::from_position(&snapshot, position),
                    },
                    cx,
                );
            });
        }));
    }

    pub(super) fn schedule_error_lens(&mut self, cx: &mut Context<Self>) {
        self.error_lens_task = None;
        self.error_lens_revision = None;
        if !self.inline_diagnostics_enabled() || !self.diagnostics_enabled() {
            cx.notify();
            return;
        }
        if self.lsp.state.snapshot().diagnostics.is_empty() {
            cx.notify();
            return;
        }

        let revision = self.editor_revision();
        let delay = std::time::Duration::from_millis(self.prefs.error_lens_delay_ms());
        self.error_lens_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(delay).await;
            let _ = view.update(cx, |this, cx| {
                if this.editor_revision() != revision
                    || !this.inline_diagnostics_enabled()
                    || !this.diagnostics_enabled()
                {
                    return;
                }
                this.error_lens_revision = Some(revision);
                this.error_lens_task = None;
                cx.notify();
            });
        }));
    }

    pub(super) fn submit_rename(&mut self, new_name: String, cx: &mut Context<Self>) {
        let new_name = new_name.trim().to_string();
        self.lsp.rename_requested = false;
        self.lsp.rename_input = None;
        if new_name.is_empty() {
            cx.notify();
            return;
        }
        self.request_language_service(
            LanguageServiceRequest::Rename {
                position: self.current_lsp_position(),
                new_name,
            },
            cx,
        );
    }

    pub(super) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.lsp.rename_requested = false;
        self.lsp.rename_input = None;
        cx.notify();
    }

    pub(super) fn submit_workspace_symbol_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.lsp.workspace_symbol_requested = false;
        self.lsp.workspace_symbol_input = None;
        let query = query.trim();
        if query.is_empty() {
            notify_info(
                cx,
                "Workspace Symbols",
                "Enter a symbol name to search the project.",
            );
            cx.notify();
            return;
        }
        self.lsp.navigation_results = None;
        self.lsp.project_diagnostics = None;
        self.lsp.navigation_results_title = "Workspace Symbols".into();
        self.lsp.navigation_results_selected = 0;
        self.lsp.navigation_result_direct = false;
        self.lsp.navigation_request_serial = None;
        self.lsp.navigation_position = None;
        self.request_language_service(
            LanguageServiceRequest::WorkspaceSymbols {
                query: query.to_string(),
            },
            cx,
        );
    }

    pub(super) fn cancel_workspace_symbol_query(&mut self, cx: &mut Context<Self>) {
        self.lsp.workspace_symbol_requested = false;
        self.lsp.workspace_symbol_input = None;
        cx.notify();
    }

    pub(super) fn ensure_rename_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.lsp.rename_requested || self.lsp.rename_input.is_some() {
            return;
        }
        let snapshot = self.doc.snapshot();
        let seed = snapshot.text_range(self.completion_range(&snapshot));
        let input = cx.new(|cx| {
            text_field(window, cx)
                .placeholder("New symbol name")
                .default_value(seed)
        });
        let view = cx.entity();
        window
            .subscribe(&input, cx, move |input, event: &InputEvent, _window, cx| {
                if let InputEvent::PressEnter { secondary: false } = event {
                    let value = input.read(cx).value().to_string();
                    view.update(cx, |this, cx| this.submit_rename(value, cx));
                }
            })
            .detach();
        window.focus(&input.read(cx).focus_handle(cx));
        self.lsp.rename_input = Some(input);
    }

    pub(super) fn ensure_workspace_symbol_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.lsp.workspace_symbol_requested || self.lsp.workspace_symbol_input.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            text_field(window, cx)
                .placeholder("Symbol name")
                .default_value("")
        });
        let view = cx.entity();
        window
            .subscribe(&input, cx, move |input, event: &InputEvent, _window, cx| {
                if let InputEvent::PressEnter { secondary: false } = event {
                    let query = input.read(cx).value().to_string();
                    view.update(cx, |this, cx| {
                        this.submit_workspace_symbol_query(&query, cx)
                    });
                }
            })
            .detach();
        window.focus(&input.read(cx).focus_handle(cx));
        self.lsp.workspace_symbol_input = Some(input);
    }

    pub(super) fn apply_service_edits(&mut self, edits: Vec<Edit>, cx: &mut Context<Self>) {
        if edits.is_empty() {
            return;
        }
        let revision_before = self.editor_revision();
        let dirty_before = self.doc.is_dirty();
        let selections_before = self.doc.selection_set();
        if self.doc.apply_edits(
            edits.clone(),
            selections_before.clone(),
            labonair_editor::EditSource::Format,
            Some("Language service edit".to_string()),
        ) {
            self.finish_command(revision_before, dirty_before, selections_before, true, cx);
        }
    }

    /// Recompute [`Self::hover`] for a mouse position over the text area.
    pub(super) fn update_hover(&mut self, mouse_pos: Point<Pixels>, cx: &mut Context<Self>) {
        let snapshot = self.doc.snapshot();
        let doc_pos = self.position_at(mouse_pos);
        let language_state = self.lsp.state.snapshot();
        let diagnostic_hover = if self.diagnostics_enabled() {
            diagnostic_at_position(
                &language_state.diagnostics,
                &snapshot,
                doc_pos,
                self.prefs.diagnostics_max_severity(),
            )
            .map(diagnostic_hover_text)
        } else {
            None
        };
        let inlay_hover = self
            .inlay_hints_enabled()
            .then(|| {
                inlay_hint_tooltip_at_position(
                    &language_state.inlay_hints,
                    &snapshot,
                    doc_pos,
                    |kind| self.inlay_hint_kind_visible(kind),
                )
                .map(str::to_string)
            })
            .flatten();
        let color_hover = (self.prefs.lsp_document_colors() != EditorDocumentColorMode::Off)
            .then(|| {
                document_color_at_position(&language_state.document_colors, &snapshot, doc_pos)
                    .map(document_color_hover_text)
            })
            .flatten();
        let document_link_hover = self.document_link_at_position(doc_pos).and_then(|link| {
            link.target.as_ref().map(|target| {
                let description = link
                    .tooltip
                    .clone()
                    .unwrap_or_else(|| format!("Open {target}"));
                format!("{description} · Ctrl/Cmd-click to open")
            })
        });
        let next = diagnostic_hover
            .map(|text| (mouse_pos, SharedString::from(text)))
            .or_else(|| inlay_hover.map(|text| (mouse_pos, SharedString::from(text))))
            .or_else(|| color_hover.map(|text| (mouse_pos, SharedString::from(text))))
            .or_else(|| document_link_hover.map(|text| (mouse_pos, SharedString::from(text))))
            .or_else(|| {
                if self.is_settings_json() {
                    let offset = snapshot.position_to_byte(doc_pos);
                    let text = snapshot.text();
                    labonair_settings_json::json_path_at_offset(&text, offset).and_then(|path| {
                        let refs: Vec<&str> = path.iter().map(String::as_str).collect();
                        labonair_settings::description_for_path(&refs)
                            .map(|desc| (mouse_pos, SharedString::from(desc)))
                    })
                } else {
                    None
                }
            });
        let changed = next.is_some() || self.hover.is_some();
        self.hover = next;
        if changed {
            cx.notify();
        }
    }

    pub(super) fn inlay_hints_enabled(&self) -> bool {
        self.inlay_hints_enabled_override
            .unwrap_or_else(|| self.prefs.inlay_hints())
    }

    pub(super) fn toggle_inlay_hints(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.inlay_hints_enabled();
        self.inlay_hints_enabled_override = Some(enabled);
        if enabled {
            self.schedule_inlay_hints(0, cx);
        } else {
            self.lsp.inlay_hints_request = None;
            self.lsp.inlay_hints_request_serial = None;
            self.lsp.inlay_hints_request_range = None;
            self.lsp.state.clear_inlay_hints();
            cx.notify();
        }
    }

    pub(super) fn code_lens_enabled(&self) -> bool {
        self.code_lens_enabled_override
            .unwrap_or_else(|| self.prefs.code_lens())
    }

    pub(super) fn request_code_lenses(&mut self, cx: &mut Context<Self>) {
        if !self.code_lens_enabled()
            || !self.lsp.snapshot.capabilities.code_lens
            || !self.lsp.snapshot.capabilities.execute_command
        {
            return;
        }
        self.request_language_service(LanguageServiceRequest::CodeLenses, cx);
    }

    pub(super) fn request_document_links(&mut self, cx: &mut Context<Self>) {
        if !self.lsp.snapshot.capabilities.document_links {
            return;
        }
        self.request_language_service(LanguageServiceRequest::DocumentLinks, cx);
    }

    pub(super) fn document_link_at_position(&self, position: Position) -> Option<&DocumentLink> {
        let snapshot = self.doc.snapshot();
        document_link_at_position(&self.lsp.document_links, &snapshot, position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn workspace_symbol_command_opens_the_editor_input(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                assert!(!this.lsp.workspace_symbol_requested);
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::GO_TO_WORKSPACE_SYMBOL,
                    cx
                ));
                assert!(this.lsp.workspace_symbol_requested);
            });
        });
    }

    #[gpui::test]
    fn show_diagnostics_lists_rows_from_open_project_buffers(cx: &mut TestAppContext) {
        use labonair_editor::language_services::DiagnosticSeverity;

        let diagnostics = ProjectDiagnosticRegistry::default();
        let diagnostic = |line, severity, message: &str| labonair_editor::Diagnostic {
            range: LspRange {
                start: LspPosition { line, character: 0 },
                end: LspPosition { line, character: 1 },
            },
            severity,
            message: message.into(),
            source: labonair_editor::LanguageServerId::new("test-lsp"),
            code: None,
        };
        diagnostics.update_document(
            PathBuf::from("/workspace/a.rs"),
            "file:///workspace/a.rs".into(),
            vec![diagnostic(2, DiagnosticSeverity::Error, "missing type")],
        );
        diagnostics.update_document(
            PathBuf::from("/workspace/b.rs"),
            "file:///workspace/b.rs".into(),
            vec![diagnostic(7, DiagnosticSeverity::Warning, "unused value")],
        );

        let view = cx.update(|cx| {
            let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Light));
            cx.new(|cx| {
                EditorView::new_with_project_diagnostics(
                    theme,
                    Arc::new(LanguageServiceRuntime::default()),
                    diagnostics,
                    cx,
                )
            })
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("/workspace/current.rs".into(), "fn main() {}", 1);
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::SHOW_DIAGNOSTICS,
                    cx
                ));

                let rows = this
                    .lsp
                    .navigation_results
                    .as_ref()
                    .expect("diagnostics list");
                assert_eq!(this.lsp.navigation_results_title, "Project Diagnostics");
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].name, "Error: missing type");
                assert_eq!(rows[0].uri.as_deref(), Some("file:///workspace/a.rs"));
                assert_eq!(rows[0].selection_range.start.line, 2);
                assert_eq!(rows[1].name, "Warning: unused value");
                assert_eq!(rows[1].uri.as_deref(), Some("file:///workspace/b.rs"));
                assert_eq!(rows[1].selection_range.start.line, 7);

                this.toggle_project_diagnostic_warnings(cx);
                let without_warnings = this.lsp.navigation_results.as_ref().expect("filtered rows");
                assert_eq!(without_warnings.len(), 1);
                assert_eq!(without_warnings[0].name, "Error: missing type");
                assert!(!this.lsp.project_diagnostics_show_warnings);

                this.toggle_project_diagnostic_warnings(cx);
                assert_eq!(this.lsp.navigation_results.as_ref().map(Vec::len), Some(2));
                assert!(this.lsp.project_diagnostics_show_warnings);
            });
        });
    }

    #[gpui::test]
    fn call_hierarchy_commands_open_a_contextual_picker(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("main.rs".into(), "fn main() {}", 1);
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::SHOW_INCOMING_CALLS,
                    cx
                ));
                assert!(this.lsp.call_hierarchy_open);
                assert_eq!(
                    this.lsp.call_hierarchy_direction,
                    CallHierarchyDirection::Incoming
                );
                assert!(key_context_matches(
                    &this.keymap_context(),
                    "CallHierarchyPicker"
                ));
            });
        });
    }

    #[gpui::test]
    fn call_hierarchy_rows_keep_typed_targets_and_utf16_navigation(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("main.rs".into(), "a😀bc\n", 1);
                let position = LspPosition {
                    line: 0,
                    character: 3,
                };
                this.goto_lsp_position(position, cx);
                assert_eq!(this.cursor_position(), Position::new(0, 2));

                let item = CallHierarchyItem {
                    name: "caller".into(),
                    kind: 12,
                    uri: "file:///repo/caller.rs".into(),
                    range: LspRange {
                        start: position,
                        end: position,
                    },
                    selection_range: LspRange {
                        start: position,
                        end: position,
                    },
                    detail: Some("crate::caller".into()),
                    tags: Vec::new(),
                    data: None,
                };
                this.apply_language_service_response(
                    Ok(LanguageServiceResponse::CallHierarchyCalls(vec![
                        CallHierarchyCall {
                            item: item.clone(),
                            ranges: vec![item.selection_range],
                        },
                    ])),
                    LanguageServiceRequestSlot::CallHierarchy,
                    cx,
                );
                assert!(!this.lsp.call_hierarchy_loading);
                assert_eq!(this.lsp.call_hierarchy_calls[0].item.name, "caller");
                assert_eq!(
                    this.lsp.call_hierarchy_calls[0].item.uri,
                    "file:///repo/caller.rs"
                );
            });
        });
    }

    #[test]
    fn completion_selection_moves_and_wraps() {
        assert_eq!(next_completion_selection(0, 3, -1), 2);
        assert_eq!(next_completion_selection(2, 3, 1), 0);
        assert_eq!(next_completion_selection(99, 3, -1), 1);
        assert_eq!(next_completion_selection(4, 0, 1), 0);
    }

    #[test]
    fn language_service_controls_require_an_injected_process() {
        let local = LanguageServiceRuntimeSnapshot {
            language: LanguageId::new(Language::Rust),
            server: labonair_editor::LanguageServerId::new("rust-analyzer"),
            source: LanguageServiceRuntimeSource::LocalProcess,
            status: LanguageServiceRuntimeStatus::Running,
            capabilities: LanguageServiceCapabilities::SYNTAX_DERIVED,
            version: DocumentVersion::new(1),
            generation: 2,
            detail: None,
        };
        assert!(language_service_controls_available(&local));
        assert_eq!(language_service_status_label(local.status), "Running");

        let mut stopped = local.clone();
        stopped.status = LanguageServiceRuntimeStatus::Fallback;
        assert!(language_service_controls_available(&stopped));
        assert_eq!(language_service_status_label(stopped.status), "Stopped");

        let mut fallback = local;
        fallback.source = LanguageServiceRuntimeSource::SyntaxFallback;
        fallback.status = LanguageServiceRuntimeStatus::Fallback;
        assert!(!language_service_controls_available(&fallback));
    }

    #[test]
    fn signature_help_render_requires_current_revision_generation_and_cursor() {
        let mut state = LanguageServiceState::new(DocumentVersion::new(3));
        state.set_document_generation(DocumentVersion::new(3), 7);
        let snapshot = state.snapshot();
        let position = LspPosition {
            line: 2,
            character: 4,
        };
        assert!(signature_help_render_eligible(
            &snapshot,
            &SignatureHelpUiState::Loading,
            Some(position),
            position,
            DocumentVersion::new(3),
            7,
        ));
        assert!(!signature_help_render_eligible(
            &snapshot,
            &SignatureHelpUiState::Hidden,
            Some(position),
            position,
            DocumentVersion::new(3),
            7,
        ));
        assert!(!signature_help_render_eligible(
            &snapshot,
            &SignatureHelpUiState::Ready,
            Some(position),
            LspPosition {
                line: 2,
                character: 5,
            },
            DocumentVersion::new(3),
            7,
        ));
        assert!(!signature_help_render_eligible(
            &snapshot,
            &SignatureHelpUiState::Ready,
            Some(position),
            position,
            DocumentVersion::new(2),
            7,
        ));
    }

    #[gpui::test]
    fn completion_accepts_selected_item_and_cancel_clears_selection(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.doc = Document::from_file("completion.txt".into(), "pr", 1);
                v.doc.move_caret(Motion::DocEnd, false);
                v.lsp.generation = 1;
                let version = DocumentVersion::from_revision(v.editor_revision());
                v.lsp.state.set_document_generation(version, 1);
                assert!(v.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation: 1,
                    response: Ok(LanguageServiceResponse::Completion(
                        labonair_editor::CompletionList {
                            items: vec![
                                labonair_editor::CompletionItem {
                                    label: "print".into(),
                                    kind: labonair_editor::CompletionKind::Function,
                                    text_format: labonair_editor::CompletionTextFormat::PlainText,
                                    detail: None,
                                    insert_text: "print".into(),
                                    text_edit_range: None,
                                    filter_text: None,
                                    sort_text: None,
                                    documentation: None,
                                },
                                labonair_editor::CompletionItem {
                                    label: "println".into(),
                                    kind: labonair_editor::CompletionKind::Function,
                                    text_format: labonair_editor::CompletionTextFormat::PlainText,
                                    detail: None,
                                    insert_text: "println".into(),
                                    text_edit_range: None,
                                    filter_text: None,
                                    sort_text: None,
                                    documentation: None,
                                },
                            ],
                            is_incomplete: false,
                        },
                    )),
                }));
                v.lsp.completion_visible = true;
                v.lsp.completion_position = Some(v.current_lsp_position());
                v.lsp.completion_selected = 1;
                v.apply_completion_item(v.lsp.completion_selected, cx);
                assert_eq!(v.doc.text(), "println");

                v.lsp.completion_visible = true;
                v.lsp.completion_selected = 1;
                v.dismiss_completion();
                assert!(!v.lsp.completion_visible);
                assert_eq!(v.lsp.completion_selected, 0);
                assert!(v.lsp.completion_position.is_none());
            });
        });
    }

    #[gpui::test]
    fn completion_snippets_replace_text_and_navigate_tabstops(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.doc = Document::from_file("completion.rs".into(), "pr", 1);
                view.doc.move_caret(Motion::DocEnd, false);
                view.lsp.generation = 1;
                let version = DocumentVersion::from_revision(view.editor_revision());
                view.lsp.state.set_document_generation(version, 1);
                assert!(view.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation: 1,
                    response: Ok(LanguageServiceResponse::Completion(
                        labonair_editor::CompletionList {
                            items: vec![labonair_editor::CompletionItem {
                                label: "print".into(),
                                kind: labonair_editor::CompletionKind::Snippet,
                                text_format: labonair_editor::CompletionTextFormat::Snippet,
                                detail: None,
                                insert_text: "print_${1:arg}(${2:value})$0".into(),
                                text_edit_range: None,
                                filter_text: None,
                                sort_text: None,
                                documentation: None,
                            }],
                            is_incomplete: false,
                        },
                    )),
                }));
                view.lsp.completion_visible = true;
                view.lsp.completion_position = Some(view.current_lsp_position());
                view.apply_completion_item(0, cx);

                assert_eq!(view.doc.text(), "print_arg(value)");
                assert_eq!(view.doc.selected_text().as_deref(), Some("arg"));
                let context = view.keymap_context();
                assert!(key_context_matches(&context, "EditorSnippetNext"));
                assert!(!key_context_matches(&context, "EditorSnippetPrevious"));

                assert!(view.dispatch_registered_command(
                    labonair_editor::command_ids::NEXT_SNIPPET_TABSTOP,
                    cx,
                ));
                assert_eq!(view.doc.selected_text().as_deref(), Some("value"));
                assert!(key_context_matches(
                    &view.keymap_context(),
                    "EditorSnippetNext"
                ));
                assert!(key_context_matches(
                    &view.keymap_context(),
                    "EditorSnippetPrevious"
                ));

                assert!(view.dispatch_registered_command(
                    labonair_editor::command_ids::NEXT_SNIPPET_TABSTOP,
                    cx,
                ));
                assert_eq!(view.doc.selected_text(), None);
                let context = view.keymap_context();
                assert!(!key_context_matches(&context, "EditorSnippetNext"));
                assert!(key_context_matches(&context, "EditorSnippetPrevious"));

                assert!(view.dispatch_registered_command(
                    labonair_editor::command_ids::PREVIOUS_SNIPPET_TABSTOP,
                    cx,
                ));
                assert_eq!(view.doc.selected_text().as_deref(), Some("value"));
            });
        });
    }

    #[gpui::test]
    fn completion_uses_lsp_edit_range_and_respects_plain_text_format(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.doc = Document::from_file("completion.rs".into(), "object.field", 1);
                view.doc.move_caret(Motion::DocEnd, false);
                view.lsp.generation = 1;
                let version = DocumentVersion::from_revision(view.editor_revision());
                view.lsp.state.set_document_generation(version, 1);
                assert!(view.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation: 1,
                    response: Ok(LanguageServiceResponse::Completion(
                        labonair_editor::CompletionList {
                            items: vec![labonair_editor::CompletionItem {
                                label: "literal".into(),
                                kind: labonair_editor::CompletionKind::Text,
                                text_format: labonair_editor::CompletionTextFormat::PlainText,
                                detail: None,
                                insert_text: "${1:name}".into(),
                                text_edit_range: Some(labonair_editor::LspRange {
                                    start: LspPosition {
                                        line: 0,
                                        character: 0,
                                    },
                                    end: LspPosition {
                                        line: 0,
                                        character: 12,
                                    },
                                }),
                                filter_text: None,
                                sort_text: None,
                                documentation: None,
                            }],
                            is_incomplete: false,
                        },
                    )),
                }));
                view.lsp.completion_visible = true;
                view.lsp.completion_position = Some(view.current_lsp_position());

                view.apply_completion_item(0, cx);

                assert_eq!(view.doc.text(), "${1:name}");
                assert_eq!(view.doc.selected_text(), None);
            });
        });
    }

    #[gpui::test]
    fn completion_snippets_expand_file_and_cursor_variables(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.doc = Document::from_file("src/main.rs".into(), "let value = word", 1);
                view.doc.move_caret(Motion::DocEnd, false);
                view.lsp.generation = 1;
                let version = DocumentVersion::from_revision(view.editor_revision());
                view.lsp.state
                    .set_document_generation(version, 1);
                assert!(view.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation: 1,
                    response: Ok(LanguageServiceResponse::Completion(
                        labonair_editor::CompletionList {
                            items: vec![labonair_editor::CompletionItem {
                                label: "contextual snippet".into(),
                                kind: labonair_editor::CompletionKind::Snippet,
                                text_format: labonair_editor::CompletionTextFormat::Snippet,
                                detail: None,
                                insert_text: "${TM_FILENAME_BASE}:${TM_CURRENT_WORD}:${TM_LINE_NUMBER}:${1:arg}".into(),
                                text_edit_range: None,
                                filter_text: None,
                                sort_text: None,
                                documentation: None,
                            }],
                            is_incomplete: false,
                        },
                    )),
                }));
                view.lsp.completion_visible = true;
                view.lsp.completion_position = Some(view.current_lsp_position());

                view.apply_completion_item(0, cx);

                assert_eq!(view.doc.text(), "let value = main:word:1:arg");
                assert_eq!(view.doc.selected_text().as_deref(), Some("arg"));
            });
        });
    }

    #[gpui::test]
    fn toggle_inlay_hints_is_editor_owned_and_overrides_the_default_off_setting(
        cx: &mut TestAppContext,
    ) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                assert!(!this.inlay_hints_enabled());
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::TOGGLE_INLAY_HINTS,
                    cx
                ));
                assert!(this.inlay_hints_enabled());
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::TOGGLE_INLAY_HINTS,
                    cx
                ));
                assert!(!this.inlay_hints_enabled());
                assert!(this.lsp.state.snapshot().inlay_hints.is_empty());
            });
        });
    }

    #[gpui::test]
    fn inlay_hint_results_are_discarded_after_viewport_changes(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.doc = Document::from_file("test.rs".into(), "a\nb\nc", 1);
                this.lsp.inlay_hints_request_serial = Some(4);
                this.lsp.inlay_hints_request_range = Some(this.visible_inlay_range());
                let range = this.lsp.inlay_hints_request_range;
                assert!(this.is_current_language_service_request(
                    LanguageServiceRequestSlot::InlayHints,
                    4,
                    None,
                ));

                this.scroll_top = 1;
                assert_ne!(this.visible_inlay_range(), range.expect("requested range"));
                assert!(!this.is_current_language_service_request(
                    LanguageServiceRequestSlot::InlayHints,
                    4,
                    None,
                ));
            });
        });
    }

    #[gpui::test]
    fn inlay_hints_project_as_virtual_text_and_respect_kind_settings(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.doc = Document::from_file("test.rs".into(), "let x=1;", 1);
                this.inlay_hints_enabled_override = Some(true);
                let version = DocumentVersion::from_revision(this.editor_revision());
                let generation = this.lsp.generation;
                this.lsp.state.set_document_generation(version, generation);
                assert!(this.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation,
                    response: Ok(LanguageServiceResponse::InlayHints(vec![InlayHint {
                        position: LspPosition {
                            line: 0,
                            character: 5,
                        },
                        label: ": i32".into(),
                        kind: InlayHintKind::Type,
                        tooltip: None,
                        padding_left: true,
                        padding_right: false,
                    }])),
                }));

                let snapshot = this.doc.snapshot();
                let config = this.display_config();
                let layout = this.display_layout(&snapshot, config);
                assert_eq!(
                    layout.rows[0].text_projection(&snapshot).text,
                    "let x : i32=1;"
                );
                assert_eq!(this.doc.text(), "let x=1;");

                this.prefs =
                    editor_prefs(|settings| settings.editor_inlay_type_hints = Some(false));
                this.display_layout_cache = None;
                let config = this.display_config();
                let layout = this.display_layout(&snapshot, config);
                assert_eq!(layout.rows[0].text_projection(&snapshot).text, "let x=1;");
            });
        });
    }

    #[gpui::test]
    fn inlay_hint_tooltip_appears_over_virtual_text(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "abc", 1);
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.inlay_hints_enabled_override = Some(true);
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(100.0),
                        height: px(40.0),
                    },
                });
                let version = DocumentVersion::from_revision(this.editor_revision());
                let generation = this.lsp.generation;
                this.lsp.state.set_document_generation(version, generation);
                assert!(this.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test-lsp"),
                    version,
                    generation,
                    response: Ok(LanguageServiceResponse::InlayHints(vec![InlayHint {
                        position: LspPosition {
                            line: 0,
                            character: 1,
                        },
                        label: ": String".into(),
                        kind: InlayHintKind::Type,
                        tooltip: Some("The inferred type of this value".into()),
                        padding_left: true,
                        padding_right: false,
                    }])),
                }));

                this.update_hover(gpui::point(px(15.0), px(0.0)), cx);
                assert_eq!(
                    this.hover.as_ref().map(|(_, text)| text.as_ref()),
                    Some("The inferred type of this value")
                );
            });
        });
    }

    #[gpui::test]
    fn document_color_hover_shows_the_server_color_value(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.css".into(), "color: #ff00aa;", 1);
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(200.0),
                        height: px(40.0),
                    },
                });
                let version = DocumentVersion::from_revision(this.editor_revision());
                let generation = this.lsp.generation;
                this.lsp.state.set_document_generation(version, generation);
                let color = DocumentColor {
                    range: LspRange {
                        start: LspPosition {
                            line: 0,
                            character: 7,
                        },
                        end: LspPosition {
                            line: 0,
                            character: 14,
                        },
                    },
                    color: DocumentColorValue {
                        red: 255,
                        green: 0,
                        blue: 170,
                        alpha: 255,
                    },
                };
                assert!(this.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test-lsp"),
                    version,
                    generation,
                    response: Ok(LanguageServiceResponse::DocumentColors(vec![color])),
                }));

                let snapshot = this.doc.snapshot();
                let display = this
                    .display_layout(&snapshot, this.display_config())
                    .clone();
                assert_eq!(
                    display.rows[0].text_projection(&snapshot).text,
                    "color: #ff00aa ;"
                );
                this.update_hover(gpui::point(px(80.0), px(0.0)), cx);
                assert_eq!(
                    this.hover.as_ref().map(|(_, text)| text.as_ref()),
                    Some("#FF00AA")
                );
            });
        });
    }

    #[gpui::test]
    fn type_definition_response_moves_to_the_server_target(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "struct Widget;\n", 1);
                let position = LspPosition {
                    line: 0,
                    character: 7,
                };
                let target = labonair_editor::NavigationTarget {
                    name: "Widget".into(),
                    uri: None,
                    range: LspRange {
                        start: position,
                        end: LspPosition {
                            line: 0,
                            character: 13,
                        },
                    },
                    selection_range: LspRange {
                        start: position,
                        end: LspPosition {
                            line: 0,
                            character: 13,
                        },
                    },
                };
                this.apply_language_service_response(
                    Ok(LanguageServiceResponse::TypeDefinition(vec![target])),
                    LanguageServiceRequestSlot::TypeDefinition,
                    cx,
                );
                assert_eq!(this.doc.cursor, Position::new(0, 7));
            });
        });
    }

    #[gpui::test]
    fn references_keep_all_targets_until_the_user_selects_one(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "struct Widget;\n", 1);
                this.lsp.uri = Some("file:///workspace/test.rs".into());
                let target = |uri: &str, line| NavigationTarget {
                    name: "Widget".into(),
                    uri: Some(uri.into()),
                    range: LspRange {
                        start: LspPosition { line, character: 0 },
                        end: LspPosition { line, character: 5 },
                    },
                    selection_range: LspRange {
                        start: LspPosition { line, character: 0 },
                        end: LspPosition { line, character: 5 },
                    },
                };
                let cursor = this.doc.cursor;
                this.apply_language_service_response(
                    Ok(LanguageServiceResponse::References(vec![
                        target("file:///workspace/a.rs", 2),
                        target("file:///workspace/b.rs", 8),
                    ])),
                    LanguageServiceRequestSlot::Navigation,
                    cx,
                );
                assert_eq!(this.doc.cursor, cursor);
                assert_eq!(this.lsp.navigation_results.as_ref().map(Vec::len), Some(2));
                assert_eq!(this.lsp.navigation_results_selected, 0);
                this.move_navigation_result_selection(1, cx);
                assert_eq!(this.lsp.navigation_results_selected, 1);
            });
        });
    }

    #[gpui::test]
    fn workspace_symbol_response_uses_the_cross_file_navigation_picker(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "struct Widget;\n", 1);
                this.lsp.uri = Some("file:///workspace/test.rs".into());
                let target = |uri: &str, line| NavigationTarget {
                    name: "Widget".into(),
                    uri: Some(uri.into()),
                    range: LspRange {
                        start: LspPosition { line, character: 0 },
                        end: LspPosition { line, character: 6 },
                    },
                    selection_range: LspRange {
                        start: LspPosition { line, character: 0 },
                        end: LspPosition { line, character: 6 },
                    },
                };
                this.lsp.navigation_results_title = "Workspace Symbols".into();
                this.apply_language_service_response(
                    Ok(LanguageServiceResponse::WorkspaceSymbols(vec![
                        target("file:///workspace/a.rs", 2),
                        target("file:///workspace/b.rs", 8),
                    ])),
                    LanguageServiceRequestSlot::WorkspaceSymbols,
                    cx,
                );
                assert_eq!(this.lsp.navigation_results_title, "Workspace Symbols");
                assert_eq!(this.lsp.navigation_results.as_ref().map(Vec::len), Some(2));
                assert_eq!(this.lsp.navigation_results_selected, 0);
                this.move_navigation_result_selection(1, cx);
                assert_eq!(this.lsp.navigation_results_selected, 1);
            });
        });
    }

    #[gpui::test]
    fn navigation_response_is_discarded_after_the_caret_moves(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.doc = Document::from_file("test.rs".into(), "struct Widget;", 1);
                let position = this.current_lsp_position();
                this.lsp.navigation_request_serial = Some(4);
                this.lsp.navigation_position = Some(position);
                assert!(this.is_current_language_service_request(
                    LanguageServiceRequestSlot::Navigation,
                    4,
                    Some(position),
                ));

                this.doc.set_caret(Position::new(0, 1), false);
                assert!(!this.is_current_language_service_request(
                    LanguageServiceRequestSlot::Navigation,
                    4,
                    Some(position),
                ));
            });
        });
    }

    #[gpui::test]
    fn workspace_symbol_results_are_discarded_after_search_cancellation(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.lsp.workspace_symbols_request_serial = Some(9);
                assert!(this.is_current_language_service_request(
                    LanguageServiceRequestSlot::WorkspaceSymbols,
                    9,
                    None,
                ));
                this.lsp.workspace_symbols_request_serial = None;
                assert!(!this.is_current_language_service_request(
                    LanguageServiceRequestSlot::WorkspaceSymbols,
                    9,
                    None,
                ));
            });
        });
    }

    #[test]
    fn diagnostic_hover_prefers_highest_severity_and_includes_source_details() {
        use labonair_editor::language_services::DiagnosticSeverity as Severity;

        let snapshot = labonair_editor::EditorBuffer::from_text("aλbc").snapshot();
        let range = |start, end| LspRange {
            start: LspPosition {
                line: 0,
                character: start,
            },
            end: LspPosition {
                line: 0,
                character: end,
            },
        };
        let diagnostics = vec![
            labonair_editor::Diagnostic {
                range: range(1, 3),
                severity: Severity::Warning,
                message: "review this expression".into(),
                source: labonair_editor::LanguageServerId::new("test-lsp"),
                code: None,
            },
            labonair_editor::Diagnostic {
                range: range(1, 2),
                severity: Severity::Error,
                message: "invalid token".into(),
                source: labonair_editor::LanguageServerId::new("test-lsp"),
                code: Some("E101".into()),
            },
        ];

        let found = diagnostic_at_position(
            &diagnostics,
            &snapshot,
            Position::new(0, 1),
            EditorDiagnosticMaxSeverity::All,
        )
        .expect("diagnostic at the cursor");
        assert_eq!(found.severity, Severity::Error);
        assert_eq!(
            diagnostic_hover_text(found),
            "Error (E101): invalid token\ntest-lsp"
        );
        assert!(diagnostic_at_position(
            &diagnostics,
            &snapshot,
            Position::new(0, 4),
            EditorDiagnosticMaxSeverity::All,
        )
        .is_none());
    }

    #[test]
    fn diagnostic_status_counts_only_errors_and_warnings() {
        use labonair_editor::language_services::DiagnosticSeverity as Severity;

        let diagnostics = [
            Severity::Error,
            Severity::Warning,
            Severity::Information,
            Severity::Hint,
        ]
        .into_iter()
        .map(|severity| labonair_editor::Diagnostic {
            range: LspRange {
                start: LspPosition {
                    line: 0,
                    character: 0,
                },
                end: LspPosition {
                    line: 0,
                    character: 1,
                },
            },
            severity,
            message: "message".into(),
            source: labonair_editor::LanguageServerId::new("test-lsp"),
            code: None,
        })
        .collect::<Vec<_>>();

        assert_eq!(diagnostic_error_warning_counts(&diagnostics), (1, 1));
    }

    #[test]
    fn project_diagnostic_status_counts_open_documents_in_the_registry() {
        use labonair_editor::language_services::DiagnosticSeverity as Severity;

        let registry = ProjectDiagnosticRegistry::default();
        let diagnostic = |severity| labonair_editor::Diagnostic {
            range: LspRange {
                start: LspPosition {
                    line: 0,
                    character: 0,
                },
                end: LspPosition {
                    line: 0,
                    character: 1,
                },
            },
            severity,
            message: "message".into(),
            source: labonair_editor::LanguageServerId::new("test-lsp"),
            code: None,
        };
        registry.update_document(
            PathBuf::from("src/first.rs"),
            "file:///workspace/src/first.rs".into(),
            vec![diagnostic(Severity::Error), diagnostic(Severity::Hint)],
        );
        registry.update_document(
            PathBuf::from("src/second.rs"),
            "file:///workspace/src/second.rs".into(),
            vec![diagnostic(Severity::Warning)],
        );

        assert_eq!(project_diagnostic_error_warning_counts(&registry), (1, 1));
    }

    #[test]
    fn diagnostic_menu_labels_use_editor_columns_and_include_codes() {
        use labonair_editor::language_services::DiagnosticSeverity as Severity;

        let snapshot = labonair_editor::EditorBuffer::from_text("aλb").snapshot();
        let diagnostic = labonair_editor::Diagnostic {
            range: LspRange {
                start: LspPosition {
                    line: 0,
                    character: 2,
                },
                end: LspPosition {
                    line: 0,
                    character: 3,
                },
            },
            severity: Severity::Error,
            message: "invalid token".into(),
            source: labonair_editor::LanguageServerId::new("test-lsp"),
            code: Some("E101".into()),
        };

        assert_eq!(
            diagnostic_menu_labels(&diagnostic, &snapshot),
            ("1:3 · Error".into(), "E101: invalid token".into())
        );
    }

    #[test]
    fn inlay_tooltip_lookup_uses_unicode_source_positions_and_visibility() {
        let snapshot = labonair_editor::EditorBuffer::from_text("aλb").snapshot();
        let hints = vec![InlayHint {
            position: LspPosition {
                line: 0,
                character: 2,
            },
            label: ": Result".into(),
            kind: InlayHintKind::Type,
            tooltip: Some("Inferred result type".into()),
            padding_left: true,
            padding_right: false,
        }];

        assert_eq!(
            inlay_hint_tooltip_at_position(&hints, &snapshot, Position::new(0, 2), |kind| kind
                == InlayHintKind::Type,),
            Some("Inferred result type")
        );
        assert_eq!(
            inlay_hint_tooltip_at_position(&hints, &snapshot, Position::new(0, 2), |_| false,),
            None
        );
    }

    #[test]
    fn document_link_hit_testing_uses_a_half_open_source_range() {
        let snapshot = labonair_editor::EditorBuffer::from_text("open here").snapshot();
        let links = vec![DocumentLink {
            range: LspRange {
                start: LspPosition {
                    line: 0,
                    character: 5,
                },
                end: LspPosition {
                    line: 0,
                    character: 9,
                },
            },
            target: Some("https://example.com".into()),
            tooltip: None,
            data: None,
        }];

        assert!(document_link_at_position(&links, &snapshot, Position::new(0, 5)).is_some());
        assert!(document_link_at_position(&links, &snapshot, Position::new(0, 8)).is_some());
        assert!(document_link_at_position(&links, &snapshot, Position::new(0, 9)).is_none());
    }

    #[test]
    fn error_lens_selects_the_highest_visible_diagnostic_for_a_line() {
        use labonair_editor::language_services::DiagnosticSeverity as Severity;

        let make = |line, severity, message: &str| labonair_editor::Diagnostic {
            range: LspRange {
                start: LspPosition { line, character: 0 },
                end: LspPosition { line, character: 1 },
            },
            severity,
            message: message.into(),
            source: labonair_editor::LanguageServerId::new("test-lsp"),
            code: None,
        };
        let diagnostics = vec![
            make(0, Severity::Warning, "  review   this value "),
            make(0, Severity::Error, "invalid value"),
            make(1, Severity::Hint, "a hint on another line"),
        ];

        assert_eq!(
            error_lens_for_line(&diagnostics, 0, EditorDiagnosticMaxSeverity::All),
            Some((Severity::Error, "invalid value".into()))
        );
        assert_eq!(
            error_lens_for_line(&diagnostics, 0, EditorDiagnosticMaxSeverity::Warning),
            Some((Severity::Error, "invalid value".into()))
        );
        assert_eq!(
            error_lens_for_line(&diagnostics, 1, EditorDiagnosticMaxSeverity::Warning),
            None
        );
        assert_eq!(
            error_lens_for_line(&diagnostics, 0, EditorDiagnosticMaxSeverity::Error),
            Some((Severity::Error, "invalid value".into()))
        );
    }

    #[gpui::test]
    fn diagnostic_messages_appear_when_hovering_the_source_range(cx: &mut TestAppContext) {
        use labonair_editor::language_services::DiagnosticSeverity;

        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "abc", 1);
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(100.0),
                        height: px(40.0),
                    },
                });
                let version = DocumentVersion::from_revision(this.editor_revision());
                let generation = this.lsp.generation;
                this.lsp.state.set_document_generation(version, generation);
                assert!(this.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test-lsp"),
                    version,
                    generation,
                    response: Ok(LanguageServiceResponse::Diagnostics(vec![
                        labonair_editor::Diagnostic {
                            range: LspRange {
                                start: LspPosition {
                                    line: 0,
                                    character: 1,
                                },
                                end: LspPosition {
                                    line: 0,
                                    character: 2,
                                },
                            },
                            severity: DiagnosticSeverity::Warning,
                            message: "suspicious value".into(),
                            source: labonair_editor::LanguageServerId::new("test-lsp"),
                            code: Some("W17".into()),
                        },
                    ])),
                }));

                this.update_hover(gpui::point(px(5.0), px(0.0)), cx);
                assert_eq!(
                    this.hover.as_ref().map(|(_, text)| text.as_ref()),
                    Some("Warning (W17): suspicious value\ntest-lsp")
                );
            });
        });
    }
}

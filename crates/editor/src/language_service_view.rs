// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure projections of language-service results onto editor positions and
//! display strings: diagnostics, links, colors, inlay tooltips and signature
//! help eligibility.

use crate::buffer::{BufferSnapshot, Position};
use crate::diagnostics::ProjectDiagnosticRegistry;
use crate::language_services::{
    Diagnostic, DiagnosticSeverity, DocumentColor, DocumentColorValue, DocumentLink,
    DocumentVersion, InlayHint, InlayHintKind, LanguageServiceResponse, LanguageServiceSnapshot,
    LspPosition, NavigationTarget,
};
use crate::runtime::{
    LanguageServiceRuntimeSnapshot, LanguageServiceRuntimeSource, LanguageServiceRuntimeStatus,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureHelpUiState {
    Hidden,
    Loading,
    Ready,
    Empty,
    Unavailable(String),
    Error(String),
}

pub fn signature_help_render_eligible(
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

pub fn response_error_text(
    response: &Result<LanguageServiceResponse, crate::LanguageServiceError>,
) -> String {
    response
        .as_ref()
        .err()
        .map(ToString::to_string)
        .unwrap_or_else(|| "language service returned an invalid response".to_string())
}

pub fn language_service_controls_available(snapshot: &LanguageServiceRuntimeSnapshot) -> bool {
    snapshot.source == LanguageServiceRuntimeSource::LocalProcess
        && !matches!(
            snapshot.status,
            LanguageServiceRuntimeStatus::Disabled | LanguageServiceRuntimeStatus::Unsupported
        )
}

pub fn language_service_status_label(status: LanguageServiceRuntimeStatus) -> &'static str {
    match status {
        LanguageServiceRuntimeStatus::Disabled => "Disabled",
        LanguageServiceRuntimeStatus::Starting => "Starting",
        LanguageServiceRuntimeStatus::Running => "Running",
        LanguageServiceRuntimeStatus::Crashed => "Crashed",
        LanguageServiceRuntimeStatus::Fallback => "Stopped",
        LanguageServiceRuntimeStatus::Unsupported => "Unsupported",
    }
}

pub fn diagnostic_at_position<'a>(
    diagnostics: &'a [crate::Diagnostic],
    snapshot: &BufferSnapshot,
    position: Position,
    shows: impl Fn(DiagnosticSeverity) -> bool,
) -> Option<&'a crate::Diagnostic> {
    let offset = snapshot.position_to_byte(position);
    diagnostics
        .iter()
        .filter(|diagnostic| shows(diagnostic.severity))
        .filter(|diagnostic| {
            let range = diagnostic.range.to_text_range(snapshot);
            range.start <= offset && offset <= range.end
        })
        .min_by_key(|diagnostic| {
            let range = diagnostic.range.to_text_range(snapshot);
            (diagnostic.severity, range.end.saturating_sub(range.start))
        })
}

pub fn document_link_at_position<'a>(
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

pub fn error_lens_for_line(
    diagnostics: &[crate::Diagnostic],
    line: usize,
    shows: impl Fn(DiagnosticSeverity) -> bool,
) -> Option<(DiagnosticSeverity, String)> {
    let diagnostic = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.range.start.line == line && shows(diagnostic.severity))
        .min_by_key(|diagnostic| diagnostic.severity)?;
    let message = diagnostic
        .message
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!message.is_empty()).then_some((diagnostic.severity, message))
}

pub fn navigation_target_label(target: &NavigationTarget) -> String {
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

pub fn diagnostic_hover_text(diagnostic: &Diagnostic) -> String {
    let severity = match diagnostic.severity {
        DiagnosticSeverity::Error => "Error",
        DiagnosticSeverity::Warning => "Warning",
        DiagnosticSeverity::Information => "Information",
        DiagnosticSeverity::Hint => "Hint",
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

pub fn document_color_at_position(
    colors: &[DocumentColor],
    snapshot: &BufferSnapshot,
    position: Position,
) -> Option<DocumentColorValue> {
    let offset = snapshot.position_to_byte(position);
    colors.iter().find_map(|color| {
        let range = color.range.to_text_range(snapshot);
        (range.start <= offset && offset <= range.end).then_some(color.color)
    })
}

pub fn document_color_hover_text(color: DocumentColorValue) -> String {
    if color.alpha == u8::MAX {
        format!("#{:02X}{:02X}{:02X}", color.red, color.green, color.blue)
    } else {
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            color.red, color.green, color.blue, color.alpha
        )
    }
}

pub fn diagnostic_error_warning_counts(diagnostics: &[crate::Diagnostic]) -> (usize, usize) {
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

pub fn project_diagnostic_error_warning_counts(
    registry: &ProjectDiagnosticRegistry,
) -> (usize, usize) {
    let diagnostics = registry
        .snapshot()
        .into_iter()
        .map(|row| row.diagnostic)
        .collect::<Vec<_>>();
    diagnostic_error_warning_counts(&diagnostics)
}

pub fn diagnostic_menu_labels(
    diagnostic: &Diagnostic,
    snapshot: &BufferSnapshot,
) -> (String, String) {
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

pub fn inlay_hint_tooltip_at_position<'a>(
    hints: &'a [InlayHint],
    snapshot: &BufferSnapshot,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::Language;
    use crate::language_services::{
        LanguageId, LanguageServiceCapabilities, LanguageServiceState, LspRange,
    };
    use std::path::PathBuf;

    #[test]
    fn diagnostic_hover_prefers_highest_severity_and_includes_source_details() {
        use crate::language_services::DiagnosticSeverity as Severity;

        let snapshot = crate::EditorBuffer::from_text("aλbc").snapshot();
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
            crate::Diagnostic {
                range: range(1, 3),
                severity: Severity::Warning,
                message: "review this expression".into(),
                source: crate::LanguageServerId::new("test-lsp"),
                code: None,
            },
            crate::Diagnostic {
                range: range(1, 2),
                severity: Severity::Error,
                message: "invalid token".into(),
                source: crate::LanguageServerId::new("test-lsp"),
                code: Some("E101".into()),
            },
        ];

        let found = diagnostic_at_position(&diagnostics, &snapshot, Position::new(0, 1), |_| true)
            .expect("diagnostic at the cursor");
        assert_eq!(found.severity, Severity::Error);
        assert_eq!(
            diagnostic_hover_text(found),
            "Error (E101): invalid token\ntest-lsp"
        );
        assert!(
            diagnostic_at_position(&diagnostics, &snapshot, Position::new(0, 4), |_| true,)
                .is_none()
        );
    }

    #[test]
    fn diagnostic_status_counts_only_errors_and_warnings() {
        use crate::language_services::DiagnosticSeverity as Severity;

        let diagnostics = [
            Severity::Error,
            Severity::Warning,
            Severity::Information,
            Severity::Hint,
        ]
        .into_iter()
        .map(|severity| crate::Diagnostic {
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
            source: crate::LanguageServerId::new("test-lsp"),
            code: None,
        })
        .collect::<Vec<_>>();

        assert_eq!(diagnostic_error_warning_counts(&diagnostics), (1, 1));
    }

    #[test]
    fn project_diagnostic_status_counts_open_documents_in_the_registry() {
        use crate::language_services::DiagnosticSeverity as Severity;

        let registry = ProjectDiagnosticRegistry::default();
        let diagnostic = |severity| crate::Diagnostic {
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
            source: crate::LanguageServerId::new("test-lsp"),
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
        use crate::language_services::DiagnosticSeverity as Severity;

        let snapshot = crate::EditorBuffer::from_text("aλb").snapshot();
        let diagnostic = crate::Diagnostic {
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
            source: crate::LanguageServerId::new("test-lsp"),
            code: Some("E101".into()),
        };

        assert_eq!(
            diagnostic_menu_labels(&diagnostic, &snapshot),
            ("1:3 · Error".into(), "E101: invalid token".into())
        );
    }

    #[test]
    fn inlay_tooltip_lookup_uses_unicode_source_positions_and_visibility() {
        let snapshot = crate::EditorBuffer::from_text("aλb").snapshot();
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
        let snapshot = crate::EditorBuffer::from_text("open here").snapshot();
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
        use crate::language_services::DiagnosticSeverity as Severity;

        let make = |line, severity, message: &str| crate::Diagnostic {
            range: LspRange {
                start: LspPosition { line, character: 0 },
                end: LspPosition { line, character: 1 },
            },
            severity,
            message: message.into(),
            source: crate::LanguageServerId::new("test-lsp"),
            code: None,
        };
        let diagnostics = vec![
            make(0, Severity::Warning, "  review   this value "),
            make(0, Severity::Error, "invalid value"),
            make(1, Severity::Hint, "a hint on another line"),
        ];

        assert_eq!(
            error_lens_for_line(&diagnostics, 0, |_| true),
            Some((Severity::Error, "invalid value".into()))
        );
        assert_eq!(
            error_lens_for_line(&diagnostics, 0, |s| matches!(
                s,
                Severity::Error | Severity::Warning
            )),
            Some((Severity::Error, "invalid value".into()))
        );
        assert_eq!(
            error_lens_for_line(&diagnostics, 1, |s| matches!(
                s,
                Severity::Error | Severity::Warning
            )),
            None
        );
        assert_eq!(
            error_lens_for_line(&diagnostics, 0, |s| s == Severity::Error),
            Some((Severity::Error, "invalid value".into()))
        );
    }

    #[test]
    fn language_service_controls_require_an_injected_process() {
        let local = LanguageServiceRuntimeSnapshot {
            language: LanguageId::new(Language::Rust),
            server: crate::LanguageServerId::new("rust-analyzer"),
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
}

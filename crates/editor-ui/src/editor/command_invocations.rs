// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::*;

impl EditorView {
    pub(crate) fn dispatch_command_invocation(
        &mut self,
        invocation: EditorCommandInvocation,
        cx: &mut Context<Self>,
    ) -> Result<Option<Position>, CommandError> {
        match invocation {
            EditorCommandInvocation::SetLanguage(selection) => {
                let language = match selection {
                    LanguageSelection::AutoDetect => self.language_picker().detected,
                    LanguageSelection::Language(language) => language,
                };
                self.set_language_mode(language, cx);
                Ok(None)
            }
            EditorCommandInvocation::GoToLinePrompt => {
                self.go_to_line_requested = true;
                cx.notify();
                Ok(None)
            }
            EditorCommandInvocation::GoToLine(position) => {
                self.goto_position(position, cx);
                Ok(Some(self.cursor_position()))
            }
            EditorCommandInvocation::SetEol(line_ending) => {
                self.line_ending_menu_anchor = None;
                if !self.doc.can_edit()
                    || !matches!(
                        self.doc.file_state(),
                        FileState::Clean | FileState::Dirty | FileState::Conflict
                    )
                {
                    return Err(CommandError::unavailable(
                        "the current file cannot change its line ending",
                    ));
                }
                match self.doc.set_line_ending(line_ending) {
                    Ok(Some(_)) => cx.emit(EditorEvent::Changed),
                    Ok(None) => {}
                    Err(error) => return Err(CommandError::failed(error.to_string())),
                }
                cx.notify();
                Ok(None)
            }
            EditorCommandInvocation::SetEncoding(encoding) => {
                self.encoding_menu_anchor = None;
                if !matches!(
                    self.doc.file_state(),
                    FileState::Clean | FileState::ReadOnly
                ) {
                    return Err(CommandError::unavailable(
                        "the current file must be clean before changing its encoding",
                    ));
                }
                let path = self
                    .doc
                    .path
                    .clone()
                    .ok_or_else(|| CommandError::unavailable("the editor has no file path"))?;
                if self
                    .doc
                    .file_format()
                    .is_some_and(|format| format.encoding == encoding)
                {
                    cx.notify();
                    return Ok(None);
                }
                self.open_path_with_encoding(path, Some(Self::storage_encoding(encoding)), cx);
                Ok(None)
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
                let next = match self.view_mode() {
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
}

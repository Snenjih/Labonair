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
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Loading, saving and external-change handling.

use super::*;

impl EditorView {
    pub(super) fn editor_identity(
        identity: StorageFileIdentity,
    ) -> labonair_editor::lifecycle::FileIdentity {
        labonair_editor::lifecycle::FileIdentity::new(
            identity.path,
            identity.size,
            identity.modified_ms,
            identity.content_hash,
        )
    }

    pub(super) fn editor_capabilities(capabilities: StorageFileCapabilities) -> FileCapabilities {
        FileCapabilities {
            can_read: capabilities.can_read,
            can_edit: capabilities.can_edit,
            can_save: capabilities.can_save,
        }
    }

    pub(super) fn editor_line_ending(
        ending: StorageLineEnding,
    ) -> labonair_editor::lifecycle::LineEnding {
        match ending {
            StorageLineEnding::Lf => labonair_editor::lifecycle::LineEnding::Lf,
            StorageLineEnding::CrLf => labonair_editor::lifecycle::LineEnding::CrLf,
            StorageLineEnding::Cr => labonair_editor::lifecycle::LineEnding::Cr,
            StorageLineEnding::Mixed => labonair_editor::lifecycle::LineEnding::Mixed,
        }
    }

    pub(super) fn storage_line_ending(
        ending: labonair_editor::lifecycle::LineEnding,
    ) -> StorageLineEnding {
        match ending {
            labonair_editor::lifecycle::LineEnding::Lf => StorageLineEnding::Lf,
            labonair_editor::lifecycle::LineEnding::CrLf => StorageLineEnding::CrLf,
            labonair_editor::lifecycle::LineEnding::Cr => StorageLineEnding::Cr,
            labonair_editor::lifecycle::LineEnding::Mixed => StorageLineEnding::Mixed,
        }
    }

    pub(super) fn storage_bom(bom: labonair_editor::lifecycle::Bom) -> StorageBom {
        match bom {
            labonair_editor::lifecycle::Bom::None => StorageBom::None,
            labonair_editor::lifecycle::Bom::Utf8 => StorageBom::Utf8,
            labonair_editor::lifecycle::Bom::Utf16Le => StorageBom::Utf16Le,
            labonair_editor::lifecycle::Bom::Utf16Be => StorageBom::Utf16Be,
        }
    }

    pub(super) fn editor_bom(bom: StorageBom) -> labonair_editor::lifecycle::Bom {
        match bom {
            StorageBom::None => labonair_editor::lifecycle::Bom::None,
            StorageBom::Utf8 => labonair_editor::lifecycle::Bom::Utf8,
            StorageBom::Utf16Le => labonair_editor::lifecycle::Bom::Utf16Le,
            StorageBom::Utf16Be => labonair_editor::lifecycle::Bom::Utf16Be,
        }
    }

    pub(super) fn editor_encoding(
        encoding: StorageEncoding,
    ) -> labonair_editor::lifecycle::Encoding {
        match encoding {
            StorageEncoding::Utf8 => labonair_editor::lifecycle::Encoding::Utf8,
            StorageEncoding::Utf16Le => labonair_editor::lifecycle::Encoding::Utf16Le,
            StorageEncoding::Utf16Be => labonair_editor::lifecycle::Encoding::Utf16Be,
            StorageEncoding::Windows1252 => labonair_editor::lifecycle::Encoding::Windows1252,
            StorageEncoding::ShiftJis => labonair_editor::lifecycle::Encoding::ShiftJis,
        }
    }

    pub(super) fn storage_encoding(
        encoding: labonair_editor::lifecycle::Encoding,
    ) -> StorageEncoding {
        match encoding {
            labonair_editor::lifecycle::Encoding::Utf8 => StorageEncoding::Utf8,
            labonair_editor::lifecycle::Encoding::Utf16Le => StorageEncoding::Utf16Le,
            labonair_editor::lifecycle::Encoding::Utf16Be => StorageEncoding::Utf16Be,
            labonair_editor::lifecycle::Encoding::Windows1252 => StorageEncoding::Windows1252,
            labonair_editor::lifecycle::Encoding::ShiftJis => StorageEncoding::ShiftJis,
        }
    }

    pub(super) fn storage_identity(
        identity: labonair_editor::lifecycle::FileIdentity,
    ) -> StorageFileIdentity {
        StorageFileIdentity {
            path: identity.path,
            size: identity.size,
            modified_ms: identity.modified_ms,
            content_hash: identity.content_hash,
        }
    }

    pub(super) fn editor_snapshot(
        snapshot: StorageFileSnapshot,
    ) -> labonair_editor::lifecycle::FileSnapshot {
        labonair_editor::lifecycle::FileSnapshot::new(
            Self::editor_identity(snapshot.identity),
            snapshot.text,
            Self::editor_line_ending(snapshot.line_ending),
            Self::editor_encoding(snapshot.encoding),
            Self::editor_bom(snapshot.bom),
            Self::editor_capabilities(snapshot.capabilities),
        )
    }

    pub(super) fn document_from_load(
        path: PathBuf,
        result: Result<EditorLifecycleLoad, EditorFileError>,
    ) -> Document {
        match result {
            Ok(EditorLifecycleLoad::Text { snapshot }) => {
                Document::from_file_snapshot(Self::editor_snapshot(snapshot))
            }
            Ok(EditorLifecycleLoad::Binary {
                identity,
                capabilities,
            }) => Document::from_uneditable(
                path,
                FileState::Binary,
                Some(Self::editor_identity(identity)),
                Self::editor_capabilities(capabilities),
            ),
            Ok(EditorLifecycleLoad::TooLarge {
                identity,
                capabilities,
                ..
            }) => Document::from_uneditable(
                path,
                FileState::TooLarge,
                Some(Self::editor_identity(identity)),
                Self::editor_capabilities(capabilities),
            ),
            Ok(EditorLifecycleLoad::UnsupportedEncoding {
                identity,
                encoding,
                capabilities,
            }) => Document::from_uneditable(
                path,
                FileState::Error(format!("Unsupported {encoding} encoding")),
                Some(Self::editor_identity(identity)),
                Self::editor_capabilities(capabilities),
            ),
            Ok(EditorLifecycleLoad::InvalidUtf8 {
                identity,
                capabilities,
            }) => Document::from_uneditable(
                path,
                FileState::Error("The file is not valid UTF-8".to_string()),
                Some(Self::editor_identity(identity)),
                Self::editor_capabilities(capabilities),
            ),
            Err(EditorFileError::Missing { .. }) => Document::from_uneditable(
                path,
                FileState::Missing,
                None,
                FileCapabilities::unavailable(),
            ),
            Err(EditorFileError::Binary { .. }) => Document::from_uneditable(
                path,
                FileState::Binary,
                None,
                FileCapabilities::unavailable(),
            ),
            Err(EditorFileError::TooLarge { .. }) => Document::from_uneditable(
                path,
                FileState::TooLarge,
                None,
                FileCapabilities::unavailable(),
            ),
            Err(error @ EditorFileError::UnsupportedEncoding { .. })
            | Err(error @ EditorFileError::InvalidEncodingData { .. })
            | Err(error @ EditorFileError::UnrepresentableText { .. })
            | Err(error @ EditorFileError::InvalidUtf8 { .. })
            | Err(error @ EditorFileError::Io { .. })
            | Err(error @ EditorFileError::ReadOnly { .. })
            | Err(error @ EditorFileError::ExternalChange { .. }) => Document::from_uneditable(
                path,
                FileState::Error(error.to_string()),
                None,
                FileCapabilities::unavailable(),
            ),
        }
    }

    /// Load `path` into this view, replacing any current document.
    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_path_with_encoding(path, None, cx);
    }

    pub(super) fn open_path_with_encoding(
        &mut self,
        path: PathBuf,
        encoding: Option<StorageEncoding>,
        cx: &mut Context<Self>,
    ) {
        self.close_language_service_document();
        self.line_ending_menu_anchor = None;
        self.encoding_menu_anchor = None;
        self.editor_controls_anchor = None;
        self.diagnostics_menu_anchor = None;
        self.lsp.format_on_save_in_flight = false;
        self.lsp.save_intent_after_format = None;
        self.pending_navigation = None;
        self.pending_lsp_navigation = None;
        self.navigation_history.clear();
        self.group_previews.values_mut().for_each(|state| {
            state.mode = None;
            state.synced = None;
        });
        self.preview_epoch += 1;
        self.doc = Document::loading(path.clone());
        self.reset_editor_group_views();
        self.recovery_prompt = None;
        self.invalidate_git_requests();
        self.git.gutter =
            GitGutterSnapshot::loading(path.to_string_lossy().to_string(), self.editor_revision());
        self.scroll_top = 0;
        self.scroll_visual_top = None;
        self.scroll_offset_y = 0.0;
        let path_str = path.to_string_lossy().to_string();
        let max_bytes = self.file_limit_bytes();
        let load = cx.background_executor().spawn(async move {
            load_editor_file_lifecycle_with_encoding_sync(&path_str, Some(max_bytes), encoding)
        });
        cx.spawn(async move |this, cx| {
            let result = load.await;
            let _ = this.update(cx, |this, cx| {
                let failed = result.is_err();
                this.preview_epoch += 1;
                this.doc = Self::document_from_load(path, result);
                this.reset_editor_group_views();
                if !failed {
                    this.apply_pending_session();
                    this.sync_language_service_document(cx);
                    if let Some(position) = this.pending_lsp_navigation.take() {
                        this.goto_lsp_position(position, cx);
                    } else if let Some(position) = this.pending_navigation.take() {
                        this.goto_position(position, cx);
                    }
                }
                if failed {
                    if let FileState::Error(message) = this.doc.file_state() {
                        notify(cx, "Open file failed", message);
                    } else if matches!(this.doc.file_state(), FileState::Missing) {
                        notify(cx, "Open file failed", "The file no longer exists.");
                    }
                }
                this.resync_syntax();
                this.refresh_git(cx);
                cx.emit(EditorEvent::Changed);
                this.emit_buffer_changed(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Re-stat the file; auto-reload if we have no unsaved edits, otherwise flag
    /// the conflict for the reload banner. Called when the tab is (re)activated.
    pub fn check_external(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.doc.path.clone() else {
            return;
        };
        let path_str = path.to_string_lossy().to_string();
        let stat = cx
            .background_executor()
            .spawn(async move { stat_editor_file_sync(&path_str) });
        cx.spawn(async move |this, cx| {
            let result = stat.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(EditorFileStat { identity, .. }) => {
                    match this.doc.observe_file(Some(Self::editor_identity(identity))) {
                        Ok(Some(FileLifecycleEvent::ReloadNeeded { .. })) => {
                            this.reload_from_disk(cx);
                        }
                        Ok(Some(FileLifecycleEvent::ConflictDetected { .. })) => {
                            this.refresh_git(cx);
                            cx.emit(EditorEvent::Changed);
                            cx.notify();
                        }
                        Ok(_) => {}
                        Err(error) => {
                            notify(cx, "File change detection failed", &error.to_string());
                            this.refresh_git(cx);
                        }
                    }
                }
                Err(EditorFileError::Missing { .. }) => {
                    if let Err(error) = this.doc.observe_file(None) {
                        notify(cx, "File change detection failed", &error.to_string());
                    } else {
                        this.refresh_git(cx);
                        cx.emit(EditorEvent::Changed);
                        cx.notify();
                    }
                }
                Err(error) => {
                    let message = error.to_string();
                    if let Err(lifecycle_error) =
                        this.doc.fail_file(FileState::Error(message.clone()))
                    {
                        notify(
                            cx,
                            "File change detection failed",
                            &lifecycle_error.to_string(),
                        );
                    } else {
                        notify(cx, "File change detection failed", &message);
                        this.refresh_git(cx);
                        cx.emit(EditorEvent::Changed);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn reload_from_disk(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.doc.path.clone() else {
            return;
        };
        self.line_ending_menu_anchor = None;
        self.encoding_menu_anchor = None;
        self.editor_controls_anchor = None;
        self.diagnostics_menu_anchor = None;
        self.lsp.format_on_save_in_flight = false;
        self.lsp.save_intent_after_format = None;
        self.invalidate_git_requests();
        self.git.gutter =
            GitGutterSnapshot::loading(path.to_string_lossy().to_string(), self.editor_revision());
        let path_str = path.to_string_lossy().to_string();
        let max_bytes = self.file_limit_bytes();
        let encoding = self
            .doc
            .file_format()
            .map(|format| Self::storage_encoding(format.encoding));
        let load = cx.background_executor().spawn(async move {
            load_editor_file_lifecycle_with_encoding_sync(&path_str, Some(max_bytes), encoding)
        });
        cx.spawn(async move |this, cx| {
            let result = load.await;
            let _ = this.update(cx, |this, cx| {
                this.preview_epoch += 1;
                let decision = if matches!(this.doc.file_state(), FileState::Conflict) {
                    ReloadDecision::DiscardBuffer
                } else {
                    ReloadDecision::Automatic
                };
                match result {
                    Ok(EditorLifecycleLoad::Text { snapshot }) => {
                        if let Err(error) = this
                            .doc
                            .reload_snapshot(Self::editor_snapshot(snapshot), decision)
                        {
                            notify(cx, "Reload failed", &error.to_string());
                        } else {
                            this.clamp_scroll();
                            this.resync_syntax();
                            this.sync_language_service_document(cx);
                            this.refresh_git(cx);
                            cx.emit(EditorEvent::Changed);
                            this.emit_buffer_changed(cx);
                            cx.notify();
                        }
                    }
                    other => {
                        this.close_language_service_document();
                        let path = this.doc.path.clone().unwrap_or_default();
                        this.doc = Self::document_from_load(path, other);
                        this.clamp_scroll();
                        this.resync_syntax();
                        this.refresh_git(cx);
                        cx.emit(EditorEvent::Changed);
                        this.emit_buffer_changed(cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.save_with_intent(SaveIntent::Normal, cx);
    }

    pub(super) fn overwrite_external(&mut self, cx: &mut Context<Self>) {
        self.save_with_intent(SaveIntent::OverwriteExternal, cx);
    }

    pub(super) fn save_with_intent(&mut self, intent: SaveIntent, cx: &mut Context<Self>) {
        let Some(path) = self.doc.path.clone() else {
            notify(cx, "Save", "This document has no file path.");
            return;
        };
        let Some(file_snapshot) = self.doc.file_snapshot().cloned() else {
            notify(
                cx,
                "Save failed",
                "This document has no accepted file snapshot.",
            );
            return;
        };
        if let Err(error) = self.doc.prepare_save(&file_snapshot.identity, intent) {
            notify(cx, "Save failed", &error.to_string());
            return;
        }
        if self.prefs.format_on_save() && !self.lsp.format_on_save_in_flight {
            self.apply_save_policy();
            self.lsp.format_on_save_in_flight = true;
            self.lsp.save_intent_after_format = Some(intent);
            self.request_language_service(LanguageServiceRequest::Formatting, cx);
            return;
        }
        let intent = if self.lsp.format_on_save_in_flight {
            self.lsp.save_intent_after_format.take().unwrap_or(intent)
        } else {
            intent
        };
        self.lsp.format_on_save_in_flight = false;
        let path_str = path.to_string_lossy().to_string();
        let revision_before_policy = self.editor_revision();
        self.apply_save_policy();
        if self.editor_revision() != revision_before_policy {
            self.refresh_git(cx);
        }
        let content = self.doc.text();
        let expected = Self::storage_identity(file_snapshot.identity.clone());
        let format = self.doc.file_format();
        let encoding = Self::storage_encoding(
            format
                .map(|format| format.encoding)
                .unwrap_or(file_snapshot.encoding),
        );
        let line_ending = Self::storage_line_ending(
            format
                .map(|format| format.line_ending)
                .unwrap_or(file_snapshot.line_ending),
        );
        let bom = Self::storage_bom(format.map(|format| format.bom).unwrap_or(file_snapshot.bom));
        let save_intent = match intent {
            SaveIntent::Normal => StorageSaveIntent::Normal,
            SaveIntent::OverwriteExternal => StorageSaveIntent::OverwriteExternal,
        };
        let write = cx.background_executor().spawn(async move {
            let current = stat_editor_file_sync(&path_str)?;
            if intent == SaveIntent::Normal && current.identity != expected {
                return Err(EditorFileError::ExternalChange {
                    expected,
                    actual: current.identity,
                });
            }
            save_editor_file_lifecycle_sync(
                &path_str,
                &content,
                encoding,
                line_ending,
                bom,
                &current.identity,
                save_intent,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = write.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(snapshot) => match this.doc.accept_saved(Self::editor_snapshot(snapshot)) {
                    Ok(FileLifecycleEvent::Saved { .. }) => {
                        this.refresh_git(cx);
                        cx.emit(EditorEvent::Saved);
                        cx.notify();
                    }
                    Ok(_) => {}
                    Err(error) => notify(cx, "Save failed", &error.to_string()),
                },
                Err(EditorFileError::ExternalChange { actual, .. }) => {
                    if let Err(error) = this.doc.observe_file(Some(Self::editor_identity(actual))) {
                        notify(cx, "Save failed", &error.to_string());
                    } else {
                        this.refresh_git(cx);
                        notify(
                            cx,
                            "Save failed",
                            "The file changed on disk; review the conflict before saving again.",
                        );
                        cx.emit(EditorEvent::Changed);
                        cx.notify();
                    }
                }
                Err(EditorFileError::Missing { .. }) => {
                    if let Err(error) = this.doc.observe_file(None) {
                        notify(cx, "Save failed", &error.to_string());
                    } else {
                        this.refresh_git(cx);
                        notify(cx, "Save failed", "The file no longer exists.");
                        cx.emit(EditorEvent::Changed);
                        cx.notify();
                    }
                }
                Err(EditorFileError::ReadOnly { .. }) => {
                    notify(cx, "Save failed", "The file is read-only.");
                }
                Err(error) => {
                    let message = error.to_string();
                    if let Err(lifecycle_error) =
                        this.doc.fail_file(FileState::Error(message.clone()))
                    {
                        notify(cx, "Save failed", &lifecycle_error.to_string());
                    } else {
                        notify(cx, "Save failed", &message);
                        cx.emit(EditorEvent::Changed);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn save_policy(&self) -> SavePolicy {
        SavePolicy {
            auto_save: self.prefs.auto_save(),
            auto_save_delay_ms: self.prefs.auto_save_delay_ms(),
            format_on_save: self.prefs.format_on_save(),
            trim_trailing_whitespace: self.prefs.trim_trailing_whitespace(),
            insert_final_newline: self.prefs.insert_final_newline(),
        }
    }

    /// Apply the configured local save normalizer to the canonical buffer so
    /// the accepted disk baseline and the in-memory text stay identical.
    pub(super) fn apply_save_policy(&mut self) {
        let policy = self.save_policy();
        if !(policy.format_on_save
            || policy.trim_trailing_whitespace
            || policy.insert_final_newline)
        {
            return;
        }
        let current = self.doc.text();
        let next = apply_text_policies(&current, policy);
        if next != current {
            let end = self.doc.snapshot().byte_len();
            let selections = self.doc.selection_set();
            let _ = self.doc.apply_edits(
                vec![Edit::new(TextRange::new(0, end), next)],
                selections,
                labonair_editor::EditSource::Format,
                Some("Apply save policies".to_string()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[test]
    fn unsupported_loads_never_create_editable_placeholder_content() {
        let path = PathBuf::from("asset.bin");
        let binary = EditorLifecycleLoad::Binary {
            identity: StorageFileIdentity::from_bytes(path.clone(), 1, b"binary"),
            capabilities: StorageFileCapabilities {
                can_read: true,
                can_edit: true,
                can_save: true,
            },
        };
        let document = EditorView::document_from_load(path.clone(), Ok(binary));
        assert_eq!(document.file_state(), &FileState::Binary);
        assert!(document.text().is_empty());
        assert!(!document.is_dirty());

        let oversized = EditorLifecycleLoad::TooLarge {
            identity: StorageFileIdentity::from_bytes(path.clone(), 1, b"large"),
            size: 11,
            limit: 10,
            capabilities: StorageFileCapabilities {
                can_read: true,
                can_edit: true,
                can_save: true,
            },
        };
        let document = EditorView::document_from_load(path, Ok(oversized));
        assert_eq!(document.file_state(), &FileState::TooLarge);
        assert!(document.text().is_empty());
        assert!(!document.is_dirty());
    }

    #[test]
    fn read_only_text_keeps_content_but_cannot_be_edited_or_saved() {
        let path = PathBuf::from("README.txt");
        let snapshot = StorageFileSnapshot {
            identity: StorageFileIdentity::from_bytes(path, 1, b"protected"),
            text: "protected".to_string(),
            line_ending: StorageLineEnding::Lf,
            encoding: labonair_filesystem::file::StorageEncoding::Utf8,
            bom: StorageBom::None,
            capabilities: StorageFileCapabilities {
                can_read: true,
                can_edit: false,
                can_save: false,
            },
        };
        let document = EditorView::document_from_load(
            PathBuf::from("README.txt"),
            Ok(EditorLifecycleLoad::Text { snapshot }),
        );
        assert_eq!(document.file_state(), &FileState::ReadOnly);
        assert_eq!(document.text(), "protected");
        assert!(!document.is_dirty());
        assert!(!document.file_capabilities().unwrap().can_edit);
    }

    #[test]
    fn missing_load_has_no_placeholder_text() {
        let document = EditorView::document_from_load(
            PathBuf::from("missing.txt"),
            Err(EditorFileError::Missing {
                path: PathBuf::from("missing.txt"),
            }),
        );
        assert_eq!(document.file_state(), &FileState::Missing);
        assert!(document.text().is_empty());
        assert!(!document.is_dirty());
    }

    #[test]
    fn clean_external_change_reloads_through_typed_lifecycle() {
        let mut document = Document::from_file(PathBuf::from("notes.txt"), "before", 1);
        let changed_identity =
            labonair_editor::lifecycle::FileIdentity::from_bytes("notes.txt", 2, b"after");
        assert!(matches!(
            document.observe_file(Some(changed_identity)),
            Ok(Some(FileLifecycleEvent::ReloadNeeded { .. }))
        ));
        assert_eq!(document.file_state(), &FileState::ReloadNeeded);

        let snapshot = labonair_editor::lifecycle::FileSnapshot::new(
            labonair_editor::lifecycle::FileIdentity::from_bytes("notes.txt", 2, b"after"),
            "after".to_string(),
            labonair_editor::lifecycle::LineEnding::Lf,
            labonair_editor::lifecycle::Encoding::Utf8,
            labonair_editor::lifecycle::Bom::None,
            FileCapabilities::editable(),
        );
        document
            .reload_snapshot(snapshot, ReloadDecision::Automatic)
            .unwrap();
        assert_eq!(document.file_state(), &FileState::Clean);
        assert_eq!(document.text(), "after");
    }

    #[test]
    fn dirty_external_change_enters_conflict_and_keep_preserves_buffer() {
        let mut document = Document::from_file(PathBuf::from("notes.txt"), "before", 1);
        document.set_caret(Position::new(0, 6), false);
        document.insert(" locally");
        let local_text = document.text();
        let changed_identity =
            labonair_editor::lifecycle::FileIdentity::from_bytes("notes.txt", 2, b"on disk");
        assert!(matches!(
            document.observe_file(Some(changed_identity)),
            Ok(Some(FileLifecycleEvent::ConflictDetected { .. }))
        ));
        assert_eq!(document.file_state(), &FileState::Conflict);
        document.keep_buffer().unwrap();
        assert_eq!(document.file_state(), &FileState::Dirty);
        assert_eq!(document.text(), local_text);
    }

    #[gpui::test]
    fn conflict_overwrite_action_saves_the_local_buffer(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!(
            "labonair-editor-overwrite-{}-{}.txt",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&path, "before").unwrap();

        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| this.open_path(path.clone(), cx));
        });
        cx.background_executor.run_until_parked();
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                assert_eq!(this.doc.file_state(), &FileState::Clean);
                this.doc.move_caret(Motion::DocEnd, false);
                this.doc.insert(" local");
            });
        });

        std::fs::write(&path, "external").unwrap();
        let external_identity = stat_editor_file_sync(&path.to_string_lossy())
            .expect("stat external edit")
            .identity;
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.doc
                    .observe_file(Some(EditorView::editor_identity(external_identity)))
                    .unwrap();
                assert_eq!(this.doc.file_state(), &FileState::Conflict);
            });
        });

        cx.update(|cx| {
            view.update(cx, |this, cx| this.overwrite_external(cx));
        });
        cx.background_executor.run_until_parked();
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                assert_eq!(this.doc.file_state(), &FileState::Clean);
                assert_eq!(this.doc.text(), "before local");
            });
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "before local");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn normal_save_preflight_refuses_an_external_identity() {
        let mut document = Document::from_file(PathBuf::from("notes.txt"), "before", 1);
        document.set_caret(Position::new(0, 6), false);
        document.insert(" locally");
        let current_identity =
            labonair_editor::lifecycle::FileIdentity::from_bytes("notes.txt", 2, b"on disk");
        assert!(matches!(
            document.prepare_save(&current_identity, SaveIntent::Normal),
            Err(labonair_editor::lifecycle::FileLifecycleError::ExternalChange { .. })
        ));
        document
            .prepare_save(&current_identity, SaveIntent::OverwriteExternal)
            .unwrap();
    }
}

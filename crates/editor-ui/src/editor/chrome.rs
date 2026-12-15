// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pane header entries, status line, menus, banners, breadcrumb and outline.

use super::*;

pub(super) const EDITOR_BREADCRUMB_MAX_PATH_CHARS: usize = 96;
pub(super) type CharacterPaletteEntry = (&'static str, &'static str);
pub(super) type CharacterPaletteGroup =
    (&'static str, &'static str, &'static [CharacterPaletteEntry]);

pub(super) const CHARACTER_PALETTE_GROUPS: &[CharacterPaletteGroup] = &[
    (
        "common",
        "Common Symbols",
        &[
            ("©", "Copyright sign"),
            ("®", "Registered sign"),
            ("™", "Trademark sign"),
            ("§", "Section sign"),
            ("¶", "Paragraph sign"),
            ("†", "Dagger"),
            ("‡", "Double dagger"),
            ("•", "Bullet"),
            ("…", "Ellipsis"),
            ("—", "Em dash"),
            ("–", "En dash"),
            ("·", "Middle dot"),
        ],
    ),
    (
        "math",
        "Mathematics",
        &[
            ("±", "Plus-minus"),
            ("×", "Multiplication sign"),
            ("÷", "Division sign"),
            ("≠", "Not equal to"),
            ("≤", "Less than or equal to"),
            ("≥", "Greater than or equal to"),
            ("∞", "Infinity"),
            ("√", "Square root"),
            ("∑", "Summation"),
            ("∏", "Product"),
        ],
    ),
    (
        "arrows",
        "Arrows",
        &[
            ("←", "Left arrow"),
            ("→", "Right arrow"),
            ("↑", "Up arrow"),
            ("↓", "Down arrow"),
            ("↔", "Left-right arrow"),
            ("⇒", "Right double arrow"),
            ("⇐", "Left double arrow"),
            ("↦", "Maps to"),
        ],
    ),
    (
        "greek",
        "Greek",
        &[
            ("α", "Alpha"),
            ("β", "Beta"),
            ("γ", "Gamma"),
            ("δ", "Delta"),
            ("λ", "Lambda"),
            ("π", "Pi"),
            ("σ", "Sigma"),
            ("Ω", "Omega"),
        ],
    ),
];

fn dispatch_editor_language_page(cx: &mut App) {
    labonair_commands::dispatch_user(
        cx,
        labonair_command_palette_core::command_ids::OPEN_PAGE,
        serde_json::json!({
            "page": labonair_editor::command_provider::LANGUAGE_PAGE_ID,
        }),
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EditorControl {
    Diagnostics,
    InlineDiagnostics,
    GitBlame,
    LineNumbers,
    Minimap,
    SelectionMenu,
    InlayHints,
    CodeLens,
    SemanticHighlights,
    VimMode,
    HelixMode,
}

impl EditorControl {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Diagnostics => "editor-control-diagnostics",
            Self::InlineDiagnostics => "editor-control-inline-diagnostics",
            Self::GitBlame => "editor-control-git-blame",
            Self::LineNumbers => "editor-control-line-numbers",
            Self::Minimap => "editor-control-minimap",
            Self::SelectionMenu => "editor-control-selections-menu",
            Self::InlayHints => "editor-control-inlay-hints",
            Self::CodeLens => "editor-control-code-lens",
            Self::SemanticHighlights => "editor-control-semantic-highlights",
            Self::VimMode => "editor-control-vim-mode",
            Self::HelixMode => "editor-control-helix-mode",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Diagnostics => "Diagnostics",
            Self::InlineDiagnostics => "Inline Diagnostics",
            Self::GitBlame => "Git Blame in Status Bar",
            Self::LineNumbers => "Line Numbers",
            Self::Minimap => "Minimap",
            Self::SelectionMenu => "Selections Menu",
            Self::InlayHints => "Inlay Hints",
            Self::CodeLens => "Code Lens",
            Self::SemanticHighlights => "Semantic Highlights",
            Self::VimMode => "Vim Mode",
            Self::HelixMode => "Helix Mode",
        }
    }
}

impl EditorControl {
    /// Controls render in groups separated by a divider (Zed-style).
    pub(super) fn group(self) -> u8 {
        match self {
            Self::LineNumbers | Self::Minimap | Self::SelectionMenu => 0,
            Self::Diagnostics | Self::InlineDiagnostics => 1,
            Self::InlayHints | Self::CodeLens | Self::SemanticHighlights => 2,
            Self::GitBlame => 3,
            Self::VimMode | Self::HelixMode => 4,
        }
    }
}

pub(super) fn available_editor_controls(
    capabilities: LanguageServiceCapabilities,
) -> Vec<EditorControl> {
    let mut controls = vec![
        EditorControl::LineNumbers,
        EditorControl::Minimap,
        EditorControl::SelectionMenu,
        EditorControl::Diagnostics,
        EditorControl::InlineDiagnostics,
    ];
    if capabilities.inlay_hints {
        controls.push(EditorControl::InlayHints);
    }
    if capabilities.code_lens && capabilities.execute_command {
        controls.push(EditorControl::CodeLens);
    }
    if capabilities.semantic_tokens {
        controls.push(EditorControl::SemanticHighlights);
    }
    controls.extend([
        EditorControl::GitBlame,
        EditorControl::VimMode,
        EditorControl::HelixMode,
    ]);
    controls
}

impl EditorView {
    pub(super) fn render_text_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let position = self.text_context_menu?;
        let view = cx.entity();
        let dismiss_view = view.clone();
        let dismiss = move |_window: &mut Window, cx: &mut App| {
            dismiss_view.update(cx, |this, cx| {
                this.text_context_menu = None;
                cx.notify();
            });
        };
        let has_selection = self
            .doc
            .selected_text()
            .is_some_and(|text| !text.is_empty());
        let mut items = Vec::new();

        let copy_view = view.clone();
        items.push(
            MenuItem::new("editor-copy", "Copy")
                .keybind(["⌘", "C"])
                .disabled(!has_selection)
                .on_click(move |_, _, cx| {
                    copy_view.update(cx, |this, cx| {
                        this.copy(cx);
                        this.text_context_menu = None;
                    });
                }),
        );
        let cut_view = view.clone();
        items.push(
            MenuItem::new("editor-cut", "Cut")
                .keybind(["⌘", "X"])
                .disabled(!has_selection)
                .on_click(move |_, _, cx| {
                    cut_view.update(cx, |this, cx| {
                        this.cut(cx);
                        this.text_context_menu = None;
                    });
                }),
        );
        let paste_view = view.clone();
        items.push(
            MenuItem::new("editor-paste", "Paste")
                .keybind(["⌘", "V"])
                .on_click(move |_, _, cx| {
                    paste_view.update(cx, |this, cx| {
                        this.paste(cx);
                        this.text_context_menu = None;
                    });
                }),
        );
        items.push(MenuItem::separator());

        let select_all_view = view.clone();
        items.push(
            MenuItem::new("editor-select-all", "Select All")
                .keybind(["⌘", "A"])
                .on_click(move |_, _, cx| {
                    select_all_view.update(cx, |this, cx| {
                        this.doc.select_all();
                        this.text_context_menu = None;
                        cx.notify();
                    });
                }),
        );
        let undo_view = view.clone();
        items.push(
            MenuItem::new("editor-undo", "Undo")
                .keybind(["⌘", "Z"])
                .on_click(move |_, _, cx| {
                    undo_view.update(cx, |this, cx| {
                        this.edit(cx, Document::undo);
                        this.text_context_menu = None;
                    });
                }),
        );
        let redo_view = view.clone();
        items.push(
            MenuItem::new("editor-redo", "Redo")
                .keybind(["⌘", "⇧", "Z"])
                .on_click(move |_, _, cx| {
                    redo_view.update(cx, |this, cx| {
                        this.edit(cx, Document::redo);
                        this.text_context_menu = None;
                    });
                }),
        );

        Some(context_menu(
            position,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        ))
    }

    pub(super) fn insert_character_from_palette(
        &mut self,
        character: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.character_palette_open = false;
        self.character_palette_group_open = None;
        if self.doc.can_edit() {
            let _ = self.execute_command(
                EditorCommand::Edit(EditIntent::Insert(character.to_owned())),
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn render_character_palette(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.character_palette_open {
            return None;
        }

        let view = cx.entity();
        let can_edit = self.doc.can_edit();
        let open_group = self.character_palette_group_open;
        let mut items = vec![MenuItem::label("Character Palette")];
        for (group_id, label, entries) in CHARACTER_PALETTE_GROUPS.iter().copied() {
            let choices = entries
                .iter()
                .enumerate()
                .map(|(index, (character, description))| {
                    let character = *character;
                    let view = view.clone();
                    MenuItem::new(format!("editor-character-{group_id}-{index}"), *description)
                        .detail(character)
                        .disabled(!can_edit)
                        .on_click(move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.insert_character_from_palette(character, cx);
                                this.focus(window);
                            });
                        })
                })
                .collect();
            let group_view = view.clone();
            let on_hover = move |source: SubmenuHoverSource,
                                 hovered: bool,
                                 _window: &mut Window,
                                 cx: &mut App| {
                group_view.update(cx, |this, cx| {
                    let changed = if hovered {
                        let was = this.character_palette_group_open;
                        this.character_palette_group_open = Some(group_id);
                        was != Some(group_id)
                    } else if source == SubmenuHoverSource::Flyout
                        && this.character_palette_group_open == Some(group_id)
                    {
                        this.character_palette_group_open = None;
                        true
                    } else {
                        false
                    };
                    if changed {
                        cx.notify();
                    }
                });
            };
            items.push(
                MenuItem::submenu(format!("editor-character-group-{group_id}"), label, choices)
                    .submenu_control(open_group == Some(group_id), on_hover),
            );
        }

        let dismiss_view = view;
        let dismiss = move |_window: &mut Window, cx: &mut App| {
            dismiss_view.update(cx, |this, cx| {
                this.character_palette_open = false;
                this.character_palette_group_open = None;
                cx.notify();
            });
        };
        let viewport = window.viewport_size();
        let anchor = gpui::point(
            px(((f32::from(viewport.width) - 220.0) / 2.0).max(8.0)),
            px(((f32::from(viewport.height) - 150.0) / 2.0).max(8.0)),
        );
        Some(context_menu(
            anchor,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        ))
    }

    pub(super) fn render_conflict_banner(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.read(cx);
        let c = Palette::from_theme(theme);
        let banner = banner(Severity::Warning, c)
            .child("This file changed on disk since you started editing.");
        let banner = if self.lsp.format_on_save_in_flight {
            banner.child(
                button_disabled(
                    "conflict-overwrite",
                    c,
                    ButtonVariant::Outlined,
                    ButtonSize::Xs,
                )
                .child("Overwrite"),
            )
        } else {
            banner.child(
                button(
                    "conflict-overwrite",
                    c,
                    ButtonVariant::Outlined,
                    ButtonSize::Xs,
                )
                .child("Overwrite")
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.overwrite_external(cx))),
            )
        };
        banner
            .child(
                button(
                    "conflict-reload",
                    c,
                    ButtonVariant::Outlined,
                    ButtonSize::Xs,
                )
                .child("Reload (discard my changes)")
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.reload_from_disk(cx))),
            )
            .child(
                button("conflict-keep", c, ButtonVariant::Outlined, ButtonSize::Xs)
                    .child("Keep mine")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        match this.doc.keep_buffer() {
                            Ok(FileLifecycleEvent::DirtyChanged { .. }) => {
                                cx.emit(EditorEvent::Changed);
                                cx.notify();
                            }
                            Ok(_) => {}
                            Err(error) => notify(cx, "Conflict action failed", &error.to_string()),
                        }
                    })),
            )
    }

    /// Render the file-lifecycle state without putting non-text content into
    /// the editable buffer. Binary, oversized, missing and failed loads use a
    /// dedicated status surface; read-only text remains visible with editing
    /// disabled by the editor-owned lifecycle.
    pub(super) fn render_file_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.doc.file_state();
        let theme = self.theme.read(cx);
        let palette = Palette::from_theme(theme);
        let path = self
            .doc
            .path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "this file".to_string());

        let (severity, message, retry) = match state {
            FileState::Loading => (Severity::Info, "Loading file…".to_string(), false),
            FileState::ReadOnly => (
                Severity::Info,
                format!("{path} is read-only. Editing and saving are disabled."),
                false,
            ),
            FileState::ReloadNeeded => (
                Severity::Warning,
                "This file changed on disk and will be reloaded.".to_string(),
                false,
            ),
            FileState::Missing => (
                Severity::Error,
                format!("{path} is missing. No file content was replaced."),
                true,
            ),
            FileState::Binary => (
                Severity::Warning,
                format!("{path} is a binary file and cannot be edited as text."),
                false,
            ),
            FileState::TooLarge => (
                Severity::Warning,
                format!("{path} is too large for the editor."),
                false,
            ),
            FileState::Error(message) => (Severity::Error, message.clone(), true),
            FileState::New | FileState::Clean | FileState::Dirty | FileState::Conflict => {
                return None
            }
        };

        let action = retry.then(|| {
            let button_path = self.doc.path.clone();
            button(
                "file-state-retry",
                palette,
                ButtonVariant::Outlined,
                ButtonSize::Xs,
            )
            .child("Retry")
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                if let Some(path) = button_path.clone() {
                    this.open_path(path, cx);
                }
            }))
            .into_any_element()
        });
        let status_banner = banner(severity, palette)
            .child(message)
            .children(action)
            .into_any_element();

        let terminal = matches!(
            state,
            FileState::Loading
                | FileState::Missing
                | FileState::Binary
                | FileState::TooLarge
                | FileState::Error(_)
        );
        Some(if terminal {
            div()
                .flex_1()
                .items_center()
                .justify_center()
                .px_6()
                .child(div().max_w(px(640.0)).w_full().child(status_banner))
                .into_any_element()
        } else {
            status_banner
        })
    }

    pub(super) fn restore_recovery(&mut self, cx: &mut Context<Self>) {
        let Some(recovery) = self.recovery_prompt.clone() else {
            return;
        };
        let before = self.editor_revision();
        let dirty_before = self.doc.is_dirty();
        let selections = self.doc.selection_set();
        let end = self.doc.snapshot().byte_len();
        if self.doc.apply_edits(
            vec![Edit::new(TextRange::new(0, end), recovery.content)],
            selections,
            labonair_editor::EditSource::External,
            Some("Restore unsaved editor buffer".to_string()),
        ) {
            self.recovery_prompt = None;
            self.finish_command(before, dirty_before, self.doc.selection_set(), true, cx);
        }
    }

    pub(super) fn discard_recovery(&mut self, cx: &mut Context<Self>) {
        self.recovery_prompt = None;
        cx.notify();
    }

    pub(super) fn render_recovery_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let recovery = self.recovery_prompt.as_ref()?;
        let theme = self.theme.read(cx);
        let palette = Palette::from_theme(theme);
        Some(
            banner(Severity::Info, palette)
                .child(SharedString::from(format!(
                    "Unsaved changes are available for {}.",
                    recovery.path
                )))
                .child(
                    button(
                        "editor-recovery-restore",
                        palette,
                        ButtonVariant::Filled,
                        ButtonSize::Xs,
                    )
                    .child("Restore")
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            this.restore_recovery(cx);
                        },
                    )),
                )
                .child(
                    button(
                        "editor-recovery-discard",
                        palette,
                        ButtonVariant::Subtle,
                        ButtonSize::Xs,
                    )
                    .child("Discard")
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            this.discard_recovery(cx);
                        },
                    )),
                )
                .into_any_element(),
        )
    }

    /// The schema or diagnostic hover tooltip — a small floating card
    /// glued to the last mouse position, shown only while
    /// [`Self::hover`] is `Some`. A window-relative absolute overlay rather
    /// than GPUI's trigger-based `.tooltip()` widget: that widget attaches
    /// to one fixed element, but the hover target here is a specific
    /// character position inside one big text-row div, which
    /// [`Self::update_hover`] already resolves on every mouse move.
    pub(super) fn render_hover_tooltip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (pos, desc) = self.hover.clone()?;
        let theme = self.theme.read(cx);
        let (card, fg, border) = (theme.card(), theme.foreground(), theme.border());
        let shadow = labonair_ui_kit::Palette::from_theme(theme).popover_shadow();
        let origin = self.bounds.map(|b| b.origin).unwrap_or_default();
        Some(
            div()
                .absolute()
                .top(pos.y - origin.y + px(16.0))
                .left(pos.x - origin.x)
                .max_w(px(320.0))
                .px_2()
                .py_1()
                .rounded_sm()
                .border_1()
                .border_color(border)
                .bg(card)
                .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                .text_color(fg)
                .shadow(shadow)
                .child(desc),
        )
    }

    /// Compact editor-owned controls hosted by the registered global statusbar
    /// item. Cursor, language, file format, diagnostics, and mode state remain
    /// owned by this editor view.
    pub(super) fn render_editor_status(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.read(cx);
        let palette = Palette::from_theme(theme);
        let snapshot = self.doc.snapshot();
        let selection_set = self.doc.selection_set();
        let selected_chars = selection_set
            .ranges(&snapshot)
            .iter()
            .map(|range| snapshot.text_range(*range).chars().count())
            .sum::<usize>();
        let info = |id: &'static str, text: String| {
            button_disabled(id, palette, ButtonVariant::Info, ButtonSize::Xxs)
                .child(SharedString::from(text))
        };
        let mut left = div().flex().items_center().gap_1();
        if self.prefs.show_cursor_position() {
            left = left.child(
                button(
                    "editor-cursor-position",
                    palette,
                    ButtonVariant::Info,
                    ButtonSize::Xxs,
                )
                .child(SharedString::from(format!(
                    "Ln {}, Col {}",
                    self.doc.cursor.line + 1,
                    self.doc.cursor.column + 1
                )))
                .tooltip(|window, cx| Tooltip::new("Go to Line/Column").build(window, cx))
                .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                    labonair_commands::dispatch_user(
                        cx,
                        labonair_editor::command_ids::GO_TO_LINE,
                        serde_json::Value::Null,
                    );
                })),
            );
        }
        if self.prefs.show_selection_stats() {
            if self.prefs.show_cursor_position() {
                left = left.child(info("editor-separator", "·".into()));
            }
            left = left.child(info(
                "editor-selection-stats",
                format!(
                    "{} selection{} · {} chars",
                    selection_set.len(),
                    if selection_set.len() == 1 { "" } else { "s" },
                    selected_chars
                ),
            ));
        }
        if let Some(vim) = self.vim.as_ref() {
            let label = vim.command_line().map_or_else(
                || {
                    let status = vim.status();
                    if status.is_empty() {
                        "NORMAL".to_string()
                    } else {
                        status
                    }
                },
                |(prefix, text)| format!("{prefix}{text}"),
            );
            left = left.child(info("editor-vim-status", format!("VIM · {label}")));
        }
        if let Some(helix) = self.helix.as_ref() {
            left = left.child(info(
                "editor-helix-status",
                format!("HELIX · {}", helix.status()),
            ));
        }
        let language = self.doc.language;
        let language_trigger = button(
            "editor-language-menu",
            palette,
            ButtonVariant::Info,
            ButtonSize::Xxs,
        )
        .child(SharedString::from(language.label()))
        .tooltip(|window, cx| {
            Tooltip::new("Language mode, syntax and language server").build(window, cx)
        })
        .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
            dispatch_editor_language_page(cx);
            cx.stop_propagation();
        }));
        let mut right = div()
            .flex()
            .items_center()
            .gap_1()
            .child(language_trigger)
            .child(info(
                "editor-line-count",
                format!("{} lines", snapshot.line_count()),
            ));
        if language_service_controls_available(&self.lsp.snapshot) {
            let service_label = language_service_status_label(self.lsp.snapshot.status);
            let trigger = button(
                "editor-language-service-status",
                palette,
                ButtonVariant::Info,
                ButtonSize::Xxs,
            )
            .child(SharedString::from(format!("LSP · {service_label}")))
            .tooltip(|window, cx| {
                Tooltip::new("Language service status and controls").build(window, cx)
            })
            .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                dispatch_editor_language_page(cx);
                cx.stop_propagation();
            }));
            right = right.child(trigger);
        }
        if self.lsp.diagnostics_revision == Some(snapshot.revision()) {
            let (errors, warnings) =
                project_diagnostic_error_warning_counts(&self.lsp.diagnostic_registry);
            let label = if errors == 0 && warnings == 0 {
                "✓".to_string()
            } else {
                format!("{errors} errors · {warnings} warnings")
            };
            let tooltip = if errors == 0 && warnings == 0 {
                "No errors or warnings in open buffers · Open project diagnostics"
            } else {
                "Open project diagnostics"
            };
            right = right.child(
                button(
                    "editor-diagnostics-status",
                    palette,
                    ButtonVariant::Info,
                    ButtonSize::Xxs,
                )
                .child(SharedString::from(label))
                .tooltip(move |window, cx| Tooltip::new(tooltip).build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                        this.diagnostics_menu_anchor = Some(Point {
                            x: event.position.x,
                            y: event.position.y + px(4.0),
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
            );
        }
        if let Some(blame) = self.git.blame.as_ref().filter(|blame| {
            self.git_blame_enabled()
                && blame.revision == snapshot.revision()
                && blame.line == self.doc.cursor.line
                && self.current_git_path().as_deref() == Some(blame.path.as_str())
        }) {
            let label = git_blame_status_label(blame);
            let tooltip = format!(
                "{} · {}\nCommit {}\n{}",
                blame.author,
                labonair_util::time::ago(
                    blame.author_time,
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |duration| duration.as_secs() as i64),
                ),
                blame.commit,
                blame.summary
            );
            right = right.child(
                info("editor-git-blame-status", label)
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx)),
            );
        }
        let file_format = match self.doc.file_state() {
            FileState::Clean
            | FileState::Dirty
            | FileState::Conflict
            | FileState::ReadOnly
            | FileState::Missing => self.doc.file_format(),
            _ => None,
        };
        if let Some(format) = file_format {
            let ending_label = format.line_ending.as_str();
            let can_change_line_ending = self.doc.can_edit()
                && matches!(
                    self.doc.file_state(),
                    FileState::Clean | FileState::Dirty | FileState::Conflict
                );
            if can_change_line_ending {
                let trigger = button(
                    "editor-line-ending-menu",
                    palette,
                    ButtonVariant::Info,
                    ButtonSize::Xxs,
                )
                .child(SharedString::from(ending_label))
                .tooltip(|window, cx| Tooltip::new("Change line ending").build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                        this.line_ending_menu_anchor = Some(Point {
                            x: event.position.x,
                            y: event.position.y + px(4.0),
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
                right = right.child(trigger);
            } else {
                right = right.child(info("editor-line-ending", ending_label.to_string()));
            }
            let can_reopen_encoding = self.doc.path.is_some()
                && matches!(
                    self.doc.file_state(),
                    FileState::Clean | FileState::ReadOnly
                );
            if can_reopen_encoding {
                let trigger = button(
                    "editor-encoding-menu",
                    palette,
                    ButtonVariant::Info,
                    ButtonSize::Xxs,
                )
                .child(SharedString::from(format.encoding.as_str()))
                .tooltip(|window, cx| Tooltip::new("Reopen with encoding").build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                        this.encoding_menu_anchor = Some(Point {
                            x: event.position.x,
                            y: event.position.y + px(4.0),
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
                right = right.child(trigger);
            } else {
                right = right.child(info(
                    "editor-encoding",
                    format.encoding.as_str().to_string(),
                ));
            }
            if format.bom != labonair_editor::lifecycle::Bom::None {
                right = right.child(info("editor-bom", "BOM".to_string()));
            }
        }
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(left)
            .child(div().w(px(1.0)).h(px(14.0)).bg(palette.border))
            .child(right)
            .into_any_element()
    }

    /// Render the editor-owned status controls inside the application's
    /// registered statusbar item. Popup state and actions remain with Editor.
    pub fn render_statusbar(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::from_theme(self.theme.read(cx));
        let menus = self
            .render_line_ending_menu(palette, cx)
            .into_iter()
            .chain(self.render_encoding_menu(palette, cx))
            .chain(self.render_diagnostics_menu(palette, cx));
        div()
            .relative()
            .flex()
            .items_center()
            .child(self.render_editor_status(cx))
            .children(menus)
            .into_any_element()
    }

    pub(super) fn set_language_mode(&mut self, language: Language, cx: &mut Context<Self>) {
        if !self.doc.set_language(language) {
            cx.notify();
            return;
        }
        self.close_language_service_document();
        self.resync_syntax();
        self.symbol_cache = None;
        self.display_layout_cache = None;
        self.folds.clear();
        self.server_fold_ranges.clear();
        self.sync_language_service_document(cx);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    pub(super) fn render_line_ending_menu(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let anchor = self.line_ending_menu_anchor?;
        if !matches!(
            self.doc.file_state(),
            FileState::Clean | FileState::Dirty | FileState::Conflict
        ) {
            return None;
        }
        let current = self.doc.file_format()?.line_ending;
        let can_edit = self.doc.can_edit()
            && matches!(
                self.doc.file_state(),
                FileState::Clean | FileState::Dirty | FileState::Conflict
            );
        let editor = cx.entity();
        let item_editor = editor.clone();
        let item = move |line_ending: LineEnding, id: &'static str| {
            let editor = item_editor.clone();
            MenuItem::new(id, line_ending.as_str())
                .checked(current == line_ending)
                .disabled(!can_edit)
                .on_click(move |_, _window, app| {
                    editor.update(app, |this, cx| {
                        this.line_ending_menu_anchor = None;
                        cx.notify();
                    });
                    labonair_commands::dispatch_user(
                        app,
                        labonair_editor::command_ids::SET_EOL,
                        serde_json::json!({"eol": line_ending.id()}),
                    );
                })
        };
        let dismiss_editor = editor;
        let dismiss = move |_window: &mut Window, app: &mut App| {
            dismiss_editor.update(app, |this, cx| {
                this.line_ending_menu_anchor = None;
                cx.notify();
            });
        };
        Some(popover_menu(
            anchor,
            palette,
            dismiss,
            vec![
                MenuItem::label("Line endings"),
                item(LineEnding::Lf, "editor-line-ending-lf"),
                item(LineEnding::CrLf, "editor-line-ending-crlf"),
                item(LineEnding::Cr, "editor-line-ending-cr"),
            ],
        ))
    }

    pub(super) fn render_encoding_menu(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let anchor = self.encoding_menu_anchor?;
        let current = self.doc.file_format()?.encoding;
        self.doc.path.as_ref()?;
        let can_reopen = matches!(
            self.doc.file_state(),
            FileState::Clean | FileState::ReadOnly
        );
        let editor = cx.entity();
        let item_editor = editor.clone();
        let item = move |encoding: StorageEncoding, id: &'static str| {
            let editor = item_editor.clone();
            MenuItem::new(id, encoding.as_str())
                .checked(current == EditorView::editor_encoding(encoding))
                .disabled(!can_reopen)
                .on_click(move |_, _window, app| {
                    editor.update(app, |this, cx| {
                        this.encoding_menu_anchor = None;
                        cx.notify();
                    });
                    labonair_commands::dispatch_user(
                        app,
                        labonair_editor::command_ids::SET_ENCODING,
                        serde_json::json!({
                            "encoding": EditorView::editor_encoding(encoding).id(),
                        }),
                    );
                })
        };
        let dismiss_editor = editor;
        let dismiss = move |_window: &mut Window, app: &mut App| {
            dismiss_editor.update(app, |this, cx| {
                this.encoding_menu_anchor = None;
                cx.notify();
            });
        };
        Some(popover_menu(
            anchor,
            palette,
            dismiss,
            vec![
                MenuItem::label("Reopen with encoding"),
                item(StorageEncoding::Utf8, "editor-encoding-utf8"),
                item(StorageEncoding::Utf16Le, "editor-encoding-utf16le"),
                item(StorageEncoding::Utf16Be, "editor-encoding-utf16be"),
                item(StorageEncoding::Windows1252, "editor-encoding-windows1252"),
                item(StorageEncoding::ShiftJis, "editor-encoding-shiftjis"),
            ],
        ))
    }

    /// The editor's entries in its pane header, for the view group the pane
    /// shows. A pane that is not the interactive one shows no pressed state;
    /// pressing in it focuses its group first.
    pub fn pane_header(
        &mut self,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> HeaderContribution {
        let focused = self.active_group() == group;
        let mut header = HeaderContribution::default();
        if self.breadcrumbs_visible() {
            let palette = Palette::from_theme(self.theme.read(cx));
            let snapshot = self.doc.snapshot();
            let symbols = self.symbols_for_snapshot(&snapshot);
            let state = build_breadcrumb_state(
                self.doc.file_state(),
                self.doc.path.as_deref(),
                &symbols,
                self.doc.cursor.line,
                EDITOR_BREADCRUMB_MAX_PATH_CHARS,
            );
            header.detail = Some(self.render_breadcrumb(state, palette, cx));
        }

        let preview_active = self.preview_active();
        let quick_actions = self.prefs.toolbar_quick_actions() && !preview_active;
        let view = cx.entity();
        if self
            .preview_kind()
            .is_some_and(|kind| kind.has_source_form())
        {
            let (icon, tip) = if preview_active {
                (IconName::FileCode, "Show Source (⌘⇧V)")
            } else {
                (IconName::Eye, "Show Preview (⌘⇧V)")
            };
            let view = view.clone();
            header.action(
                HeaderAction::icon("preview", icon, tip, move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        let _ = this.dispatch_registered_command(
                            labonair_editor::command_ids::TOGGLE_PREVIEW,
                            cx,
                        );
                    });
                })
                .selected(preview_active),
            );
        }
        if self.doc.temporary_read_only() {
            let view = view.clone();
            header.action(HeaderAction::label(
                "read-only",
                "Read only",
                "Allow editing",
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        let _ = this.dispatch_registered_command(
                            labonair_editor::command_ids::TOGGLE_READ_ONLY,
                            cx,
                        );
                    });
                },
            ));
        }
        if quick_actions {
            let view = view.clone();
            header.action(
                HeaderAction::icon(
                    "search",
                    IconName::MagnifyingGlass,
                    "Find in Buffer",
                    move |_, window, cx| {
                        view.update(cx, |this, cx| this.toggle_buffer_search(window, cx));
                    },
                )
                .selected(focused && self.find.buffer_search_open),
            );
        }
        if !preview_active
            && self.prefs.toolbar_code_actions()
            && self.lsp.snapshot.capabilities.code_actions
        {
            let view = view.clone();
            header.action(
                HeaderAction::icon(
                    "code-actions",
                    IconName::Sparkle,
                    "Code Actions",
                    move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            let _ = this.dispatch_registered_command(
                                labonair_editor::command_ids::CODE_ACTION,
                                cx,
                            );
                        });
                    },
                )
                .selected(focused && self.lsp.code_actions.is_some()),
            );
        }
        if !preview_active && self.selections_menu_enabled() {
            let view = view.clone();
            header.action(
                HeaderAction::icon(
                    "selections",
                    IconName::CursorIBeam,
                    "Selections",
                    move |at, _, cx| {
                        view.update(cx, |this, cx| {
                            this.selection_menu_anchor = match this.selection_menu_anchor {
                                Some(_) => None,
                                None => Some(Point {
                                    x: at.x,
                                    y: at.y + px(4.0),
                                }),
                            };
                            cx.notify();
                        });
                    },
                )
                .selected(focused && self.selection_menu_anchor.is_some())
                .opens_menu(),
            );
        }
        if quick_actions {
            let view = view.clone();
            header.action(
                HeaderAction::icon(
                    "controls",
                    IconName::Settings,
                    "Editor Controls",
                    move |at, _, cx| {
                        view.update(cx, |this, cx| {
                            this.editor_controls_anchor = match this.editor_controls_anchor {
                                Some(_) => None,
                                None => Some(Point {
                                    x: at.x,
                                    y: at.y + px(4.0),
                                }),
                            };
                            cx.notify();
                        });
                    },
                )
                .selected(focused && self.editor_controls_anchor.is_some())
                .opens_menu(),
            );
        }
        header
    }

    pub(super) fn render_editor_controls_menu(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let anchor = self.editor_controls_anchor?;
        let editor = cx.entity();
        let mut items = Vec::new();
        let mut last_group = None;
        for control in available_editor_controls(self.lsp.snapshot.capabilities) {
            let editor = editor.clone();
            if last_group.is_some_and(|g| g != control.group()) {
                items.push(MenuItem::separator());
            }
            last_group = Some(control.group());
            items.push(
                MenuItem::new(control.id(), control.label())
                    .toggled(self.editor_control_enabled(control))
                    .on_click(move |_, _window, app| {
                        editor.update(app, |this, cx| {
                            this.editor_controls_anchor = None;
                            this.toggle_editor_control(control, cx);
                        });
                    }),
            );
        }
        let dismiss_editor = editor;
        let dismiss = move |_window: &mut Window, app: &mut App| {
            dismiss_editor.update(app, |this, cx| {
                this.editor_controls_anchor = None;
                cx.notify();
            });
        };
        Some(popover_menu(anchor, palette, dismiss, items))
    }

    pub(super) fn render_selection_menu(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.selections_menu_enabled() {
            return None;
        }
        let anchor = self.selection_menu_anchor?;
        let editor = cx.entity();
        let command_item = |id: CommandId, label: &'static str, disabled: bool| {
            let editor = editor.clone();
            MenuItem::new(id.action_name(), label)
                .disabled(disabled)
                .on_click(move |_, _window, app| {
                    editor.update(app, |this, cx| {
                        this.selection_menu_anchor = None;
                        let _ = this.dispatch_registered_command(id, cx);
                        cx.notify();
                    });
                })
        };
        let go_to_line_editor = editor.clone();
        let has_git_hunks =
            !self.git.gutter.hunks.is_empty() && self.git_snapshot_is_current(&self.git.gutter);
        let show_outline = editor.clone();
        let outline_item = MenuItem::new("editor-open-symbol-outline", "Go to Symbol").on_click(
            move |_, _window, app| {
                show_outline.update(app, |this, cx| {
                    this.selection_menu_anchor = None;
                    this.outline_open = true;
                    cx.notify();
                });
            },
        );
        let dismiss_editor = editor.clone();
        let dismiss = move |_window: &mut Window, app: &mut App| {
            dismiss_editor.update(app, |this, cx| {
                this.selection_menu_anchor = None;
                cx.notify();
            });
        };
        let items = vec![
            MenuItem::label("Selections"),
            command_item(
                labonair_editor::command_ids::SELECT_ALL,
                "Select All",
                false,
            ),
            command_item(
                labonair_editor::command_ids::SELECT_NEXT_OCCURRENCE,
                "Select Next Occurrence",
                false,
            ),
            command_item(
                labonair_editor::command_ids::SELECT_PREVIOUS_OCCURRENCE,
                "Select Previous Occurrence",
                false,
            ),
            command_item(
                labonair_editor::command_ids::SELECT_ALL_OCCURRENCES,
                "Select All Occurrences",
                false,
            ),
            command_item(
                labonair_editor::command_ids::EXPAND_SELECTION,
                "Expand Selection",
                false,
            ),
            command_item(
                labonair_editor::command_ids::SHRINK_SELECTION,
                "Shrink Selection",
                false,
            ),
            command_item(
                labonair_editor::command_ids::ADD_CURSOR_ABOVE,
                "Add Cursor Above",
                false,
            ),
            command_item(
                labonair_editor::command_ids::ADD_CURSOR,
                "Add Cursor Below",
                false,
            ),
            MenuItem::separator(),
            MenuItem::label("Navigation and Lines"),
            outline_item,
            MenuItem::new("editor::GoToLine", "Go to Line/Column…").on_click(
                move |_, _window, app| {
                    go_to_line_editor.update(app, |this, cx| {
                        this.selection_menu_anchor = None;
                        cx.notify();
                    });
                    labonair_commands::dispatch_user(
                        app,
                        labonair_editor::command_ids::GO_TO_LINE,
                        serde_json::Value::Null,
                    );
                },
            ),
            command_item(
                labonair_editor::command_ids::NEXT_DIAGNOSTIC,
                "Next Problem",
                false,
            ),
            command_item(
                labonair_editor::command_ids::PREVIOUS_DIAGNOSTIC,
                "Previous Problem",
                false,
            ),
            command_item(
                labonair_editor::command_ids::NEXT_GIT_CHANGE,
                "Next Hunk",
                !has_git_hunks,
            ),
            command_item(
                labonair_editor::command_ids::PREVIOUS_GIT_CHANGE,
                "Previous Hunk",
                !has_git_hunks,
            ),
            command_item(
                labonair_editor::command_ids::MOVE_LINES_UP,
                "Move Line Up",
                false,
            ),
            command_item(
                labonair_editor::command_ids::MOVE_LINES,
                "Move Line Down",
                false,
            ),
            command_item(
                labonair_editor::command_ids::DUPLICATE_SELECTION,
                "Duplicate Selection",
                false,
            ),
        ];
        Some(popover_menu(anchor, palette, dismiss, items))
    }

    /// Render the editor-local path and current symbol context. This is part
    /// of the editor surface, not a new shell chrome zone.
    pub(super) fn render_breadcrumb(
        &self,
        state: BreadcrumbState,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut row = div()
            .id("editor-breadcrumb")
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
            .text_color(palette.muted);

        match state {
            BreadcrumbState::Empty => {
                row = row.child(SharedString::from("Untitled buffer"));
            }
            BreadcrumbState::Loading => {
                row = row.child(SharedString::from("Loading…"));
            }
            BreadcrumbState::Missing(path) => {
                row = row.child(SharedString::from(match path {
                    Some(path) => format!("Missing · {}", path.label),
                    None => "Missing file".to_string(),
                }));
            }
            BreadcrumbState::Error(path) => {
                row = row.child(SharedString::from(match path {
                    Some(path) => format!("Unable to load · {}", path.label),
                    None => "Unable to load file".to_string(),
                }));
            }
            BreadcrumbState::Ready { path, symbol } => {
                let has_path = path.is_some();
                let has_symbol = symbol.is_some();
                if let Some(path) = path {
                    let full_path = path.full_path.clone();
                    let copy_path = full_path.clone();
                    let file_name = std::path::Path::new(&full_path)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(&path.label)
                        .to_string();
                    row = row.child(
                        div()
                            .id("editor-breadcrumb-path")
                            .min_w_0()
                            .max_w(px(320.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(palette.muted)
                            .tooltip(move |window, cx| {
                                Tooltip::new(format!(
                                    "{} · right-click to copy absolute path",
                                    full_path
                                ))
                                .build(window, cx)
                            })
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |_this, _event: &MouseDownEvent, _window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_path.clone(),
                                    ));
                                    cx.stop_propagation();
                                }),
                            )
                            .child(SharedString::from(file_name)),
                    );
                }

                if let Some(symbol) = symbol {
                    if has_path {
                        row = row.child(
                            div()
                                .flex_shrink_0()
                                .text_color(palette.muted)
                                .child(SharedString::from("›")),
                        );
                    }
                    let line = symbol.line;
                    let is_heading = symbol.kind == labonair_editor::symbols::SymbolKind::Heading;
                    let label = if is_heading {
                        format!("# {}", symbol.name)
                    } else {
                        format!("{}: {}", symbol.kind.label(), symbol.name)
                    };
                    let tooltip = format!("Go to {} at line {}", symbol.name, line + 1);
                    let symbol_color = if is_heading {
                        palette.warning
                    } else {
                        palette.fg
                    };
                    row = row.child(
                        div()
                            .min_w_0()
                            .max_w(px(320.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .child(
                                button(
                                    ("editor-breadcrumb-symbol", line),
                                    palette,
                                    ButtonVariant::Transparent,
                                    ButtonSize::Xs,
                                )
                                .text_color(symbol_color)
                                .child(SharedString::from(label))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tooltip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, window, cx| {
                                        this.focus(window);
                                        this.goto_line(line, cx);
                                    },
                                )),
                            ),
                    );
                }

                if !has_path && !has_symbol {
                    row = row.child(SharedString::from("No file or symbol context"));
                }
            }
        }

        row.on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
            this.outline_open = true;
            cx.notify();
        }))
        .tooltip(|window, cx| Tooltip::new("Open Symbol Outline").build(window, cx))
        .into_any_element()
    }

    pub(super) fn render_outline(
        &self,
        symbols: &[labonair_editor::DocumentSymbol],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = symbols.iter().enumerate().take(80).map(|(index, symbol)| {
            let line = symbol.line;
            button(
                ("editor-outline-symbol", index),
                palette,
                ButtonVariant::Subtle,
                ButtonSize::Xs,
            )
            .w_full()
            .justify_start()
            .child(SharedString::from(format!(
                "{}  {}",
                symbol.kind.label(),
                symbol.name
            )))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.doc.set_caret(Position::new(line, 0), false);
                this.outline_open = false;
                this.ensure_cursor_visible(cx);
                cx.emit(EditorEvent::Changed);
                cx.notify();
            }))
        });
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(220.0))
            .min_h_0()
            .border_l_1()
            .border_color(palette.border)
            .bg(palette.sidebar)
            .child(
                div()
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .px_3()
                    .border_b_1()
                    .border_color(palette.border)
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(palette.fg)
                    .child("Outline"),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .p_1()
                    .children(rows),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use crate::editor::test_support::*;
    use gpui::{Task, TestAppContext};
    use labonair_commands::{CommandServices, Commands};
    use labonair_commands_core::{Access, Actor, ArgKind, ArgSpec, CommandDescriptor, Scope};

    #[gpui::test]
    fn language_status_click_dispatches_open_page(cx: &mut TestAppContext) {
        let window = cx
            .add_empty_window()
            .update(|window, _| window.window_handle());
        let calls = Rc::new(RefCell::new(Vec::new()));
        let recorded = calls.clone();
        cx.update(|cx| {
            let mut commands = Commands::default();
            assert!(commands
                .register(
                    CommandDescriptor::new(
                        labonair_command_palette_core::command_ids::OPEN_PAGE,
                        "Open Command Palette Page",
                        "Application",
                    )
                    .with_arg(ArgSpec::required(
                        "page",
                        ArgKind::String,
                        "Palette page id",
                    ))
                    .with_access(Access::Change)
                    .with_scope(Scope::Window),
                    Rc::new(move |call, _| {
                        recorded.borrow_mut().push((call.actor, call.args));
                        Task::ready(Ok(serde_json::Value::Null))
                    }),
                )
                .is_ok());
            cx.set_global(commands);
            cx.set_global(CommandServices {
                main_window: Some(window),
                ..Default::default()
            });
        });

        cx.update(dispatch_editor_language_page);
        cx.run_until_parked();

        let language_page = labonair_editor::command_provider::language_submenu(None)
            .descriptor
            .id;
        assert_eq!(
            &*calls.borrow(),
            &[(Actor::User, serde_json::json!({"page": language_page}),)]
        );
    }

    #[test]
    fn editor_controls_hide_language_features_without_provider_support() {
        let mut capabilities = LanguageServiceCapabilities::SYNTAX_DERIVED;
        capabilities.inlay_hints = false;
        capabilities.code_lens = false;
        capabilities.semantic_tokens = false;
        let controls = available_editor_controls(capabilities);

        assert!(controls.contains(&EditorControl::Diagnostics));
        assert!(controls.contains(&EditorControl::GitBlame));
        assert!(controls.contains(&EditorControl::LineNumbers));
        assert!(controls.contains(&EditorControl::Minimap));
        assert!(!controls.contains(&EditorControl::InlayHints));
        assert!(!controls.contains(&EditorControl::CodeLens));
        assert!(!controls.contains(&EditorControl::SemanticHighlights));

        capabilities.inlay_hints = true;
        capabilities.code_lens = true;
        capabilities.execute_command = false;
        capabilities.semantic_tokens = true;
        let controls = available_editor_controls(capabilities);
        assert!(controls.contains(&EditorControl::InlayHints));
        assert!(!controls.contains(&EditorControl::CodeLens));
        capabilities.execute_command = true;
        let controls = available_editor_controls(capabilities);
        assert!(controls.contains(&EditorControl::CodeLens));
        assert!(controls.contains(&EditorControl::SemanticHighlights));
    }

    #[gpui::test]
    fn selections_menu_preference_hides_its_contribution_and_closes_the_popover(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| {
                editor.editor_toolbar_breadcrumbs = Some(false);
                editor.editor_toolbar_quick_actions = Some(false);
                editor.editor_selections_menu = Some(true);
            });
        });
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.selection_menu_anchor = Some(gpui::point(px(10.0), px(10.0)));
            });
        });
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| {
                editor.editor_toolbar_breadcrumbs = Some(false);
                editor.editor_toolbar_quick_actions = Some(false);
                editor.editor_selections_menu = Some(false);
            });
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                assert!(this.selection_menu_anchor.is_none());
                let header = this.pane_header(this.active_group(), cx);
                assert!(header.detail.is_none() && header.items.is_empty());
            });
        });
    }

    #[gpui::test]
    fn editor_controls_toggle_local_display_and_exclusive_modal_modes(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                assert!(this.line_numbers_enabled());
                this.toggle_editor_control(EditorControl::LineNumbers, cx);
                assert!(!this.display_config().show_line_numbers);

                assert!(!this.editor_control_enabled(EditorControl::GitBlame));
                this.toggle_editor_control(EditorControl::GitBlame, cx);
                assert!(this.editor_control_enabled(EditorControl::GitBlame));

                assert!(!this.minimap_enabled());
                this.toggle_editor_control(EditorControl::Minimap, cx);
                assert!(this.minimap_enabled());
                assert_eq!(this.minimap_visibility(), EditorMinimapVisibility::Always);

                this.toggle_editor_control(EditorControl::Diagnostics, cx);
                assert!(!this.diagnostics_enabled());
                this.toggle_editor_control(EditorControl::InlineDiagnostics, cx);
                assert!(this.editor_control_enabled(EditorControl::InlineDiagnostics));

                this.toggle_editor_control(EditorControl::VimMode, cx);
                assert!(this.vim.is_some());
                assert!(this.helix.is_none());
                this.toggle_editor_control(EditorControl::HelixMode, cx);
                assert!(this.vim.is_none());
                assert!(this.helix.is_some());
                this.toggle_editor_control(EditorControl::HelixMode, cx);
                assert!(this.helix.is_none());
            });
        });
    }

    #[gpui::test]
    fn editor_control_overrides_reconcile_with_global_settings(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.toggle_editor_control(EditorControl::LineNumbers, cx);
                assert!(!this.line_numbers_enabled());
            });
        });
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| editor.editor_line_numbers = Some(false));
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                assert_eq!(this.line_numbers_enabled_override, None);
                assert!(!this.line_numbers_enabled());

                this.toggle_editor_control(EditorControl::VimMode, cx);
                assert!(this.vim.is_some());
            });
        });
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| {
                editor.editor_show_cursor_position = Some(false)
            });
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                assert_eq!(this.modal_mode_override, Some(EditorModalMode::Vim));
                assert!(this.vim.is_some());
            });
        });
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| {
                editor.editor_modal_mode = Some(EditorModalMode::Helix)
            });
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                assert_eq!(this.modal_mode_override, None);
                assert!(this.vim.is_none());
                assert!(this.helix.is_some());
            });
        });
    }

    #[gpui::test]
    fn toggle_breadcrumb_command_overrides_the_global_setting_for_this_editor(
        cx: &mut TestAppContext,
    ) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                assert!(this.breadcrumbs_visible());
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::TOGGLE_BREADCRUMB,
                    cx
                ));
                assert!(!this.breadcrumbs_visible());
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::TOGGLE_BREADCRUMB,
                    cx
                ));
                assert!(this.breadcrumbs_visible());
            });
        });
    }

    #[gpui::test]
    fn character_palette_inserts_through_an_undoable_editor_transaction(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.txt".into(), "abc", 1);
                this.doc.set_caret(Position::new(0, 1), false);

                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::SHOW_CHARACTER_PALETTE,
                    cx
                ));
                assert!(this.character_palette_open);
                this.insert_character_from_palette("©", cx);
                assert!(!this.character_palette_open);
                assert_eq!(this.doc.text(), "a©bc");

                this.edit(cx, Document::undo);
                assert_eq!(this.doc.text(), "abc");
            });
        });
    }
}

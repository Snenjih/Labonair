// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Search strip, drag and drop, and inline editing of the explorer view.

use super::*;

impl ExplorerView {
    fn quick_action_label(&self, action: ExplorerQuickAction) -> &'static str {
        match action {
            ExplorerQuickAction::ToggleHidden if self.model.show_hidden => "Hide hidden files",
            other => other.label(),
        }
    }

    fn quick_action_icon(&self, action: ExplorerQuickAction) -> IconName {
        match action {
            ExplorerQuickAction::Search => IconName::MagnifyingGlass,
            ExplorerQuickAction::NewFile => IconName::File,
            ExplorerQuickAction::NewFolder => IconName::Folder,
            ExplorerQuickAction::Refresh => IconName::RotateCw,
            ExplorerQuickAction::ToggleHidden if self.model.show_hidden => IconName::EyeOff,
            ExplorerQuickAction::ToggleHidden => IconName::Eye,
        }
    }

    pub(super) fn run_quick_action(
        &mut self,
        action: ExplorerQuickAction,
        root: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ExplorerQuickAction::Search => self.toggle_search(window, cx),
            ExplorerQuickAction::NewFile => self.dispatch_command(
                command_provider::NEW_FILE,
                serde_json::json!({"dir": path_argument(root)}),
                cx,
            ),
            ExplorerQuickAction::NewFolder => self.dispatch_command(
                command_provider::NEW_FOLDER,
                serde_json::json!({"dir": path_argument(root)}),
                cx,
            ),
            ExplorerQuickAction::Refresh => self.dispatch_command(
                command_provider::REFRESH,
                serde_json::json!({"root": path_argument(root)}),
                cx,
            ),
            ExplorerQuickAction::ToggleHidden => self.toggle_show_hidden(cx),
        }
    }

    pub(super) fn quick_action_button(
        &self,
        action: ExplorerQuickAction,
        root: &std::path::Path,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let root = root.to_path_buf();
        let mut button = icon_button_builder(
            SharedString::from(format!("explorer-{}", action.token())),
            c,
            self.quick_action_icon(action),
        )
        .size(ButtonSize::IconXs)
        .tooltip(self.quick_action_label(action));
        if action == ExplorerQuickAction::Search {
            button = button.selected(self.search_open);
        }
        button
            .render()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.run_quick_action(action, &root, window, cx)
            }))
            .into_any_element()
    }

    /// Reference-aligned compact search strip. The native tree is already
    /// lazy-loaded, so filtering the loaded rows is instantaneous and does
    /// not turn a toolbar gesture into filesystem I/O.
    pub(super) fn render_search(
        &self,
        c: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.search_open {
            return None;
        }
        let field = self.search_field.as_ref()?.clone();
        let has_query = !field.read(cx).value().trim().is_empty();
        let clear = has_query.then(|| {
            search_clear_button(
                "clear-search",
                c,
                cx.listener(|this, _: &ClickEvent, window, cx| this.clear_search(window, cx)),
            )
            .into_any_element()
        });
        let focused = field.read(cx).focus_handle(cx).is_focused(window);

        Some(
            search_field(
                "explorer-search",
                c,
                focused,
                search_input(&field, c),
                clear,
            )
            .w_full()
            .items_center()
            .mx_2()
            .my(px(6.0))
            .into_any_element(),
        )
    }

    pub(super) fn search_query(&self, cx: &App) -> String {
        self.search_field
            .as_ref()
            .map(|field| field.read(cx).value().trim().to_lowercase())
            .unwrap_or_default()
    }

    /// Search results combine loaded directory matches with bounded async
    /// filesystem-walk hits for unloaded subtrees. Results are de-duplicated by path.
    pub(super) fn search_rows(&self, query: &str) -> Vec<Row> {
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut out: Vec<Row> = Vec::new();
        for row in self.model.all_loaded_rows() {
            if let Row::Entry { path, entry, depth } = row {
                if entry.name.to_lowercase().contains(query) {
                    seen.insert(path.clone());
                    out.push(Row::Entry { path, depth, entry });
                }
            }
        }
        for (path, name, depth, is_dir) in &self.search_hits {
            if seen.insert(path.clone()) {
                out.push(Row::Entry {
                    path: path.clone(),
                    depth: *depth,
                    entry: Entry {
                        name: name.clone(),
                        is_dir: *is_dir,
                        is_ignored: false,
                    },
                });
            }
        }
        out
    }

    /// The `…` overflow menu — the configured quick actions when the toolbar
    /// is too narrow to show them inline. Tree-option toggles live in Settings
    /// (typed fields, generated UI) per the settings design contract.
    pub(super) fn render_overflow_menu(
        &self,
        pos: Point<Pixels>,
        root: PathBuf,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        let win = move |v: &Entity<Self>, f: ExpAct| -> MenuClick {
            let v = v.clone();
            Box::new(move |_ev: &ClickEvent, w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.overflow_menu = None;
                    f(this, w, cx);
                    cx.notify();
                });
            })
        };
        let items: Vec<MenuItem> = Self::settings(cx)
            .quick_actions()
            .into_iter()
            .map(|action| {
                let root = root.clone();
                MenuItem::new(
                    format!("of-{}", action.token()),
                    self.quick_action_label(action),
                )
                .icon(self.quick_action_icon(action))
                .on_click(win(
                    &view,
                    Box::new(move |this, w, cx| this.run_quick_action(action, &root, w, cx)),
                ))
            })
            .collect();
        let v = view.clone();
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.overflow_menu = None;
                cx.notify()
            });
        };
        context_menu(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        )
    }

    /// Explorer-level keyboard: preview / open, copy / cut / paste
    /// buffer + clear.
    ///
    /// Preview vs permanent open is an explicit contract: single-click and
    /// `Space` open a **preview** (transient / peek tab, reused for the next
    /// preview); double-click and `Enter` open a **permanent** tab. Directories
    /// toggle on either key.
    pub(super) fn on_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        if !matches!(&self.model.edit_mode, EditMode::None) {
            if ks.key == "escape" {
                self.cancel_edit(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if ks.key == "escape" {
            if self.clipboard.is_some() {
                self.clip_clear(cx);
            } else {
                self.selection.clear();
                cx.notify();
            }
            return;
        }
        if (ks.key == "space" || ks.key == "enter") && !ks.modifiers.secondary() {
            let Some(primary) = self.selection.last().cloned() else {
                return;
            };
            if self.path_is_dir(&primary) {
                self.toggle_expanded(primary, cx);
            } else {
                let peek = ks.key == "space";
                self.dispatch_command(
                    command_provider::OPEN,
                    serde_json::json!({"path": path_argument(&primary), "preview": peek}),
                    cx,
                );
            }
            cx.stop_propagation();
            return;
        }
        if !ks.modifiers.secondary() {
            return;
        }
        let Some(primary) = self.selection.last().cloned() else {
            if ks.key == "v" {
                if let Some(root) = self.paste_dir() {
                    self.dispatch_command(
                        command_provider::PASTE,
                        serde_json::json!({"dir": path_argument(&root)}),
                        cx,
                    );
                }
            }
            return;
        };
        match ks.key.as_str() {
            "c" => self.dispatch_command(
                command_provider::COPY,
                serde_json::json!({"paths": paths_argument(self.action_paths(&primary))}),
                cx,
            ),
            "x" => self.dispatch_command(
                command_provider::CUT,
                serde_json::json!({"paths": paths_argument(self.action_paths(&primary))}),
                cx,
            ),
            "v" => {
                if let Some(dir) = self.paste_dir() {
                    self.dispatch_command(
                        command_provider::PASTE,
                        serde_json::json!({"dir": path_argument(&dir)}),
                        cx,
                    );
                }
            }
            _ => {}
        }
    }

    /// Whether `path` is a directory *according to the loaded model* — avoids
    /// a filesystem stat on the keypress path.
    pub(super) fn path_is_dir(&self, path: &Path) -> bool {
        if self.model.expanded.contains(path) || self.model.nodes.contains_key(path) {
            return true;
        }
        path.parent()
            .and_then(|parent| match self.model.nodes.get(parent) {
                Some(NodeState::Loaded { entries, .. }) => entries
                    .iter()
                    .find(|e| Some(e.name.as_str()) == path.file_name().and_then(|n| n.to_str()))
                    .map(|e| e.is_dir),
                _ => None,
            })
            .unwrap_or(false)
    }

    /// Where a keyboard/banner paste lands: the selected directory (or the
    /// selected file's parent), else the root.
    pub(super) fn paste_dir(&self) -> Option<PathBuf> {
        if let Some(p) = self.selection.last() {
            if p.is_dir() {
                return Some(p.clone());
            }
            if let Some(parent) = p.parent() {
                return Some(parent.to_path_buf());
            }
        }
        self.model.root.clone()
    }

    pub(super) fn render_clip_banner(
        &self,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let clip = self.clipboard.as_ref()?;
        let verb = match clip.op {
            ClipOp::Copy => "copied",
            ClipOp::Cut => "cut",
        };
        let text = format!(
            "{} item{} {verb}",
            clip.paths.len(),
            if clip.paths.len() == 1 { "" } else { "s" }
        );
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(2.0))
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .bg(c.card)
                .border_b_1()
                .border_color(c.border)
                .child(
                    div()
                        .flex_1()
                        .text_color(c.muted)
                        .child(SharedString::from(text)),
                )
                .child(
                    button("clip-paste", c, ButtonVariant::Link, ButtonSize::Xs)
                        .child("Paste")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            if let Some(dir) = this.paste_dir() {
                                this.dispatch_command(
                                    command_provider::PASTE,
                                    serde_json::json!({"dir": path_argument(&dir)}),
                                    cx,
                                );
                            }
                        })),
                )
                .child(
                    button("clip-clear", c, ButtonVariant::Subtle, ButtonSize::Xs)
                        .child("Clear")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.clip_clear(cx))),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_context_menu(
        &self,
        target: PathBuf,
        pos: Point<Pixels>,
        _c: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_remote = self.is_remote();
        let is_dir = matches!(
            self.model.nodes.get(&target),
            Some(NodeState::Loaded { .. })
        ) || self.model.expanded.contains(&target)
            || (!is_remote && target.is_dir());
        let dir_for_ops = if is_dir {
            target.clone()
        } else {
            target
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| target.clone())
        };
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let can_preview = !is_remote
            && !is_dir
            && labonair_explorer_host::is_previewable(&target.to_string_lossy());
        let has_clip = self.clipboard.is_some();
        let view = cx.entity();

        // Each entry: capture a fresh clone of the path(s) it needs, then run
        // inside `view.update` (which supplies `&mut Self` + `Context`).
        let win = move |v: &Entity<Self>, f: ExpAct| -> MenuClick {
            let v = v.clone();
            Box::new(move |_ev: &ClickEvent, w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.context_menu = None;
                    f(this, w, cx);
                    cx.notify();
                });
            })
        };

        let mut items: Vec<MenuItem> = vec![MenuItem::label(name)];
        if !is_dir {
            let t = target.clone();
            items.push(
                MenuItem::new("cm-open", "Open")
                    .icon(IconName::File)
                    .on_click(win(
                        &view,
                        Box::new(move |this, _w, cx| {
                            this.dispatch_command(
                                command_provider::OPEN,
                                serde_json::json!({"path": path_argument(&t), "preview": false}),
                                cx,
                            )
                        }),
                    )),
            );
        }
        if can_preview {
            let t = target.clone();
            items.push(
                MenuItem::new("cm-preview", "Open Preview")
                    .icon(IconName::Public)
                    .on_click(win(
                        &view,
                        Box::new(move |this, _w, cx| {
                            this.dispatch_command(
                                command_provider::PREVIEW,
                                serde_json::json!({"path": path_argument(&t)}),
                                cx,
                            )
                        }),
                    )),
            );
        }
        items.push(MenuItem::separator());
        let d = dir_for_ops.clone();
        items.push(
            MenuItem::new("cm-new-file", "New File")
                .icon(IconName::File)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::NEW_FILE,
                            serde_json::json!({"dir": path_argument(&d)}),
                            cx,
                        )
                    }),
                )),
        );
        let d = dir_for_ops.clone();
        items.push(
            MenuItem::new("cm-new-dir", "New Folder")
                .icon(IconName::Folder)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::NEW_FOLDER,
                            serde_json::json!({"dir": path_argument(&d)}),
                            cx,
                        )
                    }),
                )),
        );
        let d = dir_for_ops.clone();
        let terminal_label = if self.reveals_existing_terminal(cx) {
            "Reveal in Terminal"
        } else {
            "Open in Terminal"
        };
        items.push(
            MenuItem::new("cm-terminal", terminal_label)
                .icon(IconName::Terminal)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::OPEN_IN_TERMINAL,
                            serde_json::json!({"path": path_argument(&d)}),
                            cx,
                        )
                    }),
                )),
        );
        if !is_remote {
            let t = target.clone();
            items.push(MenuItem::new("cm-finder", "Reveal in Finder").on_click(win(
                &view,
                Box::new(move |this, _w, cx| {
                    this.dispatch_command(
                        command_provider::REVEAL,
                        serde_json::json!({"path": path_argument(&t)}),
                        cx,
                    )
                }),
            )));
        }
        items.push(MenuItem::separator());
        let t = target.clone();
        items.push(
            MenuItem::new("cm-copy-path", "Copy Path")
                .icon(IconName::Copy)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::COPY_PATH,
                            serde_json::json!({"path": path_argument(&t), "relative": false}),
                            cx,
                        )
                    }),
                )),
        );
        {
            let t = target.clone();
            let v = view.clone();
            items.push(
                MenuItem::new("cm-copy-rel", "Copy Relative Path")
                    .icon(IconName::Copy)
                    .on_click(move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.dispatch_command(
                                command_provider::COPY_PATH,
                                serde_json::json!({"path": path_argument(&t), "relative": true}),
                                cx,
                            );
                            this.context_menu = None;
                            cx.notify();
                        });
                    }),
            );
        }
        let cc = self.action_paths(&target);
        items.push(MenuItem::new("cm-clip-copy", "Copy").on_click(win(
            &view,
            Box::new(move |this, _w, cx| {
                this.dispatch_command(
                    command_provider::COPY,
                    serde_json::json!({"paths": paths_argument(cc.clone())}),
                    cx,
                )
            }),
        )));
        let cc = self.action_paths(&target);
        items.push(MenuItem::new("cm-clip-cut", "Cut").on_click(win(
            &view,
            Box::new(move |this, _w, cx| {
                this.dispatch_command(
                    command_provider::CUT,
                    serde_json::json!({"paths": paths_argument(cc.clone())}),
                    cx,
                )
            }),
        )));
        if has_clip {
            let d = dir_for_ops.clone();
            items.push(MenuItem::new("cm-clip-paste", "Paste").on_click(win(
                &view,
                Box::new(move |this, _w, cx| {
                    this.dispatch_command(
                        command_provider::PASTE,
                        serde_json::json!({"dir": path_argument(&d)}),
                        cx,
                    )
                }),
            )));
        }
        items.push(MenuItem::separator());
        let t = target.clone();
        items.push(
            MenuItem::new("cm-rename", "Rename")
                .icon(IconName::Pencil)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::RENAME,
                            serde_json::json!({"path": path_argument(&t)}),
                            cx,
                        )
                    }),
                )),
        );
        let t = target.clone();
        items.push(
            MenuItem::new("cm-delete", "Delete")
                .icon(IconName::Trash)
                .destructive()
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| this.dispatch_delete(vec![t.clone()], cx)),
                )),
        );

        let v = view.clone();
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.context_menu = None;
                cx.notify()
            });
        };
        context_menu(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        )
    }

    pub(super) fn render_delete_confirm(
        &self,
        targets: Vec<PathBuf>,
        closing: bool,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = if targets.len() == 1 {
            targets[0]
                .file_name()
                .map(|name| format!("\u{201C}{}\u{201D}", name.to_string_lossy()))
                .unwrap_or_else(|| "this item".to_string())
        } else {
            format!("{} items", targets.len())
        };
        let prompt = labonair_ui_kit::ConfirmPrompt::destructive(
            format!("Delete {label}?"),
            "This cannot be undone.",
            "Delete",
        );
        let this = cx.entity();
        let cancel = this.clone();
        labonair_ui_kit::confirm_dialog(
            "explorer-delete",
            c,
            closing,
            &prompt,
            move |_, _, cx| cancel.update(cx, |v, cx| v.close_delete_confirm(cx)),
            move |_, _, cx| this.update(cx, |v, cx| v.confirm_delete_now(cx)),
            cx,
        )
    }
}

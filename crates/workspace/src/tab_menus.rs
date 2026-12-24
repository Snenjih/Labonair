// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The new-tab dropdown and the tab context menu.

use crate::pane_kind::PaneKind;
use crate::tabs::Tab;
use crate::{relative_path_under_root, NewTabSubmenu, Workspace};
use gpui::{App, ClipboardItem, Context, IntoElement, SharedString, Window};
use labonair_ui_kit::{context_menu_with_exit, IconName, MenuItem, Palette, SubmenuHoverSource};
use serde_json::json;
use std::path::Path;

use crate::tab_strip::dispatch_tab_action;

impl Workspace {
    /// The "+" new-tab dropdown: Terminal / Editor / Preview / Git Graph, then
    /// `SSH ▸` / `SFTP ▸` submenus listing the recent hosts (name + address)
    /// with an "All hosts…" entry each.
    pub(crate) fn render_new_tab_menu(
        &mut self,
        pos: gpui::Point<gpui::Pixels>,
        closing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let recent = self.recent_host_picker_rows(cx, 5);
        let view = cx.entity();
        let open_sub = self.tab_strip.new_tab_submenu;

        // Hover wiring for a controlled `SSH ▸` / `SFTP ▸` submenu: entering
        // the trigger or its flyout opens that one (which closes the other,
        // since only one id is held); leaving the flyout closes it. Leaving
        // the trigger is deliberately ignored — the pointer is usually on its
        // way into the flyout.
        let submenu_cb = |which: NewTabSubmenu| {
            let v = view.clone();
            move |src: SubmenuHoverSource, hovered: bool, _w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    let changed = if hovered {
                        let was = this.tab_strip.new_tab_submenu;
                        this.tab_strip.new_tab_submenu = Some(which);
                        was != Some(which)
                    } else if src == SubmenuHoverSource::Flyout
                        && this.tab_strip.new_tab_submenu == Some(which)
                    {
                        this.tab_strip.new_tab_submenu = None;
                        true
                    } else {
                        false
                    };
                    if changed {
                        cx.notify();
                    }
                });
            }
        };

        // Recent-host rows for one protocol submenu (`ssh == false` → SFTP),
        // followed by a separator and the protocol's "All hosts…" entry.
        let host_items = |ssh: bool| -> Vec<MenuItem> {
            let proto = if ssh { "ssh" } else { "sftp" };
            let mut sub: Vec<MenuItem> = Vec::new();
            if recent.is_empty() {
                sub.push(MenuItem::new(format!("nt-{proto}-empty"), "No hosts yet").disabled(true));
            } else {
                for row in &recent {
                    let (id, name, subtitle) =
                        (row.id.clone(), row.name.clone(), row.subtitle.clone());
                    sub.push(
                        MenuItem::new(SharedString::from(format!("nt-{proto}-{id}")), name)
                            .icon(if ssh {
                                IconName::Server
                            } else {
                                IconName::Cloud
                            })
                            .detail(subtitle)
                            .on_click({
                                let v = view.clone();
                                move |_, _w, cx| {
                                    let id = id.clone();
                                    v.update(cx, |this, cx| {
                                        this.close_new_tab_menu(cx);
                                        labonair_commands::dispatch_user(
                                            cx,
                                            if ssh {
                                                labonair_hosts::command_ids::NEW_SSH_TAB
                                            } else {
                                                labonair_hosts::command_ids::NEW_SFTP_TAB
                                            },
                                            json!({"host": id}),
                                        );
                                    })
                                }
                            }),
                    );
                }
            }
            sub.push(MenuItem::separator());
            sub.push(
                MenuItem::new(format!("nt-{proto}-all"), "All hosts\u{2026}")
                    .icon(IconName::Server)
                    .on_click({
                        let v = view.clone();
                        move |_, _w, cx| {
                            v.update(cx, |this, cx| {
                                this.close_new_tab_menu(cx);
                                labonair_commands::dispatch_user(
                                    cx,
                                    labonair_hosts::command_provider::OPEN,
                                    json!({}),
                                );
                            })
                        }
                    }),
            );
            sub
        };

        let items: Vec<MenuItem> = vec![
            MenuItem::new("nt-term", "Terminal")
                .icon(IconName::ToolTerminal)
                .keybind(["\u{2318}", "T"])
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_new_tab_menu(cx);
                            labonair_commands::dispatch_user(
                                cx,
                                crate::command_ids::TAB_NEW_TERMINAL,
                                json!({}),
                            );
                        })
                    }
                }),
            MenuItem::new("nt-editor", "Editor")
                .icon(IconName::Pencil)
                .keybind(["\u{2318}", "E"])
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_new_tab_menu(cx);
                            labonair_commands::dispatch_user(
                                cx,
                                crate::command_ids::TAB_NEW_EDITOR,
                                json!({}),
                            );
                        })
                    }
                }),
            MenuItem::new("nt-gitgraph", "Git Graph")
                .icon(IconName::GitBranch)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_new_tab_menu(cx);
                            labonair_commands::dispatch_user(
                                cx,
                                labonair_git::command_provider::open_graph_descriptor().id,
                                json!({}),
                            );
                        })
                    }
                }),
            MenuItem::separator(),
            MenuItem::submenu("nt-ssh", "SSH", host_items(true))
                .icon(IconName::Server)
                .submenu_control(
                    open_sub == Some(NewTabSubmenu::Ssh),
                    submenu_cb(NewTabSubmenu::Ssh),
                ),
            MenuItem::submenu("nt-sftp", "SFTP", host_items(false))
                .icon(IconName::Cloud)
                .submenu_control(
                    open_sub == Some(NewTabSubmenu::Sftp),
                    submenu_cb(NewTabSubmenu::Sftp),
                ),
        ];

        let dismiss = {
            let v = view.clone();
            move |_w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.close_new_tab_menu(cx);
                    cx.notify()
                })
            }
        };
        context_menu_with_exit(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            closing,
            dismiss,
            items,
        )
    }

    pub(crate) fn render_context_menu(
        &mut self,
        id: u64,
        pos: gpui::Point<gpui::Pixels>,
        closing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.tabs.read(cx).get(id).cloned();
        let kind = tab.as_ref().map(|t| t.kind);
        let is_peek = tab.as_ref().map(|t| t.peek).unwrap_or(false);
        let is_pinned = tab.as_ref().is_some_and(|tab| tab.pinned);
        let plural = kind.map(|k| k.plural_label().to_string());
        let space_id = tab
            .as_ref()
            .map(|tab| tab.space_id)
            .unwrap_or_else(|| self.spaces.read(cx).active_id());
        let file_path = tab
            .as_ref()
            .filter(|tab| tab.kind == PaneKind::Editor && tab.data.host_id.is_none())
            .and_then(|tab| tab.data.path.as_deref())
            .filter(|path| Path::new(path).is_absolute())
            .map(str::to_string);
        let editor_editability = self
            .editors
            .get(&id)
            .and_then(|editor| editor.read(cx).editability());
        let project_root = self
            .spaces
            .read(cx)
            .get(space_id)
            .and_then(|space| space.identity.project_root())
            .map(Path::to_path_buf);
        let relative_file_path = file_path
            .as_deref()
            .and_then(|path| relative_path_under_root(Path::new(path), project_root.as_deref()?));
        let space_tabs: Vec<Tab> = self
            .tabs
            .read(cx)
            .tabs_in_space(space_id)
            .into_iter()
            .cloned()
            .collect();
        let tab_index = space_tabs.iter().position(|tab| tab.id == id).unwrap_or(0);
        let multi = space_tabs.len() > 1;
        let can_close_left = tab_index > 0;
        let can_close_right = tab_index + 1 < space_tabs.len();
        let has_clean_tabs = space_tabs.iter().any(|tab| !tab.dirty);
        let view = cx.entity();

        let mut items: Vec<MenuItem> = Vec::new();
        if let (Some(PaneKind::Editor), Some(editability)) = (kind, editor_editability) {
            let (label, checked, disabled) = match editability {
                labonair_editor::EditorEditability::Editable => {
                    ("Make Tab Read-Only", false, false)
                }
                labonair_editor::EditorEditability::TemporarilyReadOnly => {
                    ("Make Tab Editable", true, false)
                }
                labonair_editor::EditorEditability::ReadOnly => ("Read-Only", true, true),
            };
            items.push(
                MenuItem::new("toggle-tab-read-only", label)
                    .icon(IconName::Lock)
                    .checked(checked)
                    .disabled(disabled)
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                dispatch_tab_action(
                                    this,
                                    id,
                                    labonair_editor::command_ids::TOGGLE_READ_ONLY,
                                    json!({}),
                                    cx,
                                );
                                cx.notify();
                            });
                        }
                    }),
            );
        }
        if let Some(path) = file_path.as_deref() {
            items.push(
                MenuItem::new("copy-file-path", "Copy Path")
                    .icon(IconName::Copy)
                    .on_click({
                        let view = view.clone();
                        let path = path.to_string();
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                cx.notify();
                            });
                        }
                    }),
            );
            if let Some(relative_path) = relative_file_path {
                items.push(
                    MenuItem::new("copy-relative-file-path", "Copy Relative Path").on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(relative_path.clone()));
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                cx.notify();
                            });
                        }
                    }),
                );
            }
            items.push(
                MenuItem::new("reveal-file", "Reveal in File Manager")
                    .icon(IconName::FolderOpen)
                    .on_click({
                        let view = view.clone();
                        let path = path.to_string();
                        move |_, _, cx| {
                            cx.reveal_path(Path::new(&path));
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                cx.notify();
                            });
                        }
                    }),
            );
            if let Some(directory) = Path::new(path).parent().map(|path| path.to_path_buf()) {
                items.push(
                    MenuItem::new("open-file-terminal", "Open Terminal in File Directory")
                        .icon(IconName::Terminal)
                        .on_click({
                            let view = view.clone();
                            let directory = directory.to_string_lossy().into_owned();
                            move |_, _window, cx| {
                                view.update(cx, |this, cx| {
                                    this.close_tab_menu(cx);
                                    labonair_commands::dispatch_user(
                                        cx,
                                        crate::command_ids::TAB_NEW_TERMINAL,
                                        json!({"cwd": directory}),
                                    );
                                });
                            }
                        }),
                );
            }
            items.push(
                MenuItem::new("open-file-history", "File History")
                    .icon(IconName::Diff)
                    .on_click({
                        let view = view.clone();
                        let path = path.to_string();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                this.open_file_history_tab(path.clone(), cx);
                                cx.notify();
                            });
                        }
                    }),
            );
            items.push(MenuItem::separator());
        }
        if kind == Some(PaneKind::Editor) && is_peek {
            items.push(
                MenuItem::new("keep", "Keep Tab Open")
                    .icon(IconName::Eye)
                    .on_click({
                        let v = view.clone();
                        move |_, _w, cx| {
                            v.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                this.tabs.update(cx, |s, cx| s.set_peek(id, false, cx));
                            })
                        }
                    }),
            );
        }
        items.push(
            MenuItem::new(
                "toggle-pin-tab",
                if is_pinned { "Unpin Tab" } else { "Pin Tab" },
            )
            .icon(IconName::Pin)
            .on_click({
                let view = view.clone();
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.close_tab_menu(cx);
                        dispatch_tab_action(
                            this,
                            id,
                            if is_pinned {
                                crate::command_ids::TAB_UNPIN
                            } else {
                                crate::command_ids::TAB_PIN
                            },
                            json!({}),
                            cx,
                        );
                    });
                }
            }),
        );
        items.push(
            MenuItem::new("rename", "Rename")
                .icon(IconName::Pencil)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_RENAME,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("dup", "Duplicate")
                .icon(IconName::Copy)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_DUPLICATE,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(MenuItem::separator());
        items.extend(self.pane_menu_items(id, &view, cx));
        items.push(MenuItem::separator());
        let focused = self.focused_pane(id);
        let hosted_items = if self.panes.terminal(focused).is_some() {
            crate::host_sessions::hosted_menu_specs()
        } else {
            Vec::new()
        };
        if !hosted_items.is_empty() {
            for (item_id, label, action) in hosted_items {
                items.push(MenuItem::new(item_id, label).on_click({
                    let v = view.clone();
                    move |_, w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            this.run_hosted_action(focused, action, w, cx)
                        })
                    }
                }));
            }
            items.push(MenuItem::separator());
        }
        // `MenuItem::keybind` renders the item's live binding as
        // `Kbd` chips, resolved through the user's `keymap.json` overrides.
        let close_keys = cx
            .try_global::<labonair_command_palette_core::KeybindDisplay>()
            .map(|g| g.keys_for(crate::command_ids::TAB_CLOSE, Some("cmd-w")))
            .unwrap_or_default();
        items.push(
            MenuItem::new("close", "Close")
                .keybind(close_keys)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("others", "Close Others")
                .disabled(!multi)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_OTHERS,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("left", "Close Left")
                .disabled(!can_close_left)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_LEFT,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("right", "Close Right")
                .disabled(!can_close_right)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_RIGHT,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("clean", "Close Clean")
                .disabled(!has_clean_tabs)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_CLEAN,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(MenuItem::new("all", "Close All").on_click({
            let v = view.clone();
            move |_, _w, cx| {
                v.update(cx, |this, cx| {
                    this.close_tab_menu(cx);
                    dispatch_tab_action(this, id, crate::command_ids::TAB_CLOSE_ALL, json!({}), cx);
                })
            }
        }));
        if multi {
            if let (Some(_kind), Some(pl)) = (kind, plural) {
                items.push(MenuItem::new("kind", format!("Close All {pl}")).on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_KIND,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }));
            }
        }

        let dismiss = {
            let v = view.clone();
            move |_w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.close_tab_menu(cx);
                    cx.notify()
                })
            }
        };
        context_menu_with_exit(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            closing,
            dismiss,
            items,
        )
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Header, overflow and file context menus and the pending command confirmation.

use crate::change_list::{Buckets, Section};
use crate::command_provider;
use crate::{GitPanelView, PanelMenu, Selected};
use gpui::{
    div, px, AnyElement, App, ClickEvent, Context, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window,
};
use labonair_commands::Decision;
use labonair_panel::DiffSource;
use labonair_ui_kit::{
    context_menu, icon_button_builder, ButtonSize, ButtonVariant, IconName, MenuItem, Palette,
};
use serde_json::Value;

/// A source-control file-menu action, wrapped into a click handler by
/// `render_file_menu`.
type GitFileAct = Box<dyn Fn(&mut GitPanelView, &mut Context<GitPanelView>)>;

impl GitPanelView {
    /// Changes header with view options, an adaptive Stage All / Unstage All action, and an
    /// overflow menu for the rare / destructive repo-wide operations.
    pub(crate) fn render_changes_header(
        &self,
        buckets: &Buckets,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let has_unstaged = !buckets.unstaged.is_empty() || !buckets.untracked.is_empty();

        let narrow = self.width_class.is_narrow();
        let view_diff = {
            let button = icon_button_builder("git-view-diff", c, IconName::Diff)
                .size(if narrow {
                    ButtonSize::IconXs
                } else {
                    ButtonSize::Xs
                })
                .tooltip("View Diff");
            if narrow {
                button
            } else {
                button.label("View Diff")
            }
            .render()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.emit_project_diff(None, cx)))
        };

        let view_options = icon_button_builder("git-view-options", c, IconName::Settings)
            .size(ButtonSize::IconXs)
            .tooltip("View options")
            .render()
            .on_click(cx.listener(|this, ev: &ClickEvent, _w, cx| {
                this.panel_menu = Some((PanelMenu::ViewOptions, ev.position()));
                cx.notify();
            }));

        let (stage_id, stage_label, stage_icon) = if has_unstaged {
            ("git-stage-all", "Stage All", IconName::CheckDouble)
        } else {
            ("git-unstage-all", "Unstage All", IconName::Dash)
        };
        let stage_button = {
            let button = icon_button_builder(stage_id, c, stage_icon)
                .variant(ButtonVariant::Subtle)
                .size(if narrow {
                    ButtonSize::IconXs
                } else {
                    ButtonSize::Xs
                })
                .tooltip(stage_label);
            if narrow {
                button
            } else {
                button.label(stage_label)
            }
            .render()
            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                if has_unstaged {
                    command_provider::dispatch_stage_all(cx, this.host_id.as_deref());
                } else {
                    this.dispatch_git_command(command_provider::UNSTAGE_ALL, Value::Null, cx);
                }
            }))
        };

        let stage_menu = icon_button_builder("git-stage-menu", c, IconName::ChevronDown)
            .variant(ButtonVariant::Subtle)
            .size(ButtonSize::IconXs)
            .tooltip("More actions")
            .render()
            .on_click(cx.listener(|this, ev: &ClickEvent, _w, cx| {
                this.panel_menu = Some((PanelMenu::Overflow, ev.position()));
                cx.notify();
            }));

        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .h(px(32.0))
            .px(px(6.0))
            .min_w_0()
            .child(view_diff)
            .child(div().flex_1())
            .child(view_options)
            .child(stage_button)
            .child(stage_menu)
            .into_any_element()
    }

    pub(crate) fn render_confirmation(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.pending_confirmation.as_ref()?;
        let prompt = pending.prompt.clone();
        let this = cx.entity();
        let cancel = this.clone();
        Some(labonair_ui_kit::confirm_dialog_floating(
            "git-command-confirmation",
            Palette::from_theme(self.theme.read(cx)),
            &prompt,
            move |_, _, cx| {
                cancel.update(cx, |panel, cx| {
                    panel.answer_confirmation(Decision::Cancelled, cx)
                })
            },
            move |_, _, cx| {
                this.update(cx, |panel, cx| {
                    panel.answer_confirmation(Decision::Confirmed, cx)
                })
            },
            window,
            cx,
        ))
    }

    fn answer_confirmation(&mut self, decision: Decision, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_confirmation.take() {
            pending.reply.send(decision);
        }
        cx.notify();
    }

    pub(crate) fn render_panel_menu(
        &self,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let (which, pos) = self.panel_menu?;
        let view = cx.entity();
        let close = {
            let v = view.clone();
            move |cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.panel_menu = None;
                    cx.notify();
                });
            }
        };
        let act = |f: GitFileAct| {
            let v = view.clone();
            move |_: &ClickEvent, _w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.panel_menu = None;
                    f(this, cx);
                });
            }
        };

        let items: Vec<MenuItem> = match which {
            PanelMenu::ViewOptions => {
                let tree = self.file_tree;
                vec![
                    MenuItem::new("vo-flat", "Flat view")
                        .checked(!tree)
                        .on_click(act(Box::new(|this, cx| {
                            this.file_tree = false;
                            cx.notify();
                        }))),
                    MenuItem::new("vo-tree", "Tree view")
                        .checked(tree)
                        .on_click(act(Box::new(|this, cx| {
                            this.file_tree = true;
                            cx.notify();
                        }))),
                    MenuItem::separator(),
                    MenuItem::new("vo-collapse", "Collapse all").on_click(act(Box::new(
                        |this, cx| {
                            for s in [
                                Section::Conflicts,
                                Section::Staged,
                                Section::Unstaged,
                                Section::Untracked,
                            ] {
                                this.collapsed.insert(s as u8);
                            }
                            cx.notify();
                        },
                    ))),
                    MenuItem::new("vo-expand", "Expand all").on_click(act(Box::new(|this, cx| {
                        this.collapsed.clear();
                        this.dir_collapsed.clear();
                        cx.notify();
                    }))),
                ]
            }
            PanelMenu::Overflow => vec![
                MenuItem::new("of-view-staged", "View Staged Changes").on_click(act(Box::new(
                    |this, cx| this.emit_project_diff_source(DiffSource::Staged, None, cx),
                ))),
                MenuItem::new("of-view-unstaged", "View Unstaged Changes").on_click(act(Box::new(
                    |this, cx| this.emit_project_diff_source(DiffSource::Unstaged, None, cx),
                ))),
                MenuItem::separator(),
                MenuItem::new("of-refresh", "Refresh")
                    .icon(IconName::RotateCw)
                    .on_click(act(Box::new(|this, cx| this.refresh_soon(cx)))),
                MenuItem::new("of-stash", "Stashes\u{2026}").on_click(act(Box::new(|this, cx| {
                    this.stash_collapsed = false;
                    cx.notify();
                }))),
                MenuItem::separator(),
                MenuItem::new("of-discard", "Discard All Changes\u{2026}")
                    .icon(IconName::Trash)
                    .destructive()
                    .on_click(act(Box::new(|this, cx| {
                        this.dispatch_git_command(command_provider::DISCARD_ALL, Value::Null, cx)
                    }))),
                MenuItem::new("of-clean", "Clean Untracked Files\u{2026}")
                    .icon(IconName::Trash)
                    .destructive()
                    .on_click(act(Box::new(|this, cx| {
                        this.dispatch_git_command(command_provider::CLEAN, Value::Null, cx)
                    }))),
            ],
            PanelMenu::Repo => {
                let has_upstream = self.current_branch_has_upstream();
                vec![
                    MenuItem::new("rp-fetch", "Fetch")
                        .on_click(act(Box::new(|this, cx| this.dispatch_fetch(cx)))),
                    MenuItem::new("rp-pull", "Pull")
                        .on_click(act(Box::new(|this, cx| this.dispatch_pull(cx)))),
                    MenuItem::new("rp-push", if has_upstream { "Push" } else { "Publish" })
                        .on_click(act(Box::new(|this, cx| this.dispatch_push(cx)))),
                    MenuItem::separator(),
                    MenuItem::new("rp-force", "Force Push\u{2026}")
                        .destructive()
                        .on_click(act(Box::new(|this, cx| this.dispatch_force_push(cx)))),
                    MenuItem::separator(),
                    MenuItem::new("rp-branches", "Branches & Tags\u{2026}").on_click(act(
                        Box::new(|this, cx| {
                            this.branch_picker_open = true;
                            cx.notify();
                        }),
                    )),
                    MenuItem::new("rp-stashes", "Stashes\u{2026}").on_click(act(Box::new(
                        |this, cx| {
                            this.stash_collapsed = false;
                            cx.notify();
                        },
                    ))),
                    MenuItem::separator(),
                    MenuItem::new("rp-graph", "Open Git Graph").on_click(act(Box::new(
                        |_this, cx| {
                            command_provider::dispatch_panel_command(
                                cx,
                                labonair_commands::CommandId::new("git::OpenGraph"),
                                Value::Null,
                            )
                        },
                    ))),
                ]
            }
            PanelMenu::Commit => vec![MenuItem::new(
                "cm-amend",
                if self.amend {
                    "Disable Amend"
                } else {
                    "Amend Commit"
                },
            )
            .checked(self.amend)
            .on_click(act(Box::new(|this, cx| {
                this.amend = !this.amend;
                cx.notify();
            })))],
        };

        Some(context_menu(pos, c, move |_w, cx| close(cx), items))
    }

    fn add_to_gitignore(&mut self, path: String, cx: &mut Context<Self>) {
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.run_op(
            "Add to .gitignore failed",
            async move { git.add_to_gitignore(root, path, sid).await },
            cx,
        );
    }

    fn add_to_exclude(&mut self, path: String, cx: &mut Context<Self>) {
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.run_op(
            "Add to exclude failed",
            async move { git.add_to_exclude(root, path, sid).await },
            cx,
        );
    }

    pub(crate) fn render_file_menu(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (path, section, pos) = self.file_menu.clone()?;
        let staged = matches!(section, Section::Staged);
        let can_discard = matches!(section, Section::Unstaged | Section::Conflicts);
        let untracked = matches!(section, Section::Untracked);
        let view = cx.entity();
        let act = |f: GitFileAct| {
            let v = view.clone();
            move |_: &ClickEvent, _w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.file_menu = None;
                    f(this, cx);
                });
            }
        };

        let mut items: Vec<MenuItem> = Vec::new();
        let p = path.clone();
        if staged {
            items.push(
                MenuItem::new("gitm-unstage", "Unstage").on_click(act(Box::new(
                    move |this, cx| this.dispatch_unstage_paths(vec![p.clone()], cx),
                ))),
            );
        } else {
            items.push(
                MenuItem::new("gitm-stage", "Stage")
                    .icon(IconName::Plus)
                    .on_click(act(Box::new(move |this, cx| {
                        this.dispatch_stage_paths(vec![p.clone()], cx)
                    }))),
            );
        }
        if can_discard {
            let p = path.clone();
            items.push(
                MenuItem::new("gitm-discard", "Discard Changes")
                    .icon(IconName::Trash)
                    .destructive()
                    .on_click(act(Box::new(move |this, cx| {
                        this.dispatch_discard(p.clone(), cx)
                    }))),
            );
        }
        items.push(MenuItem::separator());
        let p = path.clone();
        items.push(
            MenuItem::new("gitm-ignore", "Add to .gitignore").on_click(act(Box::new(
                move |this, cx| this.add_to_gitignore(p.clone(), cx),
            ))),
        );
        let p = path.clone();
        items.push(
            MenuItem::new("gitm-exclude", "Add to .git/info/exclude").on_click(act(Box::new(
                move |this, cx| this.add_to_exclude(p.clone(), cx),
            ))),
        );
        {
            items.push(MenuItem::separator());
            let sel = Selected {
                path: path.clone(),
                staged,
                untracked,
            };
            items.push(
                MenuItem::new("gitm-diff", "Open Diff").on_click(act(Box::new(move |this, cx| {
                    this.select_file(sel.clone(), cx)
                }))),
            );
        }

        let v = view.clone();
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.file_menu = None;
                cx.notify();
            });
        };
        Some(context_menu(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        ))
    }
}

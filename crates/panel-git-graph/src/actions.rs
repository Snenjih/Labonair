// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Commit menu, branch prompt and git operations of the graph view.

use super::*;

impl GitGraphView {
    pub(super) fn commit_hash(&self, idx: usize) -> Option<String> {
        self.commits.get(idx).map(|c| c.info.hash.clone())
    }

    pub(super) fn dispatch_repo_command(
        &self,
        id: CommandId,
        mut args: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.repo_path.clone() else {
            return;
        };
        args["repo"] = json!(repo);
        if let Some(host) = &self.host_id {
            args["host"] = json!(host);
        }
        dispatch_user(cx, id, args);
    }

    pub(super) fn dispatch_copy_hash(&self, hash: String, cx: &mut Context<Self>) {
        dispatch_user(cx, command_provider::COPY_HASH, json!({"hash": hash}));
    }

    pub(super) fn run_git_op(
        &mut self,
        operation: labonair_git::GitFuture<()>,
        map_error: fn(String) -> labonair_commands_core::CommandError,
        cx: &mut Context<Self>,
    ) -> gpui::Task<labonair_commands_core::CommandResult> {
        let operation = self.tokio.spawn(operation);
        cx.spawn(async move |this, cx| {
            let result = match operation.await {
                Ok(Ok(())) => {
                    let _ = this.update(cx, |this, cx| this.reload(cx));
                    Ok(serde_json::Value::Null)
                }
                Ok(Err(error)) => Err(map_error(error)),
                Err(error) => Err(labonair_commands_core::CommandError::failed(
                    error.to_string(),
                )),
            };
            result
        })
    }

    pub(super) fn open_branch_prompt(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(hash), Some(repo)) = (self.commit_hash(idx), self.repo_path.clone()) else {
            return;
        };
        let input = cx.new(|cx| text_field(window, cx).placeholder("Branch name"));
        let subscription =
            cx.subscribe(&input, |this, _input, event: &InputEvent, cx| match event {
                InputEvent::Focus => {
                    this.branch_prompt_focused = true;
                    cx.notify();
                }
                InputEvent::Blur => {
                    this.branch_prompt_focused = false;
                    cx.notify();
                }
                _ => {}
            });
        self.branch_prompt = Some(BranchPrompt {
            hash,
            repo,
            host: self.host_id.clone(),
            input: input.clone(),
        });
        self._branch_prompt_input_subscription = Some(subscription);
        input.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    pub(super) fn close_branch_prompt(&mut self, window: &mut Window) {
        self.branch_prompt = None;
        self._branch_prompt_input_subscription = None;
        self.branch_prompt_focused = false;
        window.focus(&self.focus);
    }

    pub(super) fn submit_branch_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.branch_prompt.take() else {
            return;
        };
        let name = prompt.input.read(cx).value().to_string();
        self._branch_prompt_input_subscription = None;
        self.branch_prompt_focused = false;
        window.focus(&self.focus);
        if !name.trim().is_empty() {
            let mut args = json!({"name": name.trim(), "from": prompt.hash, "repo": prompt.repo});
            if let Some(host) = prompt.host {
                args["host"] = json!(host);
            }
            dispatch_user(cx, labonair_git::command_provider::CREATE_BRANCH, args);
        }
        cx.notify();
    }

    pub(super) fn render_commit_menu(
        &self,
        _c: GraphColors,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let (idx, pos) = self.commit_menu?;
        let commit = self.commits.get(idx)?;
        let full = commit.info.hash.clone();
        let short: String = full.chars().take(7).collect();
        let view = cx.entity();
        let close = {
            let v = view.clone();
            move |cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.commit_menu = None;
                    cx.notify()
                })
            }
        };
        let items = vec![
            MenuItem::new("gg-view", "View Changes").on_click({
                let v = view.clone();
                move |_, _w, cx| {
                    v.update(cx, |this, cx| {
                        this.commit_menu = None;
                        if let Some(hash) = this.commit_hash(idx) {
                            this.dispatch_repo_command(
                                command_provider::OPEN_COMMIT_DIFF,
                                json!({"hash": hash}),
                                cx,
                            );
                        }
                    })
                }
            }),
            MenuItem::separator(),
            MenuItem::new("gg-checkout", "Checkout (detached HEAD)").on_click({
                let v = view.clone();
                move |_, _w, cx| {
                    v.update(cx, |this, cx| {
                        this.commit_menu = None;
                        if let Some(hash) = this.commit_hash(idx) {
                            this.dispatch_repo_command(
                                labonair_git::command_provider::CHECKOUT,
                                json!({"ref": hash}),
                                cx,
                            );
                        }
                    })
                }
            }),
            MenuItem::new("gg-branch", "Create Branch Here\u{2026}")
                .icon(IconName::GitBranch)
                .on_click({
                    let v = view.clone();
                    move |_, w, cx| {
                        v.update(cx, |this, cx| {
                            this.commit_menu = None;
                            this.open_branch_prompt(idx, w, cx);
                        })
                    }
                }),
            MenuItem::separator(),
            MenuItem::new("gg-cherry", "Cherry-pick").on_click({
                let v = view.clone();
                move |_, _w, cx| {
                    v.update(cx, |this, cx| {
                        this.commit_menu = None;
                        if let Some(hash) = this.commit_hash(idx) {
                            this.dispatch_repo_command(
                                command_provider::CHERRY_PICK,
                                json!({"hash": hash}),
                                cx,
                            );
                        }
                    })
                }
            }),
            MenuItem::separator(),
            MenuItem::new("gg-copy-hash", "Copy Hash")
                .icon(IconName::Copy)
                .on_click({
                    let full = full.clone();
                    let v = view.clone();
                    let close = close.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| this.dispatch_copy_hash(full.clone(), cx));
                        close(cx);
                    }
                }),
            MenuItem::new("gg-copy-short", "Copy Short Hash")
                .icon(IconName::Copy)
                .on_click({
                    let short = short.clone();
                    let v = view.clone();
                    let close = close.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| this.dispatch_copy_hash(short.clone(), cx));
                        close(cx);
                    }
                }),
        ];
        let dismiss = {
            let v = view.clone();
            move |_w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.commit_menu = None;
                    cx.notify()
                })
            }
        };
        Some(context_menu(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        ))
    }

    pub(super) fn render_branch_prompt(
        &self,
        c: GraphColors,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let input = &self.branch_prompt.as_ref()?.input;
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(labonair_theme::store::modal_scrim())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.close_branch_prompt(window);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .key_context("GitGraphBranchPrompt")
                        .on_key_down(cx.listener(Self::on_branch_prompt_key))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_, _: &MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                            }),
                        )
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w(px(320.0))
                        .p_3()
                        .rounded_md()
                        .bg(c.palette.card)
                        .border_1()
                        .border_color(c.palette.border)
                        .child(
                            div()
                                .text_size(c.palette.text(12.0))
                                .text_color(c.palette.fg)
                                .child("Create branch at this commit"),
                        )
                        .child(text_field_surface(
                            "git-graph-branch-name",
                            c.palette,
                            if self.branch_prompt_focused {
                                TextFieldState::Focused
                            } else {
                                TextFieldState::Normal
                            },
                            text_input(input, c.palette),
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(keybinding_hint("Create", ["Enter"], c.palette))
                                .child(keybinding_hint("Cancel", ["Esc"], c.palette)),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn on_branch_prompt_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.branch_prompt.is_none() {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => self.close_branch_prompt(window),
            "enter" => self.submit_branch_prompt(window, cx),
            _ => return,
        }
        cx.notify();
        cx.stop_propagation();
    }
}

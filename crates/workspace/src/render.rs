// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Rendering of the [`Workspace`]: the window content, docks, empty and
//! server-stopped surfaces, the overlay layer and the escape-key handling of
//! its prompts.

use crate::dock::{position_slug, RESIZE_HANDLE_SIZE};
use crate::remote_edits::complete_remote_edit_open;
use crate::ssh_connection::ConnectionState;
use crate::workspace_events::WorkspaceEvent;
use crate::{problems, DragGhost, PendingOpen, Workspace};
use gpui::prelude::FluentBuilder as _;
use gpui::AppContext as _;
use gpui::InteractiveElement as _;
use gpui::ParentElement as _;
use gpui::StatefulInteractiveElement as _;
use gpui::Styled as _;
use gpui::{
    div, px, App, ClickEvent, Context, DragMoveEvent, ExternalPaths, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Render, SharedString, Window,
};
use labonair_settings::{Settings as _, ThemeSettings};
use labonair_ui_kit::{ButtonSize, ButtonVariant, Palette};

impl Workspace {
    fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.resume_lost_sessions(window, cx);
        let active_space = self.spaces.read(cx).active_id();
        let active = self
            .tabs
            .read(cx)
            .active()
            .filter(|tab| tab.space_id == active_space)
            .cloned();
        let Some(active) = active else {
            if crate::server_workspace::shows_stopped_screen(
                self.server_workspace.read(cx).state(),
                !self.tabs.read(cx).is_empty(),
            ) {
                return div()
                    .size_full()
                    .relative()
                    .child(self.render_server_stopped(cx))
                    .into_any_element();
            }
            let surface = self.render_empty_surface(cx).into_any_element();
            return self.under_corner_strip(surface, cx);
        };
        self.ensure_layout(active.id, cx);
        self.render_pane_area(active.id, window, cx)
    }

    fn under_corner_strip(
        &mut self,
        content: gpui::AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match self.corner_strip(crate::window_corner::CornerOwner::Center, cx) {
            Some(strip) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(strip)
                .child(div().flex_1().min_h_0().min_w_0().child(content))
                .into_any_element(),
            None => content,
        }
    }

    pub(crate) fn placeholder(&self, title: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.read(cx);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.background())
            .text_color(theme.muted_foreground())
            .text_size(labonair_ui_kit::ui_text(cx, 14.0))
            .child(SharedString::from(format!(
                "{title} — coming in a later phase"
            )))
    }

    /// The server is stopped or failed and nothing is starting it: no session
    /// can be created (ADR 0007 decision 6).
    pub(crate) fn session_server_down(&self, cx: &App) -> bool {
        self.server_workspace.read(cx).state().is_down()
    }

    /// The "Labonair Server Is Stopped" empty state, in place of the tabs.
    fn render_server_stopped(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme.read(cx);
        let bg = theme.background();
        let c = Palette::from_theme(theme);
        let reason = match self.server_workspace.read(cx).state() {
            crate::server_workspace::ConnectionState::Failed(reason) => Some(reason.clone()),
            _ => None,
        };
        let mut notice = labonair_ui_kit::state_screen(
            labonair_ui_kit::Severity::Warning,
            c,
            problems::SERVER_STOPPED.title,
        )
        .background(bg)
        .child(SharedString::from(problems::SERVER_STOPPED.detail));
        if let Some(reason) = reason {
            notice = notice.child(SharedString::from(reason));
        }
        notice
            .action(
                labonair_ui_kit::button(
                    "server-diagnostics",
                    c,
                    ButtonVariant::Subtle,
                    ButtonSize::Sm,
                )
                .child("Open Diagnostics\u{2026}")
                .on_click(cx.listener(|_, _: &ClickEvent, _window, cx| {
                    cx.emit(WorkspaceEvent::OpenSessionsSettings);
                })),
            )
            .action(
                labonair_ui_kit::button("server-start", c, ButtonVariant::Action, ButtonSize::Sm)
                    .child("Start Again")
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.retry_session_server(cx);
                    })),
            )
            .into_any_element()
    }

    /// The empty-workspace surface, shown when no tabs are open. Double-click
    /// opens a local terminal; dropping files opens an editor tab for each.
    pub(crate) fn render_empty_surface(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.read(cx);
        let bg = theme.background();
        // Floating layout: let the window canvas show through, no card.
        let floating = theme.metrics().pane_layout == labonair_theme::PaneLayout::Comfortable;

        div()
            .id("empty-workspace")
            .size_full()
            .when(!floating, |d| d.bg(bg))
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 {
                    this.new_terminal_tab(window, cx);
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                for path in paths.paths() {
                    if let Some(p) = path.to_str() {
                        this.open_file(p.to_string(), false, window, cx);
                    }
                }
            }))
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Value carried while dragging a dock's edge handle — the position tells the
/// the drop handler which dock to resize and along which axis. See
/// [`Workspace::render_dock`].
#[derive(Clone, Copy)]
struct DockResize(labonair_panel::DockPosition);

impl Workspace {
    /// Render one edge dock: the active panel's body filling the dock,
    /// a 1px structural border on the workspace-facing edge, and an *overlaid*
    /// resize hit target straddling that border (no generic title/move header —
    /// panel movement lives on the status-bar button's context menu). Left/right
    /// docks are width-resizable; the bottom dock is height-resizable.
    /// Double-clicking the handle restores the default size. A zoomed dock fills
    /// its axis and drops the handle.
    pub(crate) fn render_dock(
        &mut self,
        pos: labonair_panel::DockPosition,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::window_corner::CornerOwner;
        use labonair_panel::DockPosition;

        let (sidebar_bg, sidebar_fg, sidebar_border) = {
            let theme = self.theme.read(cx);
            (
                theme.sidebar_bg(),
                theme.sidebar_fg(),
                theme.sidebar_border(),
            )
        };

        // Comfortable layout: a dock is a floating card like a pane — rounded,
        // rimmed, shadowed, with a gap margin on its outer sides (the pane
        // area supplies the gap on the inner side). Compact keeps the flat
        // dock with its structural border.
        let (style, tiling) = self.pane_style(cx);
        let framed = style.is_framed();
        let margins = crate::frame_insets::dock_margins(
            framed,
            tiling.gap,
            match pos {
                labonair_panel::DockPosition::Left => crate::frame_insets::DockEdge::Left,
                labonair_panel::DockPosition::Right => crate::frame_insets::DockEdge::Right,
                labonair_panel::DockPosition::Bottom => crate::frame_insets::DockEdge::Bottom,
            },
            Self::no_titlebar(cx),
        );
        let card = Palette::from_theme(self.theme.read(cx));
        let is_bottom = pos == DockPosition::Bottom;
        let integrated = Self::tabs_in_sidebar(cx)
            && self.docks.dock(pos).active_name() == Some("tabs")
            && ThemeSettings::try_get(cx).is_some_and(|s| s.sidebar_style() == "integrated");
        let (size, zoomed, body) = {
            let dock = self.docks.dock(pos);
            let body: Option<gpui::AnyElement> = dock.active_panel().map(|handle| {
                handle
                    .to_any()
                    .cached(gpui::StyleRefinement::default().size_full())
                    .into_any_element()
            });
            (f32::from(dock.size()), dock.is_zoomed(), body)
        };

        // 6px transparent hit target, absolutely positioned so it does not
        // consume layout width/height; it straddles the 1px structural border.
        let handle = (!zoomed).then(|| {
            div()
                .id(SharedString::from(format!(
                    "dock-handle-{}",
                    position_slug(pos)
                )))
                .absolute()
                .when(!is_bottom, |d| {
                    d.top(px(0.0))
                        .bottom(px(0.0))
                        .w(RESIZE_HANDLE_SIZE)
                        .cursor_col_resize()
                })
                .when(is_bottom, |d| {
                    d.left(px(0.0))
                        .right(px(0.0))
                        .h(RESIZE_HANDLE_SIZE)
                        .cursor_row_resize()
                })
                .when(pos == DockPosition::Left, |d| d.right(px(-3.0)))
                .when(pos == DockPosition::Right, |d| d.left(px(-3.0)))
                .when(is_bottom, |d| d.top(px(-3.0)))
                .on_drag(DockResize(pos), |_, _, _, cx| cx.new(|_| DragGhost))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                        if ev.click_count >= 2 {
                            this.docks.reset_size(pos, cx);
                        }
                        cx.stop_propagation();
                    }),
                )
        });

        let strip = match pos {
            DockPosition::Left => self.dock_top_strip(CornerOwner::LeftDock, cx),
            DockPosition::Right => self.dock_top_strip(CornerOwner::RightDock, cx),
            DockPosition::Bottom => None,
        };
        let body = match (&strip, body) {
            (Some(_), Some(body)) => Some(div().flex_1().min_h_0().child(body).into_any_element()),
            (_, body) => body,
        };

        div()
            .relative()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .when(!zoomed && !is_bottom, |d| d.w(px(size)))
            .when(!zoomed && is_bottom, |d| d.h(px(size)))
            .when(zoomed, |d| d.flex_1())
            // Side docks get their height from the row's stretch: `h_full`
            // plus the top margin would push the card into the statusbar.
            .when(is_bottom, |d| d.w_full())
            .when(!integrated, |d| {
                d.bg(if framed { card.dock_card } else { sidebar_bg })
            })
            .text_color(sidebar_fg)
            .when(framed && !integrated, |d| {
                // GPUI clips to rectangles: the inset keeps square panel
                // content inside the rounded corners (as pane bodies do).
                d.rounded(px(card.radius.lg))
                    .border_1()
                    .border_color(card.pane_line)
                    .shadow(card.pane_shadow())
                    // Inset only along the rounded-corner axis; the content
                    // uses the full card width (hover / active fills).
                    .when(!is_bottom, |d| d.py(px(card.radius.lg * 0.3)))
                    .when(is_bottom, |d| d.px(px(card.radius.lg * 0.3)))
                    .ml(px(margins.left))
                    .mr(px(margins.right))
                    .mt(px(margins.top))
                    .mb(px(margins.bottom))
            })
            .when(!framed && !integrated && pos == DockPosition::Left, |d| {
                d.border_r_1().border_color(sidebar_border)
            })
            .when(!framed && pos == DockPosition::Right, |d| {
                d.border_l_1().border_color(sidebar_border)
            })
            .when(!framed && is_bottom, |d| {
                d.border_t_1().border_color(sidebar_border)
            })
            .children(strip)
            .children(body)
            .children(handle)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span =
            tracing::trace_span!(target: "labonair::perf", "render", view = "workspace").entered();
        self.apply_pending_shared_state(window, cx);
        self.drain_editor_git_actions(cx);
        // keep `labonair-settings`'s active project root in sync
        // with the explicit workspace identity (cheap no-op unless it
        // changed — see the method doc).
        if !self.pending_open.is_empty() {
            for open in std::mem::take(&mut self.pending_open) {
                match open {
                    PendingOpen::RemoteEdit {
                        session_id,
                        remote_path,
                        host_id,
                        temp_path,
                        opened,
                    } => {
                        self.open_remote_edit(
                            session_id,
                            remote_path,
                            host_id,
                            temp_path,
                            window,
                            cx,
                        );
                        complete_remote_edit_open(&opened);
                    }
                }
            }
        }
        // A failed connection overlay on the active tab also takes focus so
        // Enter can retry it.
        let active_failed = self
            .tabs
            .read(cx)
            .active()
            .map(|a| a.id)
            .and_then(|id| {
                self.panes
                    .ssh_links()
                    .find(|t| t.tab_id == id)
                    .map(|t| t.ssh_id.clone())
                    .or_else(|| self.panes.sftp(id).map(|s| s.session_id.clone()))
            })
            .and_then(|sid| {
                self.ssh_store(cx)
                    .read(cx)
                    .get(&sid)
                    .map(|e| e.state == ConnectionState::Error)
            })
            .unwrap_or(false);
        let want_prompt = self.ssh_ui.connect.read(cx).has_prompt() || active_failed;
        if want_prompt && !self.ssh_ui.prompt_shown {
            window.focus(self.ssh_ui.connect.read(cx).focus_handle());
        }
        self.ssh_ui.prompt_shown = want_prompt;

        self.update_corner(window, cx);
        let content = self.render_content(window, cx);
        let confirm = self
            .closing
            .prompt()
            .map(|target| self.render_confirm(target, cx).into_any_element());
        let quit_confirm = self
            .closing
            .quit_pending()
            .then(|| self.render_quit_confirm(cx).into_any_element());
        let host_confirm = self.render_host_confirmation(cx);
        let space_removal = self.render_space_removal(cx);
        if self.spaces_ui.picker_refocus && self.spaces_ui.actions_menu.mounted().is_none() {
            self.spaces_ui.picker_refocus = false;
            if self.spaces_ui.picker.is_open() {
                window.focus(&self.spaces_ui.picker_focus);
            }
        }
        let trust_prompt = self.render_project_trust(window, cx);
        self.tick_menus(window, cx);
        let context_menu = self
            .tab_strip
            .context_menu
            .mounted()
            .map(|(&(id, pos), closing)| (id, pos, closing))
            .map(|(id, pos, closing)| {
                self.render_context_menu(id, pos, closing, cx)
                    .into_any_element()
            });
        let new_tab_menu = self
            .tab_strip
            .new_tab_menu
            .mounted()
            .map(|(&pos, closing)| (pos, closing))
            .map(|(pos, closing)| {
                self.render_new_tab_menu(pos, closing, cx)
                    .into_any_element()
            });
        let tab_hover = self.render_tab_hover(cx);
        let space_picker = self
            .spaces_ui
            .picker
            .mounted()
            .map(|(state, closing)| (*state, closing))
            .map(|(state, closing)| self.render_space_picker(state, closing, cx));
        let space_actions_menu = self
            .spaces_ui
            .actions_menu
            .mounted()
            .map(|(&(id, pos), closing)| (id, pos, closing))
            .map(|(id, pos, closing)| self.render_space_actions_menu(id, pos, closing, cx));

        // The three edge docks and the drag-to-resize handler compose here, so the shell only
        // has to `.child(workspace.clone())`.
        use labonair_panel::DockPosition;
        let left_dock = self.render_dock_slot(DockPosition::Left, window, cx);
        let right_dock = self.render_dock_slot(DockPosition::Right, window, cx);
        let bottom_dock = self.render_dock_slot(DockPosition::Bottom, window, cx);
        let center = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().min_w_0().child(content))
            .children(bottom_dock);
        // The docks' outer margin is part of the area the drag is measured in.
        let dock_gap = {
            let (style, tiling) = self.pane_style(cx);
            if style.is_framed() {
                tiling.gap
            } else {
                0.0
            }
        };
        let docked = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .children(left_dock)
            .child(center)
            .children(right_dock)
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<DockResize>, _window, cx| {
                    let pos = ev.drag(cx).0;
                    let b = ev.bounds;
                    let p = ev.event.position;
                    let size = match pos {
                        DockPosition::Left => f32::from(p.x - b.origin.x) - dock_gap,
                        DockPosition::Right => {
                            f32::from(b.origin.x + b.size.width - p.x) - dock_gap
                        }
                        DockPosition::Bottom => {
                            f32::from(b.origin.y + b.size.height - p.y) - dock_gap
                        }
                    };
                    this.docks.set_size(pos, size, cx);
                }),
            );

        let probe = labonair_ui_kit::render_probe::enter("workspace", cx);
        div()
            .track_focus(&self.focus_handle)
            .key_context("Workspace")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .on_key_down(cx.listener(Self::on_key_down))
            .capture_key_down(cx.listener(Self::cancel_drag_on_escape))
            .child(docked)
            .children(confirm)
            .children(quit_confirm)
            .children(host_confirm)
            .children(space_removal)
            .children(context_menu)
            .children(new_tab_menu)
            .children(tab_hover)
            .children(space_picker)
            .children(space_actions_menu)
            .children(trust_prompt)
            .children(probe)
    }
}

impl Workspace {
    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if self.closing.quit_pending() && ks.key == "escape" {
            self.cancel_quit(window, cx);
            cx.stop_propagation();
        } else if self.spaces_ui.pending_removal.is_some() && ks.key == "escape" {
            self.cancel_space_removal(cx);
            cx.stop_propagation();
        } else if self.pending_host_confirmation.is_some() && ks.key == "escape" {
            self.cancel_host_confirmation(window, cx);
            cx.stop_propagation();
        } else if self.closing.prompt().is_some() && ks.key == "escape" {
            self.cancel_pending_close(window, cx);
            cx.stop_propagation();
        }
    }
}

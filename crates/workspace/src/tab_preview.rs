// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Static sample of the tab chrome in both presentations, built from the same
//! blocks, buttons and space header the workspace renders. The composition root
//! hands it to Settings.

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, AnyElement, App, Div, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled,
};
use labonair_settings::{Settings as _, WorkspaceSettings};
use labonair_terminal::agent::{Agent, AgentStatus};
use labonair_theme::PaneLayout;
use labonair_ui_kit::{IconName, ListItem, Palette, TabIcon, TabLayout};

use crate::agent_integration::badge_status;
use crate::pane_kind::PaneKind;
use crate::spaces_ui::{space_chevron, space_more_button, space_tab_count, style_space_header};
use crate::tab_icons::{TabIconQuery, TabIconRegistry};
use crate::tab_strip::{
    history_button, horizontal_strip, new_space_button, new_tab_button, sidebar_footer_row,
    sidebar_new_tab_button, size_tab_block, spaces_trigger, tab_block, tab_look, tab_title,
    vertical_strip,
};

const SPACE_NAME: &str = "Space";

struct Sample {
    id: &'static str,
    /// Panes of the tab, the focused one first.
    panes: &'static [(PaneKind, Option<Agent>)],
    status: Option<AgentStatus>,
    selected: bool,
}

const SIDEBAR: [Sample; 3] = [
    Sample {
        id: "preview-sidebar-claude",
        panes: &[
            (PaneKind::Terminal, Some(Agent::ClaudeCode)),
            (PaneKind::Editor, None),
            (PaneKind::Terminal, None),
        ],
        status: Some(AgentStatus::Working),
        selected: true,
    },
    Sample {
        id: "preview-sidebar-codex",
        panes: &[(PaneKind::Terminal, Some(Agent::Codex))],
        status: Some(AgentStatus::Blocked),
        selected: false,
    },
    Sample {
        id: "preview-sidebar-terminal",
        panes: &[(PaneKind::Terminal, None)],
        status: None,
        selected: false,
    },
];

const TABBAR: [Sample; 3] = [
    Sample {
        id: "preview-tabbar-pi",
        panes: &[
            (PaneKind::Terminal, Some(Agent::Pi)),
            (PaneKind::Editor, None),
        ],
        status: Some(AgentStatus::Error),
        selected: true,
    },
    Sample {
        id: "preview-tabbar-opencode",
        panes: &[(PaneKind::Terminal, Some(Agent::OpenCode))],
        status: Some(AgentStatus::Done),
        selected: false,
    },
    Sample {
        id: "preview-tabbar-editor",
        panes: &[(PaneKind::Editor, None)],
        status: None,
        selected: false,
    },
];

impl Sample {
    fn label(&self) -> SharedString {
        match self.panes[0] {
            (_, Some(agent)) => agent.label().into(),
            (PaneKind::Editor, None) => "main.rs".into(),
            _ => "Terminal".into(),
        }
    }

    fn icons(&self, registry: &TabIconRegistry) -> Vec<TabIcon> {
        self.panes
            .iter()
            .map(|&(kind, agent)| {
                let mut query = TabIconQuery::new(kind);
                query.agent = agent;
                registry.resolve(&query)
            })
            .collect()
    }
}

fn tab(sample: &Sample, layout: TabLayout, compact: bool, c: Palette, cx: &App) -> AnyElement {
    let sidebar = layout == TabLayout::Vertical;
    let look = tab_look(cx);
    let fill = look.fills(sidebar, false);
    let settings = WorkspaceSettings::try_get(cx);
    let status = sample
        .status
        .filter(|_| {
            let agent = sample.panes[0].1;
            settings
                .zip(agent)
                .is_none_or(|(settings, agent)| settings.agent_integration_enabled(agent.key()))
        })
        .and_then(|status| badge_status([status].into_iter(), settings));
    let label = sample.label();
    let block = tab_block(
        sample.id,
        c,
        look,
        layout,
        label.clone(),
        &sample.icons(TabIconRegistry::read(cx)),
        status,
    )
    .edge_to_edge(sidebar && compact)
    .selected(sample.selected)
    .label_content(tab_title(label, sidebar, fill))
    .on_close(|_, _| {})
    .render();
    size_tab_block(block, c, look.density, sidebar, fill).into_any_element()
}

fn space_header(compact: bool, c: Palette, cx: &App) -> AnyElement {
    ListItem::new("preview-space-header", c)
        .child(space_chevron(c, false, true))
        .child(div().flex_1().min_w_0().child(SPACE_NAME))
        .trailing(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(space_tab_count(c, SIDEBAR.len(), true, cx))
                .child(space_more_button("preview-space-more", c)),
        )
        .extra(move |row| style_space_header(row, c, true, compact))
        .into_any_element()
}

fn sidebar(compact: bool, c: Palette, cx: &App) -> Div {
    let (history, new_tab) = WorkspaceSettings::try_get(cx).map_or((false, true), |s| {
        (s.show_nav_history_buttons(), s.show_tab_bar_buttons())
    });
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(c.space(240.0))
        .child(
            vertical_strip("preview-sidebar-strip", c, compact)
                .child(space_header(compact, c, cx))
                .children(
                    SIDEBAR
                        .iter()
                        .map(|sample| tab(sample, TabLayout::Vertical, compact, c, cx)),
                ),
        )
        .child(
            sidebar_footer_row(c)
                .when(history, |row| {
                    row.child(history_buttons("preview-sidebar-nav", c))
                })
                .child(div().flex_1())
                .when(new_tab, |row| row.child(sidebar_new_tab_button(c)))
                .child(new_space_button(c)),
        )
}

fn history_buttons(id: &'static str, c: Palette) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .child(history_button("tab-previous", c, IconName::ArrowLeft).render())
        .child(history_button("tab-next", c, IconName::ArrowRight).render())
}

fn tabbar(compact: bool, c: Palette, cx: &App) -> Div {
    let (history, buttons) = WorkspaceSettings::try_get(cx).map_or((false, true), |s| {
        (s.show_nav_history_buttons(), s.show_tab_bar_buttons())
    });
    let look = tab_look(cx);
    div()
        .flex()
        .items_center()
        .gap_1()
        .w_full()
        .p(c.space(6.0))
        .when(history, |bar| {
            bar.child(history_buttons("preview-tabbar-nav", c))
        })
        .when(buttons, |bar| {
            bar.child(spaces_trigger(c, Some(SPACE_NAME.into())))
        })
        .child(
            horizontal_strip(
                "preview-tabbar-strip",
                c,
                look.fills(false, false),
                look.shows_background(!TABBAR.is_empty()),
            )
            .overflow_hidden()
            .children(
                TABBAR
                    .iter()
                    .map(|sample| tab(sample, TabLayout::Horizontal, compact, c, cx)),
            ),
        )
        .when(buttons, |bar| bar.child(new_tab_button(c)))
}

/// Stand-in for the workspace next to the chrome being previewed.
fn content_placeholder(c: Palette) -> Div {
    let line = |width: f32| {
        div()
            .h(c.space(6.0))
            .w(c.space(width))
            .rounded_full()
            .bg(c.line_subtle)
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h(c.space(56.0))
        .overflow_hidden()
        .gap(c.space(8.0))
        .p(c.space(12.0))
        .bg(c.bg)
        .child(line(120.0))
        .child(line(180.0))
        .child(line(90.0))
}

/// A titled miniature window; the outlined region is the previewed chrome.
fn window_frame(title: &'static str, window: Div, c: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(c.space(6.0))
        .child(
            div()
                .text_size(c.control_space(12.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(c.muted)
                .child(title),
        )
        .child(
            window
                .flex()
                .flex_1()
                .rounded(px(c.radius.lg))
                .border_1()
                .border_color(c.line_subtle)
                .overflow_hidden(),
        )
}

fn chrome_region(chrome: Div, c: Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .rounded(px(c.radius.md))
        .border_1()
        .border_color(c.primary)
        .bg(c.toolbar_bg)
        .child(chrome)
}

/// Sidebar and tabbar presentation of the same tab components.
pub fn tab_preview(c: Palette, cx: &App) -> AnyElement {
    let compact = labonair_theme::theme_store(cx)
        .read(cx)
        .metrics()
        .pane_layout
        == PaneLayout::Compact;
    div()
        .flex()
        .flex_row()
        .w_full()
        .gap(c.space(12.0))
        .p(c.space(12.0))
        .child(window_frame(
            "Sidebar",
            div()
                .flex()
                .child(chrome_region(sidebar(compact, c, cx), c))
                .child(content_placeholder(c)),
            c,
        ))
        .child(window_frame(
            "Tabbar",
            div()
                .flex()
                .flex_col()
                .child(chrome_region(tabbar(compact, c, cx).flex_1(), c).w_full())
                .child(content_placeholder(c)),
            c,
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Preview;

    impl gpui::Render for Preview {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let theme = labonair_theme::theme_store(cx);
            tab_preview(Palette::from_theme(theme.read(cx)), cx)
        }
    }

    #[gpui::test]
    fn the_preview_draws(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| labonair_theme::store::init(gpui::WindowAppearance::Dark, cx));
        let (_, cx) = cx.add_window_view(|_, _| Preview);
        cx.run_until_parked();
    }

    #[test]
    fn samples_resolve_the_registry_icons() {
        let paths: Vec<_> = SIDEBAR
            .iter()
            .chain(&TABBAR)
            .map(|sample| sample.icons(&TabIconRegistry::builtin())[0].path())
            .collect();
        assert_eq!(
            paths,
            [
                "tabs/agent-claude.svg",
                "tabs/agent-codex.svg",
                "tabs/terminal.svg",
                "tabs/agent-pi.svg",
                "tabs/agent-opencode.svg",
                "tabs/editor.svg",
            ]
        );
    }
}

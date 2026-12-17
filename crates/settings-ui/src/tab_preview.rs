// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Live side-by-side previews of sidebar and tabbar items.

use gpui::{div, px, AnyElement, App, IntoElement, ParentElement, SharedString, Styled};
use labonair_settings::{AgentActivityStatus, Settings as _, ThemeSettings, WorkspaceSettings};
use labonair_ui_kit::{
    activity_marker, floating_tab_strip, tab_item, ActivityMarker, Palette, TabDensity, TabIcon,
    TabLayout, TabShape, TabStyle,
};

const CLAUDE_ICON: TabIcon = TabIcon("tabs/agent-claude.svg");
const CODEX_ICON: TabIcon = TabIcon("tabs/agent-codex.svg");
const PI_ICON: TabIcon = TabIcon("tabs/agent-pi.svg");
const OPENCODE_ICON: TabIcon = TabIcon("tabs/agent-opencode.svg");

#[derive(Clone, Copy)]
struct SampleTab {
    label: &'static str,
    provider: &'static str,
    icon: TabIcon,
    status: AgentActivityStatus,
    selected: bool,
}

const SAMPLES: [SampleTab; 4] = [
    SampleTab {
        label: "Agent Alpha",
        provider: "claude",
        icon: CLAUDE_ICON,
        status: AgentActivityStatus::Working,
        selected: true,
    },
    SampleTab {
        label: "Agent Beta",
        provider: "codex",
        icon: CODEX_ICON,
        status: AgentActivityStatus::Blocked,
        selected: false,
    },
    SampleTab {
        label: "Agent Gamma",
        provider: "pi",
        icon: PI_ICON,
        status: AgentActivityStatus::Error,
        selected: true,
    },
    SampleTab {
        label: "Agent Delta",
        provider: "opencode",
        icon: OPENCODE_ICON,
        status: AgentActivityStatus::Done,
        selected: false,
    },
];

fn marker_for(status: AgentActivityStatus) -> ActivityMarker {
    match status {
        AgentActivityStatus::Working => ActivityMarker::Progress,
        AgentActivityStatus::Blocked => ActivityMarker::Warning,
        AgentActivityStatus::Error => ActivityMarker::Error,
        AgentActivityStatus::Done => ActivityMarker::Success,
    }
}

fn status_name(status: AgentActivityStatus) -> &'static str {
    match status {
        AgentActivityStatus::Working => "Working",
        AgentActivityStatus::Blocked => "Blocked",
        AgentActivityStatus::Error => "Error",
        AgentActivityStatus::Done => "Done",
    }
}

fn marker_enabled(settings: Option<&WorkspaceSettings>, sample: SampleTab) -> bool {
    settings.is_none_or(|settings| {
        settings.agent_integrations_enabled()
            && settings.agent_integration_enabled(sample.provider)
            && settings.agent_activity(sample.status).show_in_tabs
    })
}

struct TabPreviewSettings<'a> {
    density: TabDensity,
    shape: TabShape,
    icon_count: usize,
    fill_space: bool,
    workspace: Option<&'a WorkspaceSettings>,
}

fn render_tab(
    id: &'static str,
    sample: SampleTab,
    layout: TabLayout,
    c: Palette,
    settings: &TabPreviewSettings<'_>,
) -> gpui::Stateful<gpui::Div> {
    let mut tab = tab_item(
        id,
        c,
        SharedString::from(format!("{} · {}", sample.label, status_name(sample.status))),
    )
    .style(TabStyle::Floating)
    .layout(layout)
    .density_shape(settings.density, settings.shape)
    .leading_icons(vec![sample.icon; settings.icon_count])
    .selected(sample.selected);
    if marker_enabled(settings.workspace, sample) {
        tab = tab.badge(activity_marker(marker_for(sample.status), &c));
    }
    let tab = tab.render();
    if layout == TabLayout::Horizontal && settings.fill_space {
        tab.flex_1()
    } else {
        tab
    }
}

fn preview_panel(title: &'static str, preview: impl IntoElement, c: Palette) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(319.0))
        .gap(c.space(8.0))
        .p(c.space(12.0))
        .child(
            div()
                .text_size(c.control_space(12.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(c.muted)
                .child(title),
        )
        .child(preview)
        .into_any_element()
}

pub(crate) fn render(c: Palette, cx: &App) -> AnyElement {
    let appearance = ThemeSettings::try_get(cx);
    let workspace = WorkspaceSettings::try_get(cx);
    let count = appearance.map_or(3, ThemeSettings::tab_icon_count);
    let (density, shape, fill_space) = appearance.map_or_else(Default::default, |settings| {
        (
            TabDensity::from_setting(settings.ui_density()),
            TabShape::from_setting(settings.tab_shape()),
            settings.tab_fill_space(),
        )
    });
    let preview_settings = TabPreviewSettings {
        density,
        shape,
        icon_count: count,
        fill_space,
        workspace,
    };
    let [sidebar_alpha, sidebar_beta, tabbar_gamma, tabbar_delta] = SAMPLES;
    let sidebar = floating_tab_strip("agent-preview-sidebar-strip", c, TabLayout::Vertical)
        .w_full()
        .children([
            render_tab(
                "agent-preview-sidebar-alpha",
                sidebar_alpha,
                TabLayout::Vertical,
                c,
                &preview_settings,
            ),
            render_tab(
                "agent-preview-sidebar-beta",
                sidebar_beta,
                TabLayout::Vertical,
                c,
                &preview_settings,
            ),
        ]);
    let tabbar = floating_tab_strip("agent-preview-tabbar-strip", c, TabLayout::Horizontal)
        .w_full()
        .children([
            render_tab(
                "agent-preview-tabbar-gamma",
                tabbar_gamma,
                TabLayout::Horizontal,
                c,
                &preview_settings,
            ),
            render_tab(
                "agent-preview-tabbar-delta",
                tabbar_delta,
                TabLayout::Horizontal,
                c,
                &preview_settings,
            ),
        ]);

    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .w_full()
        .rounded(px(c.radius.lg))
        .border_1()
        .border_color(c.line_subtle)
        .bg(c.bg)
        .child(preview_panel("Sidebar preview", sidebar, c))
        .child(preview_panel("Tabbar preview", tabbar, c))
        .into_any_element()
}

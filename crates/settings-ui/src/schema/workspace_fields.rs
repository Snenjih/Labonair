// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings fields of the workspace area.

use super::*;

pub(super) fn fields() -> Vec<AnyField> {
    use FieldControl::{Float, Int, Positions, Segmented, Select, Switch, Tiles};
    vec![
        agent_integration_field!(
            enabled,
            "enabled",
            Switch,
            "Agent integrations",
            "Track status, alerts and keep-awake requests for supported coding agents. Agent brand icons remain visible when tracking is off."
        ),
        agent_integration_field!(
            claude_code,
            "claudeCode",
            Switch,
            "Claude Code",
            "Track Claude Code status and activity."
        ),
        agent_integration_field!(
            codex,
            "codex",
            Switch,
            "Codex",
            "Track Codex status and activity."
        ),
        agent_integration_field!(
            pi,
            "pi",
            Switch,
            "Pi",
            "Track Pi status and activity."
        ),
        agent_integration_field!(
            open_code,
            "openCode",
            Switch,
            "OpenCode",
            "Track OpenCode status and activity."
        ),
        agent_integration_field!(
            keep_awake,
            "keepAwake",
            Switch,
            "Keep computer awake",
            "Prevent idle system sleep while any detected agent is unfinished."
        ),
        {
            let mut field = agent_integration_field!(
                keep_awake_cooldown_minutes,
                "keepAwakeCooldownMinutes",
                Int { min: 0, max: 120, step: 1 },
                "Keep-awake cooldown",
                "How long to prevent idle system sleep after the last agent finishes."
            );
            field.meta.unit = Some("min");
            field.meta.hint = Some("0 minutes releases the keep-awake request as soon as all agents finish.");
            field
        },
        workspace_notification_field!(
            delivery,
            "delivery",
            Tiles(NOTIFICATION_DELIVERY_TILES),
            "Notification delivery",
            "Choose where newly published transient notifications appear."
        ),
        workspace_notification_field!(
            toast_position,
            "toastPosition",
            Positions(TOAST_POSITIONS),
            "Notification position",
            "Window anchor for in-app notification toasts."
        ),
        workspace_notification_field!(
            terminal_programs,
            "terminalPrograms",
            Switch,
            "Terminal program notifications",
            "Let programs in terminals, also remote ones, raise notifications (OSC 9 and OSC 777)."
        ),
        agent_activity_field!(
            working,
            "working",
            show_in_tabs,
            "showInTabs",
            "Working: tab activity",
            "Show the working marker in the agent tab."
        ),
        agent_activity_field!(
            working,
            "working",
            notification,
            "notification",
            "Working: notification",
            "Notify when an agent starts or resumes work."
        ),
        agent_activity_field!(
            working,
            "working",
            dock_badge,
            "dockBadge",
            "Working: Dock badge",
            "Count working agents in the Dock icon badge (macOS only)."
        ),
        agent_activity_field!(
            working,
            "working",
            sound,
            "sound",
            "Working: sound",
            "Play a sound when an agent starts or resumes work (macOS only)."
        ),
        agent_activity_field!(
            blocked,
            "blocked",
            show_in_tabs,
            "showInTabs",
            "Blocked: tab activity",
            "Show the blocked marker in the agent tab."
        ),
        agent_activity_field!(
            blocked,
            "blocked",
            notification,
            "notification",
            "Blocked: notification",
            "Notify when an agent waits for your input."
        ),
        agent_activity_field!(
            blocked,
            "blocked",
            dock_badge,
            "dockBadge",
            "Blocked: Dock badge",
            "Count blocked agents in the Dock icon badge (macOS only)."
        ),
        agent_activity_field!(
            blocked,
            "blocked",
            sound,
            "sound",
            "Blocked: sound",
            "Play a sound when an agent waits for your input (macOS only)."
        ),
        agent_activity_field!(
            error,
            "error",
            show_in_tabs,
            "showInTabs",
            "Error: tab activity",
            "Show the error marker in the agent tab."
        ),
        agent_activity_field!(
            error,
            "error",
            notification,
            "notification",
            "Error: notification",
            "Notify when an agent reports an error."
        ),
        agent_activity_field!(
            error,
            "error",
            dock_badge,
            "dockBadge",
            "Error: Dock badge",
            "Count agents in this state in the Dock icon badge (macOS only)."
        ),
        agent_activity_field!(
            error,
            "error",
            sound,
            "sound",
            "Error: sound",
            "Play a sound when an agent reports an error (macOS only)."
        ),
        agent_activity_field!(
            done,
            "done",
            show_in_tabs,
            "showInTabs",
            "Done: tab activity",
            "Show the done marker in the agent tab."
        ),
        agent_activity_field!(
            done,
            "done",
            notification,
            "notification",
            "Done: notification",
            "Notify when an agent finishes its work."
        ),
        agent_activity_field!(
            done,
            "done",
            dock_badge,
            "dockBadge",
            "Done: Dock badge",
            "Count done agents in the Dock icon badge (macOS only)."
        ),
        agent_activity_field!(
            done,
            "done",
            sound,
            "sound",
            "Done: sound",
            "Play a sound when an agent finishes its work (macOS only)."
        ),
        {
            let mut field = workspace_notification_field!(
                agent_alert_volume,
                "agentAlertVolume",
                Float { min_centi: 0, max_centi: 100, step_centi: 5 },
                "Alert sound volume",
                "Loudness of agent alert sounds (macOS only)."
            );
            field.meta.hint = Some("0 is silent, 1 is full volume.");
            field
        },
        field!(
            workspace.command_palette_search_mode,
            "commandPaletteSearchMode",
            Select(&[
                ("smart", "Smart"),
                ("contains", "Contains"),
                ("startsWith", "Starts with"),
                ("fuzzy", "Fuzzy")
            ]),
            "Search mode",
            "Smart ranks titles, aliases, and common phrasing. Contains, Starts with, and Fuzzy keep their strict matching behavior."
        ),
        field!(
            workspace.command_palette_personalize_search,
            "commandPalettePersonalizeSearch",
            Switch,
            "Personalize search from usage",
            "Use your local command choices to improve suggestions and break ties."
        ),
        field!(
            workspace.command_palette_show_recent,
            "commandPaletteShowRecent",
            Switch,
            "Show recent",
            "Show command suggestions when the search is empty."
        ),
        field!(
            workspace.command_palette_opacity,
            "commandPaletteOpacity",
            Int { min: 35, max: 100, step: 1 },
            "Card opacity",
            "Palette card opacity (%)."
        ),
        field!(
            workspace.command_palette_position,
            "commandPalettePosition",
            Segmented(&[
                ("top", "Top"),
                ("high", "High"),
                ("center", "Center")
            ]),
            "Position",
            "Where the palette opens vertically."
        ),
        field!(
            workspace.command_palette_size,
            "commandPaletteSize",
            Int { min: 50, max: 200, step: 10 },
            "Size",
            "Scale the whole palette (%), 100 = default."
        ),
        field!(
            workspace.command_palette_history_size,
            "commandPaletteHistorySize",
            Int { min: 0, max: 20, step: 1 },
            "Suggestion count",
            "Maximum number of suggestions shown when the search is empty."
        ),
        field!(
            workspace.command_palette_close_on_overlay_click,
            "commandPaletteCloseOnOverlayClick",
            Switch,
            "Close on click-away",
            "Dismiss the palette when clicking outside the card."
        ),
        field!(
            workspace.command_palette_wrap_around,
            "commandPaletteWrapAround",
            Switch,
            "Wrap around",
            "Arrow keys wrap from the last row to the first and back."
        ),
        field!(
            workspace.command_palette_group_sections,
            "commandPaletteGroupSections",
            Switch,
            "Group by category",
            "Show category headings; off shows one flat list."
        ),
        field!(
            workspace.show_nav_history_buttons,
            "showNavHistoryButtons",
            Switch,
            "Show navigation history buttons",
            "Show Back and Forward controls before the tab strip."
        ),
        field!(
            workspace.show_tab_bar_buttons,
            "showTabBarButtons",
            Switch,
            "Show tab bar buttons",
            "Show the Spaces and new-tab controls in the tab bar."
        ),
        field!(
            workspace.show_editor_tab_git_status,
            "showEditorTabGitStatus",
            Switch,
            "Show Git status in editor tabs",
            "Show a colored marker when an open editor file has Git changes."
        ),
        field!(
            workspace.show_editor_tab_diagnostics,
            "showEditorTabDiagnostics",
            Switch,
            "Show diagnostics in editor tabs",
            "Show an error or warning marker when an open editor file has diagnostics."
        ),
        field!(
            workspace.focus_follows_mouse,
            "focusFollowsMouse",
            Switch,
            "Focus follows mouse",
            "Focus a pane by pointing at it. Never while dragging, selecting, or while a menu, dialog or text field is open."
        ),
        field!(
            workspace.autobalance_splits,
            "autobalanceSplits",
            Switch,
            "Autobalance splits",
            "Even out pane sizes when a pane opens or closes. Dividers you moved stay in place."
        ),
        field!(
            workspace.show_key_sequence_hints,
            "showKeySequenceHints",
            Switch,
            "Show key sequence hints",
            "After the first key of a chord, list the keys that can follow."
        ),
        field!(
            workspace.confirm_quit_with_active_sessions,
            "confirmQuitWithActiveSessions",
            Switch,
            "Confirm quit with active sessions",
            "Block the first quit attempt while a terminal or SSH shell is still running."
        ),
    ]
}

use labonair_command_palette_core::{CommandSubmenu, SubmenuRegistry, SubmenuSnapshot};
use labonair_commands_core::CommandDescriptor;

fn register(registry: &mut SubmenuRegistry, snapshot: SubmenuSnapshot) {
    assert!(registry.register(snapshot).is_ok(), "unique test submenu");
}

pub(crate) fn static_submenus() -> SubmenuRegistry {
    let mut registry = SubmenuRegistry::default();
    let spaces = [labonair_workspace::command_provider::SpaceRow {
        id: 1,
        public_id: "space:1".into(),
        name: "Main".into(),
        loaded: true,
        active: true,
        tabs: 2,
        participants: 1,
        joinable: true,
    }];
    let hosts = [labonair_hosts::HostPickerRow {
        id: "host:1".into(),
        name: "Host".into(),
        subtitle: "user@host".into(),
        icon: None,
    }];
    let forward_hosts = [labonair_forwards::HostChoice {
        id: "host:1".into(),
        name: "Host".into(),
        subtitle: "user@host".into(),
    }];
    let forward = labonair_forwards::palette::ForwardRow {
        host_name: "Host".into(),
        info: labonair_ssh::ForwardInfo {
            spec: labonair_ssh::ForwardSpec {
                id: labonair_ssh::ForwardId("forward:1".into()),
                host_id: "host:1".into(),
                kind: labonair_ssh::ForwardKind::Local,
                name: None,
                listen_host: "127.0.0.1".into(),
                listen_port: 8080,
                target_host: "db".into(),
                target_port: 5432,
            },
            state: labonair_ssh::ForwardState::Active,
            lifetime: labonair_ssh::ForwardLifetime::Pinned,
            origin: labonair_ssh::ForwardOrigin::App,
            bound_port: None,
            connections: 0,
            bytes_in: 0,
            bytes_out: 0,
            saved: true,
        },
    };

    register(
        &mut registry,
        labonair_theme::command_provider::color_mode_submenu(
            labonair_theme::ThemePreference::System,
        ),
    );
    register(
        &mut registry,
        labonair_workspace::command_provider::tabs_submenu([(
            "tab:1".into(),
            "Terminal".into(),
            "Terminal".into(),
        )]),
    );
    register(
        &mut registry,
        labonair_workspace::command_provider::spaces_switch_submenu(&spaces),
    );
    register(
        &mut registry,
        labonair_workspace::command_provider::spaces_join_submenu(&spaces),
    );
    register(
        &mut registry,
        labonair_hosts::command_provider::host_submenu(
            "hosts",
            "Hosts",
            CommandSubmenu::Hosts,
            false,
            hosts.clone(),
        ),
    );
    register(
        &mut registry,
        labonair_hosts::command_provider::host_submenu(
            "sftp-hosts",
            "SFTP Hosts",
            CommandSubmenu::SftpHosts,
            true,
            hosts.clone(),
        ),
    );
    register(
        &mut registry,
        labonair_hosts::command_provider::host_submenu(
            "recent-hosts",
            "Recent Hosts",
            CommandSubmenu::RecentHosts,
            false,
            hosts,
        ),
    );
    register(
        &mut registry,
        labonair_forwards::forwards_hosts_submenu(&forward_hosts),
    );
    register(
        &mut registry,
        labonair_forwards::route_hosts_submenu(&forward_hosts),
    );
    register(
        &mut registry,
        labonair_forwards::via_targets_submenu(&forward_hosts),
    );
    register(
        &mut registry,
        labonair_forwards::palette::saved_forwards_submenu(std::slice::from_ref(&forward)),
    );
    register(
        &mut registry,
        labonair_forwards::palette::active_forwards_submenu(std::slice::from_ref(&forward)),
    );
    register(&mut registry, labonair_forwards::forwards_quick_submenu());
    register(&mut registry, labonair_forwards::via_jumps_submenu());
    register(
        &mut registry,
        labonair_snippets::command_provider::snippets_submenu([(
            "snippet:1".into(),
            "Hello".into(),
            "Terminal".into(),
        )]),
    );
    register(
        &mut registry,
        labonair_terminal::command_provider::terminals_submenu([
            (
                labonair_terminal::BackgroundSession {
                    id: 8,
                    pane_tag: None,
                    persist_key: "session:8".into(),
                    label: Some("Current".into()),
                    cwd: None,
                    title: None,
                    exited: false,
                    attached: true,
                    attached_count: 1,
                    foreground: None,
                    restored: false,
                },
                Some("tab:1".into()),
            ),
            (
                labonair_terminal::BackgroundSession {
                    id: 9,
                    pane_tag: None,
                    persist_key: "session:9".into(),
                    label: Some("Background".into()),
                    cwd: None,
                    title: None,
                    exited: false,
                    attached: false,
                    attached_count: 0,
                    foreground: None,
                    restored: false,
                },
                None,
            ),
        ]),
    );
    register(
        &mut registry,
        labonair_git::command_provider::branches_submenu([("main".into(), true, false)]),
    );
    register(
        &mut registry,
        labonair_editor::command_provider::outline_submenu([
            labonair_editor::command_provider::EditorSymbolPickerRow {
                tab_id: 1,
                target: labonair_commands_core::CommandTarget {
                    tab: Some("tab:1".into()),
                    ..Default::default()
                },
                file_label: "main.rs".into(),
                symbol: labonair_editor::DocumentSymbol {
                    name: "main".into(),
                    kind: labonair_editor::SymbolKind::Function,
                    line: 4,
                    range: labonair_editor::buffer::TextRange::new(0, 4),
                    name_range: labonair_editor::buffer::TextRange::new(0, 4),
                },
            },
        ]),
    );
    register(
        &mut registry,
        labonair_editor::command_provider::diagnostics_submenu([
            labonair_editor::command_provider::EditorDiagnosticPickerRow {
                tab_id: 1,
                target: labonair_commands_core::CommandTarget {
                    tab: Some("tab:1".into()),
                    ..Default::default()
                },
                file_label: "main.rs".into(),
                diagnostic: labonair_editor::language_services::Diagnostic {
                    range: labonair_editor::language_services::LspRange {
                        start: labonair_editor::language_services::LspPosition {
                            line: 4,
                            character: 0,
                        },
                        end: labonair_editor::language_services::LspPosition {
                            line: 4,
                            character: 1,
                        },
                    },
                    severity: labonair_editor::language_services::DiagnosticSeverity::Error,
                    message: "error".into(),
                    source: labonair_editor::language_services::LanguageServerId::new("test"),
                    code: None,
                },
            },
        ]),
    );
    let app_themes = labonair_theme::command_provider::app_theme_choices()
        .into_iter()
        .map(|(id, name)| (id, name, false));
    register(
        &mut registry,
        labonair_theme::command_provider::app_themes_submenu(app_themes),
    );
    let icon_themes = labonair_theme::command_provider::icon_theme_choices()
        .into_iter()
        .map(|(id, name)| (id, name, Some("built-in".into()), false));
    register(
        &mut registry,
        labonair_theme::command_provider::icon_themes_submenu(icon_themes),
    );
    register(
        &mut registry,
        labonair_workspace::command_provider::hidden_status_items_submenu([(
            "cwd".into(),
            "CWD Breadcrumb".into(),
        )]),
    );
    register(
        &mut registry,
        labonair_settings_ui::command_provider::choice_submenu(
            CommandSubmenu::UiDensity,
            "uiDensity",
            "UI Density",
            "default",
        ),
    );
    register(
        &mut registry,
        labonair_settings_ui::command_provider::choice_submenu(
            CommandSubmenu::TerminalCursorStyle,
            "terminalCursorStyle",
            "Cursor Style",
            "bar",
        ),
    );
    register(
        &mut registry,
        labonair_editor::command_provider::language_submenu(Some(
            labonair_editor::command_provider::EditorLanguagePicker {
                current: labonair_editor::Language::Rust,
                detected: labonair_editor::Language::Rust,
                server: Some(labonair_editor::command_provider::LanguageServerPickerRow {
                    name: "rust-analyzer".into(),
                    status: "Running".into(),
                    active: true,
                }),
            },
        )),
    );
    register(
        &mut registry,
        labonair_theme::command_provider::editor_themes_submenu(
            labonair_theme::EditorThemeId::ALL
                .into_iter()
                .map(|id| (id, false)),
        ),
    );
    registry
}

pub(crate) fn static_row_command_descriptors() -> Vec<CommandDescriptor> {
    labonair_workspace::command_descriptors()
        .into_iter()
        .chain(labonair_terminal::command_provider::command_descriptors())
        .chain(labonair_editor::command_provider::EditorCommandProvider.commands())
        .chain(labonair_settings_ui::command_provider::command_descriptors())
        .chain(labonair_editor_ui::settings_commands::command_descriptors())
        .chain(labonair_terminal::settings_commands::command_descriptors())
        .chain(labonair_theme::command_provider::command_descriptors())
        .chain(labonair_snippets::command_provider::command_descriptors())
        .chain(labonair_forwards::palette::execution_descriptors())
        .chain(labonair_hosts::command_provider::host_command_descriptors())
        .chain([
            labonair_hosts::command_provider::new_ssh_descriptor(),
            labonair_hosts::command_provider::new_sftp_descriptor(),
            labonair_git::command_provider::switch_branch_descriptor(),
        ])
        .collect()
}

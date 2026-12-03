// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-owned command metadata and composition adapters.
//!
//! The workspace capability contributes its discoverable commands and their
//! executable handlers without importing the palette UI or application shell.

use std::rc::Rc;

use gpui::{App, Entity, Window};
use labonair_command_palette_core::{
    CommandContext, CommandDescriptor, CommandError, CommandIcon, CommandId, CommandProvider,
    CommandSubmenu, PaletteAction, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};
use labonair_command_palette_runtime::CommandHandlerRegistry;
use labonair_forwards::{ForwardsIntent, ForwardsUiEvent};
use labonair_terminal::command_provider::TerminalCommandTarget;
use labonair_terminal::Scroll;

use crate::command_args;
use crate::command_ids;
use crate::context::WorkspaceTransition;
use crate::views::project_diff::DiffAction;
use crate::Workspace;
use labonair_editor_ui::PreviewImageAction;

/// Terminal font-size bounds, px (`None` delta resets to the default).
const TERMINAL_FONT_RANGE: (u32, u32) = (8, 48);
const TERMINAL_FONT_DEFAULT: u32 = 14;

fn step_terminal_font_size(delta: Option<i32>, cx: &mut App) {
    use labonair_settings::SettingsStore;
    if !cx.has_global::<SettingsStore>() {
        return;
    }
    let _ = cx.global_mut::<SettingsStore>().update_user_settings(|c| {
        let cur = c
            .terminal
            .terminal_font_size
            .unwrap_or(TERMINAL_FONT_DEFAULT);
        c.terminal.terminal_font_size = Some(match delta {
            Some(d) => cur
                .saturating_add_signed(d)
                .clamp(TERMINAL_FONT_RANGE.0, TERMINAL_FONT_RANGE.1),
            None => TERMINAL_FONT_DEFAULT,
        });
    });
}

/// Flip `general.sessionRestore`; read once at the next start.
fn toggle_session_restore(cx: &mut App) {
    use labonair_settings::SettingsStore;
    if !cx.has_global::<SettingsStore>() {
        return;
    }
    let _ = cx.global_mut::<SettingsStore>().update_user_settings(|c| {
        c.general.session_restore = Some(!c.general.session_restore.unwrap_or(true));
    });
}

/// Stable command metadata contributed by the workspace capability.
#[derive(Clone, Copy, Debug, Default)]
pub struct WorkspaceCommandProvider;

/// Host operation used to present or dismiss the workspace search overlay.
pub type SearchToggleHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Host operation used to present or dismiss the Editor-owned Open File modal.
pub type FileFinderToggleHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Register the executable search contribution owned by Workspace.
pub fn register_search_handler(registry: &mut CommandHandlerRegistry, toggle: SearchToggleHandler) {
    registry
        .register(CommandId::Find, move |window, cx| {
            toggle(window, cx);
        })
        .expect("workspace search handler must have a unique id");
}

/// Register the Editor-owned Open File contribution: `{path}` opens that file,
/// without it the modal composition boundary shows the file finder. Workspace
/// supplies the view/adapter; the shell supplies the ModalLayer host callback.
pub fn register_file_finder_handler(
    registry: &mut CommandHandlerRegistry,
    workspace: &Entity<Workspace>,
    toggle: FileFinderToggleHandler,
) {
    let workspace = workspace.clone();
    registry
        .register_typed(CommandId::OpenFile, move |args, call, window, cx| {
            if args.get("path").is_none() {
                if !call.target.is_empty() {
                    return Err(CommandError::unavailable("the file finder takes no target"));
                }
                toggle(window, cx);
                return Ok(serde_json::Value::Null);
            }
            let request = command_args::parse(CommandId::OpenFile, &args)?;
            workspace.update(cx, |workspace, cx| {
                workspace.run_request(request, call, window, cx)
            })
        })
        .expect("workspace file finder handler must have a unique id");
}

/// The Hosts-owned open commands (`{host}`) executed by the Workspace.
pub fn host_open_command(
    workspace: &Entity<Workspace>,
) -> labonair_hosts_ui::command_provider::HostCommandHandler {
    let workspace = workspace.clone();
    Rc::new(move |request, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_host_command(request, window, cx)
        })
    })
}

/// Register the keymap-management entry point owned by Workspace.
///
/// The keymap tab presents the full command catalog, so composition supplies
/// the descriptor snapshot; the [`KeymapManagementView`](labonair_keymap_ui::KeymapManagementView)
/// is created and cached by Workspace as a tab (mirrors `CommandId::OpenGitGraph`).
pub fn register_keymap_handler(
    registry: &mut CommandHandlerRegistry,
    workspace: &Entity<Workspace>,
    descriptors: Vec<CommandDescriptor>,
) {
    let workspace = workspace.clone();
    registry
        .register(CommandId::OpenKeymapJson, move |window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_keymap_tab(descriptors.clone(), window, cx);
            });
        })
        .expect("workspace keymap handler must have a unique id");
}

/// Register the host-management entry point owned by Workspace (opens the
/// Settings Hosts page through the shell).
pub fn register_hosts_handler(
    registry: &mut CommandHandlerRegistry,
    workspace: &Entity<Workspace>,
) {
    let workspace = workspace.clone();
    registry
        .register(CommandId::OpenHosts, move |_window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_hosts_settings(cx);
            });
        })
        .expect("workspace hosts handler must have a unique id");
}

/// Register the forwards commands that run directly (no picker step). The
/// forwards owner decides meaning; the workspace performs the request.
pub fn register_forwards_handlers(
    registry: &mut CommandHandlerRegistry,
    workspace: &Entity<Workspace>,
) {
    for (id, event) in [
        (CommandId::ForwardsStopAll, ForwardsUiEvent::StopAll),
        (
            CommandId::ForwardsManage,
            ForwardsUiEvent::Manage { host_id: None },
        ),
    ] {
        let workspace = workspace.clone();
        registry
            .register(id, move |_window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.handle_forwards_event(event.clone(), cx)
                });
            })
            .expect("forwards command handler must have a unique id");
    }
}

/// Register the forwards/jump-route palette actions. `labonair-forwards`
/// decodes them into typed intents; the workspace executes.
pub fn register_forwards_palette_handlers(
    registry: &mut labonair_command_palette_runtime::PaletteActionHandlerRegistry,
    workspace: &Entity<Workspace>,
) {
    let workspace = workspace.clone();
    registry
        .register(
            labonair_forwards::palette::PALETTE_OWNER,
            move |action, window, cx| {
                let Some(intent) = labonair_forwards::decode_action(action) else {
                    return false;
                };
                workspace.update(cx, |workspace, cx| match intent {
                    ForwardsIntent::Ui(event) => workspace.handle_forwards_event(event, cx),
                    ForwardsIntent::OpenSshVia { host_id, route } => workspace.open_host_request(
                        labonair_hosts::HostOpenRequest::ssh_via(host_id, route),
                        window,
                        cx,
                    ),
                });
                true
            },
        )
        .expect("forwards palette action handler must have a unique owner");
}

struct WorkspaceTerminalCommandTarget(Entity<Workspace>);

/// Surfaces that live in a pane: the `pane::*` commands are offered in all of
/// them (the key context `Pane` wraps every pane).
const PANE_CONTEXTS: &[CommandContext] = &[
    CommandContext::Terminal,
    CommandContext::SshTerminal,
    CommandContext::Editor,
    CommandContext::EditorVim,
    CommandContext::EditorHelix,
    CommandContext::Preview,
    CommandContext::Sftp,
];

impl TerminalCommandTarget for WorkspaceTerminalCommandTarget {
    fn clear_active_terminal(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.clear_active_terminal(cx));
    }

    fn copy_selection(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.terminal_copy_selection(cx));
    }

    fn paste(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.terminal_paste(cx));
    }

    fn scroll_to_top(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.terminal_scroll_to_top(cx));
    }

    fn scroll_to_bottom(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.terminal_scroll_to_bottom(cx));
    }

    fn reset(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.terminal_reset(cx));
    }

    fn scroll_page_up(&self, cx: &mut gpui::App) {
        self.0.update(cx, |workspace, cx| {
            workspace.terminal_scroll(Scroll::PageUp, cx)
        });
    }

    fn scroll_page_down(&self, cx: &mut gpui::App) {
        self.0.update(cx, |workspace, cx| {
            workspace.terminal_scroll(Scroll::PageDown, cx)
        });
    }

    fn scroll_line_up(&self, cx: &mut gpui::App) {
        self.0.update(cx, |workspace, cx| {
            workspace.terminal_scroll(Scroll::Delta(1), cx)
        });
    }

    fn scroll_line_down(&self, cx: &mut gpui::App) {
        self.0.update(cx, |workspace, cx| {
            workspace.terminal_scroll(Scroll::Delta(-1), cx)
        });
    }

    fn paste_text(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.terminal_paste_text(cx));
    }

    fn rename(&self, window: &mut gpui::Window, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.rename_active_tab(window, cx));
    }

    fn recover_background_sessions(&self, window: &mut gpui::Window, cx: &mut gpui::App) {
        self.0.update(cx, |workspace, cx| {
            workspace.recover_background_sessions(window, cx)
        });
    }

    fn quit_and_stop_all_sessions(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.quit_and_stop_all_sessions(cx));
    }

    fn restart_background_host(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.restart_host_command(cx));
    }

    fn kill_session(&self, window: &mut gpui::Window, cx: &mut gpui::App) {
        self.0.update(cx, |workspace, cx| {
            workspace.kill_active_hosted_session(window, cx)
        });
    }

    fn detach_session(&self, window: &mut gpui::Window, cx: &mut gpui::App) {
        self.0.update(cx, |workspace, cx| {
            workspace.detach_active_hosted_session(window, cx)
        });
    }

    fn take_resize_control(&self, cx: &mut gpui::App) {
        self.0.update(cx, |workspace, cx| {
            workspace.take_terminal_resize_control(cx)
        });
    }

    fn reconnect_to_host(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.reconnect_terminal_to_host(cx));
    }

    fn show_host_status(&self, cx: &mut gpui::App) {
        self.0
            .update(cx, |workspace, cx| workspace.show_host_status(cx));
    }

    fn remove_exited_background_sessions(&self, cx: &mut gpui::App) {
        self.0.update(cx, |workspace, cx| {
            workspace.remove_exited_background_sessions(cx)
        });
    }
}

/// Adapt Workspace's active-pane operation to the terminal command contract.
pub fn terminal_command_target(workspace: &Entity<Workspace>) -> Rc<dyn TerminalCommandTarget> {
    Rc::new(WorkspaceTerminalCommandTarget(workspace.clone()))
}

/// Register executable handlers for commands owned by Workspace.
///
/// The callbacks capture only the Workspace entity and therefore remain
/// usable by any composition root. The shell supplies the active window and
/// application context when dispatching; it does not define these behaviors.
pub fn register_handlers(registry: &mut CommandHandlerRegistry, workspace: &Entity<Workspace>) {
    macro_rules! register {
        ($id:expr, $handler:expr) => {
            registry
                .register($id, $handler)
                .expect("workspace command handler must have a unique id");
        };
    }

    let workspace_handle = workspace.clone();
    command_args::register_argument_handlers(
        registry,
        Rc::new(move |request, call, window, cx| {
            workspace_handle.update(cx, |workspace, cx| {
                workspace.run_request(request, call, window, cx)
            })
        }),
    );

    let workspace_handle = workspace.clone();
    register!(command_ids::SPACE_NEW, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.create_space_standalone(cx);
        });
    });
    let workspace_handle = workspace.clone();
    register!(command_ids::SPACE_RENAME, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.rename_active_space(window, cx)
        });
    });
    let workspace_handle = workspace.clone();
    register!(command_ids::SPACE_CLOSE, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            let active = workspace.spaces.read(cx).active_id();
            workspace.close_space(active, window, cx)
        });
    });
    let workspace_handle = workspace.clone();
    register!(command_ids::SESSION_SAVE_NOW, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.save_session_now(cx));
    });
    register!(command_ids::TOGGLE_SESSION_RESTORE, |_window, cx| {
        toggle_session_restore(cx)
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::NewEditorTab, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.new_editor_tab(window, cx));
    });

    for (command, action) in [
        (CommandId::PreviewImageZoomIn, PreviewImageAction::ZoomIn),
        (CommandId::PreviewImageZoomOut, PreviewImageAction::ZoomOut),
        (
            CommandId::PreviewImageResetZoom,
            PreviewImageAction::ResetZoom,
        ),
        (
            CommandId::PreviewImageZoomToActualSize,
            PreviewImageAction::ZoomToActualSize,
        ),
        (
            CommandId::PreviewImageZoomToFit,
            PreviewImageAction::ZoomToFit,
        ),
    ] {
        let workspace_handle = workspace.clone();
        registry
            .register(command, move |window, cx| {
                workspace_handle.update(cx, |workspace, cx| {
                    workspace.apply_active_preview_image_action(action, window, cx);
                });
            })
            .expect("workspace image-viewer command handler must have a unique id");
    }

    let workspace_handle = workspace.clone();
    register!(CommandId::Save, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.save_active(cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::CloseTab, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.close_active(window, cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::DuplicateTab, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.duplicate_active_tab(window, cx)
        });
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::CloseOtherTabs, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.close_other_tabs(window, cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::NextTab, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.cycle(true, window, cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::PrevTab, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.cycle(false, window, cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::FocusNextPane, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.focus_next_pane(window, cx));
    });

    for (id, dir) in [
        (CommandId::FocusPaneLeft, crate::pane::SplitDirection::Left),
        (
            CommandId::FocusPaneRight,
            crate::pane::SplitDirection::Right,
        ),
        (CommandId::FocusPaneUp, crate::pane::SplitDirection::Up),
        (CommandId::FocusPaneDown, crate::pane::SplitDirection::Down),
    ] {
        let workspace_handle = workspace.clone();
        register!(id, move |window, cx| {
            workspace_handle.update(cx, |workspace, cx| {
                workspace.focus_pane_dir(dir, window, cx)
            });
        });
    }
    for (id, dir) in [
        (CommandId::MovePaneLeft, crate::pane::SplitDirection::Left),
        (CommandId::MovePaneRight, crate::pane::SplitDirection::Right),
        (CommandId::MovePaneUp, crate::pane::SplitDirection::Up),
        (CommandId::MovePaneDown, crate::pane::SplitDirection::Down),
    ] {
        let workspace_handle = workspace.clone();
        register!(id, move |window, cx| {
            workspace_handle.update(cx, |workspace, cx| workspace.move_pane_dir(dir, window, cx));
        });
    }
    let workspace_handle = workspace.clone();
    register!(CommandId::MovePaneToNewTab, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.move_focused_pane_to_new_tab(window, cx)
        });
    });
    let workspace_handle = workspace.clone();
    register!(CommandId::CloseOtherPanes, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.close_other_panes_of_active(window, cx)
        });
    });
    let workspace_handle = workspace.clone();
    register!(CommandId::FocusPrevPane, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.focus_pane_cycle(false, window, cx)
        });
    });
    let workspace_handle = workspace.clone();
    register!(CommandId::TogglePaneZoom, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.toggle_zoom(window, cx));
    });

    for (id, index) in [
        (CommandId::SelectTab1, 0),
        (CommandId::SelectTab2, 1),
        (CommandId::SelectTab3, 2),
        (CommandId::SelectTab4, 3),
        (CommandId::SelectTab5, 4),
        (CommandId::SelectTab6, 5),
        (CommandId::SelectTab7, 6),
        (CommandId::SelectTab8, 7),
        (CommandId::SelectTab9, 8),
    ] {
        let workspace_handle = workspace.clone();
        register!(id, move |window, cx| {
            workspace_handle.update(cx, |workspace, cx| {
                workspace.select_tab_by_index(index, window, cx)
            });
        });
    }

    let workspace_handle = workspace.clone();
    register!(CommandId::RestartTerminalShell, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.restart_terminal_shell(window, cx)
        });
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::ResetPaneSizes, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.reset_pane_sizes(cx));
    });

    // Terminal font size: write through user settings; the theme layer applies it.
    for (id, delta) in [
        (CommandId::TerminalFontIncrease, Some(1)),
        (CommandId::TerminalFontDecrease, Some(-1)),
        (CommandId::TerminalFontReset, None),
    ] {
        register!(id, move |_window, cx| step_terminal_font_size(delta, cx));
    }

    let workspace_handle = workspace.clone();
    register!(CommandId::ClosePane, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.close_pane(window, cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::ReturnToStandalone, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.apply_transition(WorkspaceTransition::ReturnToStandalone, cx);
        });
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::OpenProjectSettings, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.open_or_create_project_settings(window, cx);
        });
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::OpenSettingsJson, move |window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.open_or_create_user_settings_json(window, cx);
        });
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::ToggleSidebar, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            let position = workspace.primary_dock();
            workspace.dock_mut(position).toggle_open();
            workspace.persist_docks(cx);
            cx.notify();
        });
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::OpenSnippetsPanel, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.open_panel("snippets", cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::FocusSourceControl, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            workspace.open_panel("source-control", cx)
        });
    });

    for (command, source) in [
        (
            CommandId::GitViewUncommittedChanges,
            labonair_panel::DiffSource::WorkingTree,
        ),
        (
            CommandId::GitViewUnstagedChanges,
            labonair_panel::DiffSource::Unstaged,
        ),
        (
            CommandId::GitViewStagedChanges,
            labonair_panel::DiffSource::Staged,
        ),
    ] {
        let workspace_handle = workspace.clone();
        register!(command, move |_window, cx| {
            workspace_handle.update(cx, |workspace, cx| {
                workspace.open_diff_source(source.clone(), cx)
            });
        });
    }

    let workspace_handle = workspace.clone();
    register!(CommandId::EditorSelectForCompare, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.select_for_diff_compare(cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::EditorCompareWithSelected, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.compare_with_selected_file(cx));
    });

    let workspace_handle = workspace.clone();
    register!(
        CommandId::EditorDiffClipboardWithSelection,
        move |_window, cx| {
            workspace_handle.update(cx, |workspace, cx| {
                workspace.diff_clipboard_with_selection(cx)
            });
        }
    );

    let workspace_handle = workspace.clone();
    register!(CommandId::GitDiff, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.open_default_diff(cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::GitToggleDiffBase, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.toggle_diff_base(cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::GitDiffBranch, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.open_diff_since_default(cx));
    });

    let workspace_handle = workspace.clone();
    register!(CommandId::GitOpenFileDiff, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.open_active_file_diff(cx));
    });

    for (command, action) in [
        (CommandId::EditorGoToHunk, DiffAction::GoToHunk),
        (
            CommandId::EditorGoToPreviousHunk,
            DiffAction::GoToPreviousHunk,
        ),
        (CommandId::GitToggleStaged, DiffAction::ToggleStaged),
        (CommandId::GitStageAndNext, DiffAction::StageAndNext),
        (CommandId::GitUnstageAndNext, DiffAction::UnstageAndNext),
        (CommandId::GitStageAll, DiffAction::StageAll),
        (CommandId::GitUnstageAll, DiffAction::UnstageAll),
        (CommandId::EditorToggleSplitDiff, DiffAction::ToggleSplit),
        (CommandId::GitUndoRestore, DiffAction::UndoRestore),
        (CommandId::GitCopySelection, DiffAction::CopySelection),
        (CommandId::GitRestoreAndNext, DiffAction::RestoreAndNext),
    ] {
        let workspace_handle = workspace.clone();
        register!(command, move |_window, cx| {
            workspace_handle.update(cx, |workspace, cx| {
                workspace.perform_project_diff_action(action, cx)
            });
        });
    }

    let workspace_handle = workspace.clone();
    register!(CommandId::OpenGitGraph, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| workspace.open_git_graph_tab(cx));
    });

    #[cfg(debug_assertions)]
    let workspace_handle = workspace.clone();
    #[cfg(debug_assertions)]
    register!(CommandId::DebugCyclePanelDock, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            let position = workspace.primary_dock();
            let Some(name) = workspace.dock(position).active_name().map(str::to_owned) else {
                return;
            };
            if workspace.move_panel(&name, position.next(), cx) {
                workspace.persist_docks(cx);
            }
        });
    });

    #[cfg(debug_assertions)]
    let workspace_handle = workspace.clone();
    #[cfg(debug_assertions)]
    register!(CommandId::DebugToggleDockZoom, move |_window, cx| {
        workspace_handle.update(cx, |workspace, cx| {
            let position = workspace.primary_dock();
            let zoomed = workspace.dock(position).is_zoomed();
            workspace.dock_mut(position).set_zoomed(!zoomed);
            workspace.persist_docks(cx);
            cx.notify();
        });
    });
}

/// Register the executable Editor contribution at the Workspace composition
/// boundary. The Editor owns command meaning and metadata; Workspace only
/// resolves the active tab and forwards the typed command to its view.
pub fn register_editor_handlers(
    registry: &mut CommandHandlerRegistry,
    workspace: &Entity<Workspace>,
) {
    macro_rules! register {
        ($id:expr) => {
            let workspace = workspace.clone();
            registry
                .register($id, move |_window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.dispatch_active_editor_command($id, cx);
                    });
                })
                .expect("editor command handler must have a unique id");
        };
    }

    for id in labonair_editor::command_provider::EXECUTABLE_EDITOR_COMMAND_IDS {
        register!(*id);
    }
}

/// Palette action owner name of the workspace capability.
pub const PALETTE_OWNER: &str = "workspace";

/// Row actions the workspace owns itself (tab and status-bar placement).
#[derive(Clone, Debug, PartialEq, Eq)]
enum WorkspacePaletteAction {
    SwitchTab(u64),
    ShowStatusItem(String),
    SwitchSpace(u64),
    JoinSpace(u64),
}

impl WorkspacePaletteAction {
    fn into_submenu(self) -> SubmenuAction {
        SubmenuAction::Owner(match self {
            Self::SwitchTab(id) => {
                PaletteAction::new(PALETTE_OWNER, "switch-tab").with_arg(id.to_string())
            }
            Self::ShowStatusItem(id) => {
                PaletteAction::new(PALETTE_OWNER, "show-status-item").with_arg(id)
            }
            Self::SwitchSpace(id) => {
                PaletteAction::new(PALETTE_OWNER, "switch-space").with_arg(id.to_string())
            }
            Self::JoinSpace(id) => {
                PaletteAction::new(PALETTE_OWNER, "join-space").with_arg(id.to_string())
            }
        })
    }

    fn decode(action: &PaletteAction) -> Option<Self> {
        match action.kind() {
            "switch-tab" => Some(Self::SwitchTab(action.arg(0)?.parse().ok()?)),
            "show-status-item" => Some(Self::ShowStatusItem(action.arg(0)?.to_string())),
            "switch-space" => Some(Self::SwitchSpace(action.arg(0)?.parse().ok()?)),
            "join-space" => Some(Self::JoinSpace(action.arg(0)?.parse().ok()?)),
            _ => None,
        }
    }
}

/// Register the dynamic palette actions the Workspace executes. The palette
/// only emits opaque values; each producing crate (`workspace`, `terminal`,
/// `editor`) owns its action vocabulary and the Workspace — which owns tabs,
/// editors and the background-host handle — performs it.
pub fn register_palette_action_handlers(
    registry: &mut labonair_command_palette_runtime::PaletteActionHandlerRegistry,
    workspace: &Entity<Workspace>,
) {
    use labonair_editor::command_provider::EditorPaletteAction;
    use labonair_terminal::command_provider::TerminalPaletteAction;

    let handle = workspace.clone();
    registry
        .register(PALETTE_OWNER, move |action, window, cx| {
            let Some(action) = WorkspacePaletteAction::decode(action) else {
                return false;
            };
            handle.update(cx, |workspace, cx| match action {
                WorkspacePaletteAction::SwitchTab(id) => workspace.reveal_tab(id, window, cx),
                WorkspacePaletteAction::ShowStatusItem(id) => {
                    workspace.show_status_bar_item(&id, cx)
                }
                WorkspacePaletteAction::SwitchSpace(id) => workspace.switch_space(id, cx),
                WorkspacePaletteAction::JoinSpace(id) => workspace.join_space(id, cx),
            });
            true
        })
        .expect("workspace palette action handler must have a unique owner");

    let handle = workspace.clone();
    registry
        .register(
            labonair_terminal::command_provider::PALETTE_OWNER,
            move |action, window, cx| {
                let Some(action) = TerminalPaletteAction::decode(action) else {
                    return false;
                };
                handle.update(cx, |workspace, cx| match action {
                    TerminalPaletteAction::RevealTab(id) => workspace.reveal_tab(id, window, cx),
                    TerminalPaletteAction::OpenBackground(id) => {
                        workspace.open_background_terminal(id, window, cx)
                    }
                    TerminalPaletteAction::KillBackground(id) => {
                        workspace.kill_background_terminal(id, window, cx)
                    }
                });
                true
            },
        )
        .expect("terminal palette action handler must have a unique owner");

    let handle = workspace.clone();
    registry
        .register(
            labonair_editor::command_provider::PALETTE_OWNER,
            move |action, window, cx| {
                let Some(action) = EditorPaletteAction::decode(action) else {
                    return false;
                };
                handle.update(cx, |workspace, cx| match action {
                    EditorPaletteAction::SetLanguage(id) => {
                        workspace.set_active_editor_language(&id, cx)
                    }
                    EditorPaletteAction::GoToLine { tab_id, line } => {
                        workspace.goto_editor_line(tab_id, line, window, cx)
                    }
                });
                true
            },
        )
        .expect("editor palette action handler must have a unique owner");
}

/// Build the workspace-owned open-tab snapshot without exposing workspace
/// entities to the palette UI.
pub fn tabs_submenu(rows: impl IntoIterator<Item = (u64, String, String)>) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new("tabs", "Open Tabs", CommandSubmenu::Tabs)
            .with_icon(CommandIcon::Terminal)
            .with_placeholder("Search open tabs\u{2026}")
            .with_empty_hint("No tabs open")
            .with_count_label("open"),
        items: rows
            .into_iter()
            .map(|(id, title, kind)| {
                SubmenuItem::new(
                    id.to_string(),
                    title,
                    WorkspacePaletteAction::SwitchTab(id).into_submenu(),
                )
                .with_subtitle(kind)
            })
            .collect(),
    }
}

/// One Space of the Spaces pickers, built by `Workspace::space_rows`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceRow {
    pub id: u64,
    pub name: String,
    pub loaded: bool,
    pub active: bool,
    pub tabs: usize,
    /// Windows currently in the Space.
    pub participants: u32,
    /// Offered by `Space: Join` (unjoined, or taken over by another window).
    pub joinable: bool,
}

/// `3 tabs · 2 open` (+ `not joined`): the occupancy of a Space (U-05).
fn space_subtitle(row: &SpaceRow) -> String {
    let tabs = if row.tabs == 1 {
        "1 tab".to_string()
    } else {
        format!("{} tabs", row.tabs)
    };
    let mut parts = vec![tabs];
    if row.participants > 0 {
        parts.push(format!("{} open", row.participants));
    }
    if !row.loaded {
        parts.push("not joined".to_string());
    }
    parts.join(" \u{b7} ")
}

fn space_items(
    rows: &[SpaceRow],
    keep: impl Fn(&SpaceRow) -> bool,
    action: fn(u64) -> WorkspacePaletteAction,
) -> Vec<SubmenuItem> {
    rows.iter()
        .filter(|row| keep(row))
        .map(|row| {
            SubmenuItem::new(
                row.id.to_string(),
                row.name.clone(),
                action(row.id).into_submenu(),
            )
            .with_subtitle(space_subtitle(row))
            .active(row.active)
        })
        .collect()
}

/// `Space: Switch…`: every Space, the current one marked.
pub fn spaces_switch_submenu(rows: &[SpaceRow]) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "spaces-switch",
            "Spaces",
            command_ids::SPACES_SWITCH_PAGE,
        )
        .with_icon(CommandIcon::Folder)
        .with_placeholder("Search spaces\u{2026}")
        .with_empty_hint("No spaces")
        .with_count_label("spaces"),
        items: space_items(rows, |_| true, WorkspacePaletteAction::SwitchSpace),
    }
}

/// `Space: Join…`: Spaces this window has not joined (or lost to another
/// window); joining takes the explicit join path.
pub fn spaces_join_submenu(rows: &[SpaceRow]) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "spaces-join",
            "Join Space",
            command_ids::SPACES_JOIN_PAGE,
        )
        .with_icon(CommandIcon::Folder)
        .with_placeholder("Search spaces to join\u{2026}")
        .with_empty_hint("No spaces to join"),
        items: space_items(rows, |row| row.joinable, WorkspacePaletteAction::JoinSpace),
    }
}

pub fn hidden_status_items_submenu(
    rows: impl IntoIterator<Item = (String, String)>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "status-bar-hidden",
            "Hidden Status Bar Items",
            CommandSubmenu::StatusBarHidden,
        )
        .with_icon(CommandIcon::Eye)
        .with_placeholder("Search hidden items\u{2026}")
        .with_empty_hint("No hidden status-bar items"),
        items: rows
            .into_iter()
            .map(|(id, title)| {
                SubmenuItem::new(
                    id.clone(),
                    title,
                    WorkspacePaletteAction::ShowStatusItem(id).into_submenu(),
                )
            })
            .collect(),
    }
}

/// User-facing labels for the workspace status-bar registry.
pub fn status_item_label(id: &str) -> &'static str {
    match id {
        "dock-buttons-left" => "Left Dock Buttons",
        "dock-buttons-right" => "Right Dock Buttons",
        "dock-buttons-bottom" => "Bottom Dock Buttons",
        "notifications" => "Notifications",
        "cwd" => "CWD Breadcrumb",
        "cursor-position" => "Cursor Position",
        "editor-status" => "Editor Status",
        "preview-url" => "Preview URL",
        "updater" => "Updater",
        "transfers" => "Transfers",
        "agent-access" => "Agent Access",
        _ => "Status Bar Item",
    }
}

impl CommandProvider for WorkspaceCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        let mut commands = vec![
            CommandDescriptor::new(CommandId::OpenProject, "Open Project…", "Workspace")
                .with_icon(CommandIcon::Folder),
            CommandDescriptor::new(
                CommandId::ReturnToStandalone,
                "Return to Standalone",
                "Workspace",
            )
            .with_icon(CommandIcon::Folder),
            CommandDescriptor::new(CommandId::NewTerminalTab, "New Terminal Tab", "Layout")
                .with_default_binding("cmd-t", None)
                .with_icon(CommandIcon::Terminal),
            CommandDescriptor::new(CommandId::NewEditorTab, "New Editor Tab", "Layout")
                .with_default_binding("cmd-e", None)
                .with_icon(CommandIcon::File),
            CommandDescriptor::new(
                CommandId::GitViewUncommittedChanges,
                "Git: View Uncommitted Changes",
                "Source Control",
            )
            .with_icon(CommandIcon::GitBranch),
            CommandDescriptor::new(
                CommandId::GitViewUnstagedChanges,
                "Git: View Unstaged Changes",
                "Source Control",
            )
            .with_icon(CommandIcon::GitBranch),
            CommandDescriptor::new(
                CommandId::GitViewStagedChanges,
                "Git: View Staged Changes",
                "Source Control",
            )
            .with_icon(CommandIcon::GitBranch),
            CommandDescriptor::new(
                CommandId::EditorSelectForCompare,
                "Editor: Select File for Compare",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                CommandId::EditorCompareWithSelected,
                "Editor: Compare File with Selected",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                CommandId::EditorDiffClipboardWithSelection,
                "Editor: Compare Clipboard with Selection",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(CommandId::GitDiff, "Git: Diff", "Source Control")
                .with_icon(CommandIcon::GitBranch),
            CommandDescriptor::new(
                CommandId::GitToggleDiffBase,
                "Git: Toggle Diff Base",
                "Source Control",
            )
            .with_icon(CommandIcon::GitBranch),
            CommandDescriptor::new(
                CommandId::GitDiffBranch,
                "Git: Changes Since Default Branch",
                "Source Control",
            )
            .with_icon(CommandIcon::GitBranch),
            CommandDescriptor::new(
                CommandId::GitOpenFileDiff,
                "Git: Open File Diff",
                "Source Control",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_icon(CommandIcon::GitBranch),
            CommandDescriptor::new(CommandId::EditorGoToHunk, "Diff: Go to Next Hunk", "Diff")
                .with_contexts(&[CommandContext::Diff])
                .with_default_binding("cmd-f8", Some(CommandContext::Diff)),
            CommandDescriptor::new(
                CommandId::EditorGoToPreviousHunk,
                "Diff: Go to Previous Hunk",
                "Diff",
            )
            .with_contexts(&[CommandContext::Diff])
            .with_default_binding("cmd-shift-f8", Some(CommandContext::Diff)),
            CommandDescriptor::new(
                CommandId::GitToggleStaged,
                "Diff: Toggle Hunk Staged",
                "Diff",
            )
            .with_contexts(&[CommandContext::Diff])
            .with_default_binding("cmd-alt-y", Some(CommandContext::Diff)),
            CommandDescriptor::new(
                CommandId::GitStageAndNext,
                "Diff: Stage Hunk and Go to Next",
                "Diff",
            )
            .with_contexts(&[CommandContext::Diff])
            .with_default_binding("cmd-y", Some(CommandContext::Diff)),
            CommandDescriptor::new(
                CommandId::GitUnstageAndNext,
                "Diff: Unstage Hunk and Go to Next",
                "Diff",
            )
            .with_contexts(&[CommandContext::Diff]),
            CommandDescriptor::new(CommandId::GitStageAll, "Diff: Stage All", "Diff")
                .with_contexts(&[CommandContext::Diff])
                .with_default_binding("cmd-ctrl-y", Some(CommandContext::Diff)),
            CommandDescriptor::new(CommandId::GitUnstageAll, "Diff: Unstage All", "Diff")
                .with_contexts(&[CommandContext::Diff])
                .with_default_binding("cmd-ctrl-shift-y", Some(CommandContext::Diff)),
            CommandDescriptor::new(
                CommandId::GitRestoreAndNext,
                "Diff: Restore Hunk and Go to Next",
                "Diff",
            )
            .with_contexts(&[CommandContext::Diff])
            .with_default_binding("cmd-alt-z", Some(CommandContext::Diff)),
            CommandDescriptor::new(
                CommandId::GitCopySelection,
                "Diff: Copy Selected Lines",
                "Diff",
            )
            .with_contexts(&[CommandContext::Diff])
            .with_default_binding("cmd-c", Some(CommandContext::Diff)),
            CommandDescriptor::new(CommandId::GitUndoRestore, "Diff: Undo Restore Hunk", "Diff")
                .with_contexts(&[CommandContext::Diff])
                .with_default_binding("cmd-z", Some(CommandContext::Diff)),
            CommandDescriptor::new(
                CommandId::EditorToggleSplitDiff,
                "Diff: Toggle Split View",
                "Diff",
            )
            .with_contexts(&[CommandContext::Diff]),
            CommandDescriptor::new(
                CommandId::PreviewImageZoomIn,
                "Image Viewer: Zoom In",
                "Image Viewer",
            )
            .with_contexts(&[CommandContext::Preview])
            .with_default_binding("cmd-=", Some(CommandContext::Preview))
            .with_default_binding("cmd-+", Some(CommandContext::Preview)),
            CommandDescriptor::new(
                CommandId::PreviewImageZoomOut,
                "Image Viewer: Zoom Out",
                "Image Viewer",
            )
            .with_contexts(&[CommandContext::Preview])
            .with_default_binding("cmd--", Some(CommandContext::Preview)),
            CommandDescriptor::new(
                CommandId::PreviewImageResetZoom,
                "Image Viewer: Reset Zoom",
                "Image Viewer",
            )
            .with_contexts(&[CommandContext::Preview])
            .with_default_binding("cmd-0", Some(CommandContext::Preview)),
            CommandDescriptor::new(
                CommandId::PreviewImageZoomToActualSize,
                "Image Viewer: Actual Size",
                "Image Viewer",
            )
            .with_contexts(&[CommandContext::Preview])
            .with_default_binding("cmd-1", Some(CommandContext::Preview)),
            CommandDescriptor::new(
                CommandId::PreviewImageZoomToFit,
                "Image Viewer: Fit to Window",
                "Image Viewer",
            )
            .with_contexts(&[CommandContext::Preview])
            .with_default_binding("cmd-shift-0", Some(CommandContext::Preview)),
            CommandDescriptor::new(CommandId::Save, "Save", "Tab Actions")
                .with_icon(CommandIcon::Edit),
            CommandDescriptor::new(CommandId::CloseTab, "Close Current Tab", "Tab Actions")
                .with_default_binding("cmd-w", None)
                .with_icon(CommandIcon::Close),
            CommandDescriptor::new(CommandId::DuplicateTab, "Duplicate Tab", "Layout")
                .with_icon(CommandIcon::Copy),
            CommandDescriptor::new(CommandId::CloseOtherTabs, "Close Other Tabs", "Layout")
                .with_icon(CommandIcon::Close),
            CommandDescriptor::new(CommandId::NextTab, "Next Tab", "Tab Actions")
                .with_default_binding("ctrl-tab", None)
                .with_default_binding("cmd-shift-]", None)
                .with_icon(CommandIcon::ChevronRight),
            CommandDescriptor::new(CommandId::PrevTab, "Previous Tab", "Tab Actions")
                .with_default_binding("ctrl-shift-tab", None)
                .with_default_binding("cmd-shift-[", None)
                .with_icon(CommandIcon::ChevronRight),
            CommandDescriptor::new(CommandId::FocusNextPane, "Focus Next Pane", "Layout")
                .with_default_binding("cmd-]", None)
                .with_icon(CommandIcon::ChevronRight),
            CommandDescriptor::new(CommandId::FocusPrevPane, "Focus Previous Pane", "Layout")
                .with_default_binding("cmd-[", None)
                .with_icon(CommandIcon::ChevronRight),
            CommandDescriptor::new(CommandId::SwitchTab, "Switch Tab…", "Layout")
                .with_icon(CommandIcon::Terminal)
                .with_submenu(CommandSubmenu::Tabs),
            CommandDescriptor::new(CommandId::ToggleSidebar, "Toggle Sidebar", "View")
                .with_default_binding("cmd-b", None)
                .with_icon(CommandIcon::PanelLeft),
            CommandDescriptor::new(
                CommandId::ShowStatusBarItem,
                "Statusbar: Show Hidden Item…",
                "View",
            )
            .with_icon(CommandIcon::Eye)
            .with_submenu(CommandSubmenu::StatusBarHidden),
        ];

        // Dock debug shortcuts exist only in debug builds (ADR 0029).
        #[cfg(debug_assertions)]
        commands.extend([
            CommandDescriptor::new(
                CommandId::DebugCyclePanelDock,
                "Debug: Cycle Panel Dock",
                "Application",
            )
            .with_default_binding("cmd-alt-shift-m", None)
            .with_icon(CommandIcon::PanelLeft),
            CommandDescriptor::new(
                CommandId::DebugToggleDockZoom,
                "Debug: Toggle Dock Zoom",
                "Application",
            )
            .with_default_binding("cmd-alt-shift-z", None)
            .with_icon(CommandIcon::Square),
        ]);

        for (id, index) in [
            (CommandId::SelectTab1, 1),
            (CommandId::SelectTab2, 2),
            (CommandId::SelectTab3, 3),
            (CommandId::SelectTab4, 4),
            (CommandId::SelectTab5, 5),
            (CommandId::SelectTab6, 6),
            (CommandId::SelectTab7, 7),
            (CommandId::SelectTab8, 8),
            (CommandId::SelectTab9, 9),
        ] {
            commands.push(
                CommandDescriptor::new(id, format!("Select Tab {index}"), "Tab Actions")
                    .with_default_binding(format!("cmd-{index}"), None)
                    .with_icon(CommandIcon::Terminal),
            );
        }

        commands.extend([
            CommandDescriptor::new(CommandId::SplitLeft, "Split Pane Left", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-k left", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::SplitRight, "Split Pane Right", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-\\", Some(CommandContext::Pane))
                .with_default_binding("cmd-d", Some(CommandContext::Terminal))
                .with_icon(CommandIcon::SplitRight),
            CommandDescriptor::new(CommandId::SplitUp, "Split Pane Up", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-k up", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::SplitDown, "Split Pane Down", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-shift-\\", Some(CommandContext::Pane))
                .with_default_binding("cmd-shift-d", Some(CommandContext::Terminal))
                .with_icon(CommandIcon::SplitDown),
            CommandDescriptor::new(CommandId::ResetPaneSizes, "Reset Pane Sizes", "Layout")
                .with_contexts(PANE_CONTEXTS),
            CommandDescriptor::new(CommandId::ResizePaneLeft, "Move Divider Left", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-ctrl-left", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::ResizePaneRight, "Move Divider Right", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-ctrl-right", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::ResizePaneUp, "Move Divider Up", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-ctrl-up", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::ResizePaneDown, "Move Divider Down", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-ctrl-down", Some(CommandContext::Pane)),
            CommandDescriptor::new(
                CommandId::TerminalFontIncrease,
                "Increase Terminal Font Size",
                "Terminal",
            )
            .with_contexts(&[CommandContext::Terminal, CommandContext::SshTerminal])
            .with_default_binding("cmd-=", Some(CommandContext::Terminal))
            .with_default_binding("cmd-+", Some(CommandContext::Terminal))
            .with_default_binding("cmd-=", Some(CommandContext::SshTerminal))
            .with_default_binding("cmd-+", Some(CommandContext::SshTerminal)),
            CommandDescriptor::new(
                CommandId::TerminalFontDecrease,
                "Decrease Terminal Font Size",
                "Terminal",
            )
            .with_contexts(&[CommandContext::Terminal, CommandContext::SshTerminal])
            .with_default_binding("cmd--", Some(CommandContext::Terminal))
            .with_default_binding("cmd--", Some(CommandContext::SshTerminal)),
            CommandDescriptor::new(
                CommandId::TerminalFontReset,
                "Reset Terminal Font Size",
                "Terminal",
            )
            .with_contexts(&[CommandContext::Terminal, CommandContext::SshTerminal])
            .with_default_binding("cmd-0", Some(CommandContext::Terminal))
            .with_default_binding("cmd-0", Some(CommandContext::SshTerminal)),
            CommandDescriptor::new(CommandId::ClosePane, "Close Active Pane", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-shift-w", Some(CommandContext::Pane))
                .with_icon(CommandIcon::Close),
            CommandDescriptor::new(CommandId::FocusPaneLeft, "Focus Pane Left", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-alt-left", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::FocusPaneRight, "Focus Pane Right", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-alt-right", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::FocusPaneUp, "Focus Pane Up", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-alt-up", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::FocusPaneDown, "Focus Pane Down", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-alt-down", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::TogglePaneZoom, "Toggle Pane Zoom", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-shift-enter", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::MovePaneLeft, "Move Pane Left", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-alt-shift-left", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::MovePaneRight, "Move Pane Right", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-alt-shift-right", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::MovePaneUp, "Move Pane Up", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-alt-shift-up", Some(CommandContext::Pane)),
            CommandDescriptor::new(CommandId::MovePaneDown, "Move Pane Down", "Layout")
                .with_contexts(PANE_CONTEXTS)
                .with_default_binding("cmd-alt-shift-down", Some(CommandContext::Pane)),
            CommandDescriptor::new(
                CommandId::MovePaneToNewTab,
                "Move Pane to New Tab",
                "Layout",
            )
            .with_contexts(PANE_CONTEXTS),
            CommandDescriptor::new(CommandId::CloseOtherPanes, "Close Other Panes", "Layout")
                .with_contexts(PANE_CONTEXTS),
            CommandDescriptor::new(
                CommandId::RestartTerminalShell,
                "Restart Terminal Shell",
                "Terminal",
            )
            .with_contexts(&[CommandContext::Terminal, CommandContext::SshTerminal])
            .with_icon(CommandIcon::Refresh),
            CommandDescriptor::new(command_ids::SPACE_NEW, "Space: New", "Workspace")
                .with_search_terms(&["create space", "new workspace"])
                .with_icon(CommandIcon::Plus),
            CommandDescriptor::new(
                command_ids::SPACE_SWITCH,
                "Space: Switch\u{2026}",
                "Workspace",
            )
            .with_search_terms(&["change space", "go to space"])
            .with_icon(CommandIcon::Folder)
            .with_submenu(command_ids::SPACES_SWITCH_PAGE),
            CommandDescriptor::new(command_ids::SPACE_JOIN, "Space: Join\u{2026}", "Workspace")
                .with_search_terms(&["occupied space", "shared space", "take over"])
                .with_icon(CommandIcon::Folder)
                .with_submenu(command_ids::SPACES_JOIN_PAGE),
            CommandDescriptor::new(command_ids::SPACE_RENAME, "Space: Rename", "Workspace")
                .with_icon(CommandIcon::Edit),
            CommandDescriptor::new(command_ids::SPACE_CLOSE, "Space: Close", "Workspace")
                .with_search_terms(&["leave space", "delete space"])
                .with_icon(CommandIcon::Close),
            CommandDescriptor::new(
                command_ids::SESSION_SAVE_NOW,
                "Session: Save Now",
                "Workspace",
            )
            .with_search_terms(&["persist tabs", "save workspace"]),
            CommandDescriptor::new(
                command_ids::TOGGLE_SESSION_RESTORE,
                "Toggle: Session Restore (applies on next start)",
                "Settings",
            )
            .with_search_terms(&["restore tabs", "reopen tabs on launch"])
            .with_icon(CommandIcon::Check),
            CommandDescriptor::new(command_ids::PANE_SEND_TEXT, "Send Text to Pane", "Layout")
                .with_contexts(PANE_CONTEXTS),
            CommandDescriptor::new(command_ids::PANE_SEND_KEY, "Send Key to Pane", "Layout")
                .with_contexts(PANE_CONTEXTS),
            CommandDescriptor::new(command_ids::PANE_SET_LABEL, "Set Pane Label", "Layout")
                .with_contexts(PANE_CONTEXTS),
            CommandDescriptor::new(command_ids::TAB_SELECT, "Select Tab", "Layout")
                .without_palette_row(),
            CommandDescriptor::new(command_ids::TAB_RENAME, "Rename Tab", "Layout")
                .with_icon(CommandIcon::Edit),
        ]);

        commands = commands.into_iter().map(command_args::describe).collect();
        for command in &mut commands {
            let terms = match command.id {
                CommandId::OpenProject => Some(&["open folder", "project directory"][..]),
                CommandId::ReturnToStandalone => Some(&["close project", "standalone window"][..]),
                CommandId::GitViewUncommittedChanges => Some(&["git status", "working tree"][..]),
                CommandId::GitViewUnstagedChanges => {
                    Some(&["unstaged changes", "working tree"][..])
                }
                CommandId::GitViewStagedChanges => Some(&["staged changes", "git index"][..]),
                CommandId::GitToggleDiffBase => Some(&["diff base", "compare target"][..]),
                CommandId::GitDiffBranch => {
                    Some(&["branch diff", "default branch", "changes from main"][..])
                }
                CommandId::ToggleSidebar => Some(&["explorer", "file tree", "sidebar"][..]),
                CommandId::SwitchTab => Some(&["tab picker", "go to tab"][..]),
                CommandId::ShowStatusBarItem => Some(&["status bar", "show status item"][..]),
                _ => None,
            };
            if let Some(terms) = terms {
                command.search_terms = terms.iter().map(|term| (*term).to_string()).collect();
            }
        }
        commands
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_provider_owns_project_lifecycle_commands() {
        let commands = WorkspaceCommandProvider.commands();
        assert!(commands
            .iter()
            .any(|command| command.id == CommandId::OpenProject));
        assert!(commands
            .iter()
            .any(|command| command.id == CommandId::ReturnToStandalone));
        assert!(commands
            .iter()
            .any(|command| command.id == CommandId::SwitchTab));
        assert!(commands
            .iter()
            .any(|command| command.id == CommandId::SplitRight));
        assert!(commands
            .iter()
            .any(|command| command.id == CommandId::SplitLeft));
        assert!(commands
            .iter()
            .any(|command| command.id == CommandId::SplitUp));
    }

    #[test]
    fn workspace_split_commands_expose_all_four_directions() {
        let commands = WorkspaceCommandProvider.commands();
        for (id, title, binding, context) in [
            (
                CommandId::SplitLeft,
                "Split Pane Left",
                "cmd-k left",
                CommandContext::Pane,
            ),
            (
                CommandId::SplitRight,
                "Split Pane Right",
                "cmd-\\",
                CommandContext::Pane,
            ),
            (
                CommandId::SplitRight,
                "Split Pane Right",
                "cmd-d",
                CommandContext::Terminal,
            ),
            (
                CommandId::SplitUp,
                "Split Pane Up",
                "cmd-k up",
                CommandContext::Pane,
            ),
            (
                CommandId::SplitDown,
                "Split Pane Down",
                "cmd-shift-\\",
                CommandContext::Pane,
            ),
            (
                CommandId::SplitDown,
                "Split Pane Down",
                "cmd-shift-d",
                CommandContext::Terminal,
            ),
        ] {
            let command = commands
                .iter()
                .find(|command| command.id == id)
                .expect("workspace split descriptor");
            assert_eq!(command.title, title);
            // Offered in every pane kind, not only terminals.
            assert!(command.contexts.contains(&CommandContext::Editor));
            assert!(command.contexts.contains(&CommandContext::Terminal));
            assert!(command.default_bindings.iter().any(|candidate| {
                candidate.keystrokes == binding && candidate.context == Some(context)
            }));
        }
        let reset = commands
            .iter()
            .find(|command| command.id == CommandId::ResetPaneSizes)
            .expect("reset pane sizes descriptor");
        assert_eq!(reset.title, "Reset Pane Sizes");
        assert!(reset.contexts.contains(&CommandContext::Preview));
        assert!(reset.default_bindings.is_empty());
    }

    #[test]
    fn image_viewer_commands_have_preview_scoped_default_bindings() {
        let commands = WorkspaceCommandProvider.commands();
        for (id, binding) in [
            (CommandId::PreviewImageZoomIn, "cmd-="),
            (CommandId::PreviewImageZoomIn, "cmd-+"),
            (CommandId::PreviewImageZoomOut, "cmd--"),
            (CommandId::PreviewImageResetZoom, "cmd-0"),
            (CommandId::PreviewImageZoomToActualSize, "cmd-1"),
            (CommandId::PreviewImageZoomToFit, "cmd-shift-0"),
        ] {
            let descriptor = commands
                .iter()
                .find(|descriptor| descriptor.id == id)
                .expect("image viewer action descriptor");
            assert_eq!(descriptor.contexts, vec![CommandContext::Preview]);
            assert!(descriptor.default_bindings.iter().any(|candidate| {
                candidate.keystrokes == binding
                    && candidate.context == Some(CommandContext::Preview)
            }));
            assert!(!descriptor.is_available_in(Some(CommandContext::Editor)));
        }
    }

    #[test]
    fn file_compare_commands_are_editor_scoped() {
        let commands = WorkspaceCommandProvider.commands();
        for id in [
            CommandId::EditorSelectForCompare,
            CommandId::EditorCompareWithSelected,
            CommandId::EditorDiffClipboardWithSelection,
            CommandId::GitOpenFileDiff,
        ] {
            let descriptor = commands
                .iter()
                .find(|descriptor| descriptor.id == id)
                .expect("compare command descriptor");
            assert_eq!(descriptor.contexts, vec![CommandContext::Editor]);
        }
    }

    #[test]
    fn diff_commands_are_scoped_to_the_diff_context() {
        let commands = WorkspaceCommandProvider.commands();
        for (id, binding) in [
            (CommandId::EditorGoToHunk, Some("cmd-f8")),
            (CommandId::EditorGoToPreviousHunk, Some("cmd-shift-f8")),
            (CommandId::GitToggleStaged, Some("cmd-alt-y")),
            (CommandId::GitStageAndNext, Some("cmd-y")),
            (CommandId::GitStageAll, Some("cmd-ctrl-y")),
            (CommandId::GitUnstageAll, Some("cmd-ctrl-shift-y")),
            (CommandId::GitUnstageAndNext, None),
            (CommandId::EditorToggleSplitDiff, None),
        ] {
            let descriptor = commands
                .iter()
                .find(|descriptor| descriptor.id == id)
                .expect("diff command descriptor");
            assert_eq!(descriptor.contexts, vec![CommandContext::Diff]);
            assert!(!descriptor.is_available_in(Some(CommandContext::Editor)));
            if let Some(binding) = binding {
                assert!(descriptor.default_bindings.iter().any(|candidate| {
                    candidate.keystrokes == binding
                        && candidate.context == Some(CommandContext::Diff)
                }));
            }
        }
    }

    #[test]
    fn editor_handler_inventory_is_unique_and_descriptor_backed() {
        let ids = labonair_editor::command_provider::EXECUTABLE_EDITOR_COMMAND_IDS;
        let mut unique = ids.to_vec();
        unique.sort_by_key(|id| format!("{id:?}"));
        unique.dedup();
        assert_eq!(unique.len(), ids.len());

        let descriptors = labonair_editor::command_provider::EditorCommandProvider.commands();
        assert!(ids
            .iter()
            .all(|id| descriptors.iter().any(|descriptor| descriptor.id == *id)));
    }

    #[test]
    fn open_file_is_not_a_second_workspace_descriptor() {
        let workspace_commands = WorkspaceCommandProvider.commands();
        let editor_commands = labonair_editor::command_provider::EditorCommandProvider.commands();
        assert!(!workspace_commands
            .iter()
            .any(|command| command.id == CommandId::OpenFile));
        assert!(editor_commands
            .iter()
            .any(|command| command.id == CommandId::OpenFile));
    }

    fn row(id: u64, loaded: bool, active: bool, participants: u32, joinable: bool) -> SpaceRow {
        SpaceRow {
            id,
            name: format!("Space {id}"),
            loaded,
            active,
            tabs: 3,
            participants,
            joinable,
        }
    }

    #[test]
    fn space_and_session_ids_conform_and_are_registered() {
        let commands = WorkspaceCommandProvider.commands();
        for (id, ns) in [
            (command_ids::SPACE_NEW, "space"),
            (command_ids::SPACE_SWITCH, "space"),
            (command_ids::SPACE_JOIN, "space"),
            (command_ids::SPACE_RENAME, "space"),
            (command_ids::SPACE_CLOSE, "space"),
            (command_ids::SESSION_SAVE_NOW, "session"),
            (command_ids::TOGGLE_SESSION_RESTORE, "workspace"),
        ] {
            let (n, action) = id
                .action_name()
                .split_once("::")
                .expect("namespace::Action");
            assert_eq!(n, ns);
            assert!(action.starts_with(|c: char| c.is_ascii_uppercase()));
            assert!(action.chars().all(|c| c.is_ascii_alphanumeric()));
            let d = commands.iter().find(|d| d.id == id).expect("descriptor");
            assert_eq!(
                d.section,
                if ns == "workspace" {
                    "Settings"
                } else {
                    "Workspace"
                }
            );
            assert!(d.contexts.is_empty(), "{id} is global");
        }
        for (id, page) in [
            (command_ids::SPACE_SWITCH, command_ids::SPACES_SWITCH_PAGE),
            (command_ids::SPACE_JOIN, command_ids::SPACES_JOIN_PAGE),
        ] {
            let d = commands.iter().find(|d| d.id == id).unwrap();
            assert_eq!(d.submenu, Some(page));
        }
    }

    #[test]
    fn spaces_submenus_show_occupancy_and_filter_joinable() {
        let rows = [
            row(1, true, true, 1, false),
            row(2, false, false, 2, true),
            row(3, true, false, 0, false),
        ];
        let switch = spaces_switch_submenu(&rows);
        assert_eq!(switch.items.len(), 3);
        assert!(switch.items[0].active);
        assert_eq!(
            switch.items[0].subtitle.as_deref(),
            Some("3 tabs \u{b7} 1 open")
        );
        assert_eq!(
            switch.items[1].subtitle.as_deref(),
            Some("3 tabs \u{b7} 2 open \u{b7} not joined")
        );
        assert_eq!(switch.items[2].subtitle.as_deref(), Some("3 tabs"));
        assert_eq!(
            switch.items[1].action,
            WorkspacePaletteAction::SwitchSpace(2).into_submenu()
        );

        let join = spaces_join_submenu(&rows);
        assert_eq!(join.items.len(), 1);
        assert_eq!(
            join.items[0].action,
            WorkspacePaletteAction::JoinSpace(2).into_submenu()
        );
    }

    #[test]
    fn space_actions_round_trip() {
        for action in [
            WorkspacePaletteAction::SwitchSpace(7),
            WorkspacePaletteAction::JoinSpace(9),
        ] {
            let SubmenuAction::Owner(raw) = action.clone().into_submenu() else {
                panic!("owner action");
            };
            assert_eq!(WorkspacePaletteAction::decode(&raw), Some(action));
        }
    }
}

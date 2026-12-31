// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Labonair terminal engine (alacritty_terminal) and GPUI renderer.
//!
//! * [`palette`] — theme → engine color bridge.
//! * [`engine`] — render-free VTE emulation core.
//! * [`session`] — local PTY-backed terminal sessions.
//! * [`host`] — session-creation seam ([`SessionHost`]) for the host server.
//! * [`daemon_host`] — the [`SessionHost`] that talks to the detached host daemon.
//! * [`daemon_ssh`] — the [`SessionHost`] of an SSH pane hosted by the daemon.
//! * [`registry`] — multi-session registry + tab-system seam.
//! * [`input`] — keyboard/mouse → terminal byte-sequence mapping.
//! * [`shell_integration`] — OSC 7 / OSC 133 shell-integration rc-file bootstrap
//!   + CWD / title / prompt-state tracking.
//!
//! * [`render`] — pure grid → style-run batching + resize math for the GPUI
//!   renderer. The GPUI element itself lives in `labonair-ui`.

pub mod agent;
pub mod automation;
pub mod command_ids;
pub mod command_provider;
pub mod control_methods;
pub mod daemon_host;
pub mod daemon_ssh;
pub mod host;
pub mod host_control;
#[cfg(unix)]
mod hosted_pane;
pub mod input;
pub mod palette;
pub mod problems;
pub mod registry;
pub mod render;
pub mod resume;
pub mod settings_commands;

// GPUI-free engine, PTY session, scrollback and shell integration live in
// `labonair-terminal-core` (shared with the detached session host daemon);
// re-exported so every `labonair_terminal::{engine, session, ...}` path holds.
pub use labonair_terminal_core::ImagePlacement;
pub use labonair_terminal_core::{engine, scrollback, session, shell_integration};
pub use labonair_terminal_core::{resume_protocol, resume_trust};

pub use daemon_host::DaemonHost;
pub use daemon_ssh::HostedSshSession;
#[cfg(unix)]
pub use daemon_ssh::SshHostedHost;
pub use engine::{
    EmulatorConfig, ModeState, PromptPhase, RenderableCell, RenderableCursor, RenderableScreen,
    SelectionSpan, SessionMetadata, TermDimensions, TerminalEmulator, TerminalEvent,
    DEFAULT_SCROLLBACK_LINES,
};
pub use host::{
    BackgroundSession, HostedAttachmentStatus, HostedControl, HostedLink, HostedSession, LinkPhase,
    LinkScreen, SessionHost,
};
pub use host_control::HostControl;
pub use input::{
    key_to_bytes, mouse_report, paste_payload, wheel_action, Key, KeyInput, Modifiers, MouseButton,
    MouseEventKind, MouseInput, NamedKey, WheelAction, WheelInput,
};
pub use labonair_terminal_core::TerminalNotification;
pub use labonair_terminal_core::{CursorShape, Rgb, Scroll};
#[cfg(unix)]
pub use labonair_terminal_host::client::DaemonInfo;
#[cfg(unix)]
pub use labonair_terminal_host::link::Link;
pub use labonair_terminal_host::protocol::SkewDirection;
pub use palette::{ansi_self_test, TerminalColors, TerminalColorsExt};
pub use registry::{SessionHandle, SessionId, SessionStatus, TerminalRegistry};
pub use render::{batch_runs, grid_size, RunStyle, StyledRun};
pub use session::{
    ForegroundProcess, RemoteFeed, RemoteResizer, RemoteSession, RemoteWriter, SessionAccess,
    SessionOptions, TerminalContext, TerminalSession,
};
pub use shell_integration::Shell;

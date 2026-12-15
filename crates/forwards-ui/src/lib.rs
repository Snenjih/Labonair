// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! GPUI presentation of port forwards (ADR 0009): the `forwards` statusbar
//! item and its popover. Domain actions dispatch registered commands; prompt
//! opening stays a local dialog request.

mod editor;
mod prompt;
pub(crate) mod rows;
mod status_item;
mod view;

pub use editor::{EditorInit, ForwardEditor};
pub use labonair_forwards::looks_like_http;
pub use prompt::{ForwardPromptDialog, ForwardPromptEvent};
pub use rows::{
    aggregate_health, build_rows, group_by_host, primary_action, state_text, ForwardRow, Health,
    HostGroup, PrimaryAction,
};
pub use status_item::{status_item_registration, ForwardsStatusItem};
pub use view::{ForwardPromptRequest, ForwardsView};

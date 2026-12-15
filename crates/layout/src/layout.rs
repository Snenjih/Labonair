// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! GPUI-free pane-layout core: pane tree, tiling geometry, structural pane
//! operations and drag-and-drop zone resolution. `labonair-workspace`
//! re-exports these modules and owns the live view side.

pub mod pane;
mod pane_balance;
pub mod pane_dnd;
pub mod pane_group;
pub mod pane_ops;
pub mod snapshot;
pub mod tiling;
pub mod tree_intent;
pub mod tree_sync;

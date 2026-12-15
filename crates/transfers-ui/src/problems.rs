// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(
    TRANSFER_FAILED,
    "transfers_ui.transfer_failed",
    Error,
    "Transfer failed",
    ""
);

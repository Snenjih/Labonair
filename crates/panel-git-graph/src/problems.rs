// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(
    COMMIT_STATISTICS_FAILED,
    "panel_git_graph.commit_statistics_failed",
    Error,
    "Commit statistics failed",
    ""
);
transient!(
    GIT_HISTORY_LOAD_FAILED,
    "panel_git_graph.git_history_load_failed",
    Error,
    "Git history load failed",
    ""
);
transient!(
    OPERATION_FAILED,
    "panel_git_graph.operation_failed",
    Error,
    "Operation failed",
    ""
);

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The bundled font-family names. The embedded font bytes live in
//! `labonair-theme::fonts`; the resolver in [`crate::typography`] falls back to
//! these when a configured family is not installed.

/// Bundled UI-chrome family (static Inter instances; ADR 0017).
pub const UI_FONT_FAMILY: &str = "Inter";

/// Bundled editor/terminal monospace family (JetBrains Mono).
pub const MONO_FONT_FAMILY: &str = "JetBrains Mono";

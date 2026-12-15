// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The theme families shipped next to the default one, as `(id, document)`.

macro_rules! families {
    ($($id:literal),* $(,)?) => {
        &[$(($id, include_str!(concat!("../assets/themes/builtin/", $id, ".json")))),*]
    };
}

pub(crate) const BUNDLED_THEMES: &[(&str, &str)] = families![
    "amber-tube",
    "amethyst",
    "apricot-porch",
    "blue-anvil",
    "borealis",
    "broadsheet",
    "china-blue",
    "claret-study",
    "clay-courtyard",
    "deep-current",
    "desert-evening",
    "dewfall",
    "dusk-peony",
    "fern-vault",
    "green-apple",
    "hearthside",
    "heather-harbor",
    "kiln-studio",
    "laser-candy",
    "lava-ridge",
    "lilac-letter",
    "marigold-night",
    "mocha-roast",
    "monochrome",
    "navigator",
    "nightwire",
    "old-manuscript",
    "paper-white",
    "quiet-sage",
    "redline",
    "seaglass",
    "signal-green",
    "slate-harbor",
    "snowfield",
    "spearmint-ice",
    "synth-orchid",
    "teal-reef",
    "vanilla-counter",
    "winter-steel",
];

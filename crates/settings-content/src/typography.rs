// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Shared value types of the typography settings (ADR 0010). Every role — UI,
//! editor, terminal — persists the same five fields: `*FontFamily`,
//! `*FontSize`, `*FontWeight`, `*LineHeight`, `*FontLigatures`.

use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};

use crate::MergeFrom;

/// CSS font weight, 100–900, written as a number. Bounds are enforced by the
/// typography resolver, not here.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct FontWeight(pub u32);

impl FontWeight {
    pub const NORMAL: FontWeight = FontWeight(400);
}

impl Default for FontWeight {
    fn default() -> Self {
        Self::NORMAL
    }
}

impl MergeFrom for FontWeight {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

/// One role's persisted typography, read back out of the merged settings.
/// Values are taken as configured; the typography resolver clamps them.
#[derive(Clone, Debug, PartialEq)]
pub struct FontConfig {
    /// Family name or CSS-style stack; empty = the role's bundled default.
    pub family: String,
    pub size: u32,
    pub weight: u32,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    pub ligatures: bool,
}

impl<'de> Deserialize<'de> for FontWeight {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let weight = f64::deserialize(deserializer)?;
        if weight.is_finite() && weight >= 0.0 {
            Ok(FontWeight(weight.round() as u32))
        } else {
            Err(de::Error::custom(format!("invalid font weight {weight}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_numbers_only() {
        let parse = |v: &str| serde_json::from_str::<FontWeight>(v).map(|w| w.0);
        assert_eq!(parse("400").unwrap(), 400);
        assert_eq!(parse("650.0").unwrap(), 650);
        assert!(parse("\"bold\"").is_err());
        assert!(parse("-3").is_err());
        assert_eq!(serde_json::to_string(&FontWeight(500)).unwrap(), "500");
    }
}

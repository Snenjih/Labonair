// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Shared value types of the typography settings (ADR 0017). Every role — UI,
//! editor, terminal — persists the same five fields: `*FontFamily`,
//! `*FontSize`, `*FontWeight`, `*LineHeight`, `*FontLigatures`.

use schemars::gen::SchemaGenerator;
use schemars::schema::{InstanceType, NumberValidation, Schema, SchemaObject};
use schemars::JsonSchema;
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};

use crate::MergeFrom;

/// CSS font weight, 100–900. Written as a number; reads the legacy
/// `terminalFontWeight` words (`normal`, `medium`, `bold`, …) too. Bounds are
/// enforced by the typography resolver, not here.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct FontWeight(pub u32);

impl JsonSchema for FontWeight {
    fn schema_name() -> String {
        "FontWeight".to_string()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        SchemaObject {
            instance_type: Some(vec![InstanceType::Number, InstanceType::String].into()),
            number: Some(Box::new(NumberValidation {
                minimum: Some(0.0),
                ..Default::default()
            })),
            ..Default::default()
        }
        .into()
    }
}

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

fn weight_from_word(word: &str) -> Option<u32> {
    Some(match word.trim().to_ascii_lowercase().as_str() {
        "thin" => 100,
        "extralight" | "extra-light" | "ultralight" => 200,
        "light" => 300,
        "normal" | "regular" => 400,
        "medium" => 500,
        "semibold" | "semi-bold" | "demibold" => 600,
        "bold" => 700,
        "extrabold" | "extra-bold" | "ultrabold" => 800,
        "black" | "heavy" => 900,
        other => other.parse().ok()?,
    })
}

impl<'de> Deserialize<'de> for FontWeight {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Number(f64),
            Word(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Number(n) if n.is_finite() && n >= 0.0 => Ok(FontWeight(n.round() as u32)),
            Raw::Number(n) => Err(de::Error::custom(format!("invalid font weight {n}"))),
            Raw::Word(word) => weight_from_word(&word)
                .map(FontWeight)
                .ok_or_else(|| de::Error::custom(format!("unknown font weight `{word}`"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_numbers_and_legacy_words_and_writes_numbers() {
        let parse = |v: &str| serde_json::from_str::<FontWeight>(v).map(|w| w.0);
        assert_eq!(parse("400").unwrap(), 400);
        assert_eq!(parse("650.0").unwrap(), 650);
        assert_eq!(parse("\"normal\"").unwrap(), 400);
        assert_eq!(parse("\"Medium\"").unwrap(), 500);
        assert_eq!(parse("\"bold\"").unwrap(), 700);
        assert_eq!(parse("\"600\"").unwrap(), 600);
        assert!(parse("\"bolder-ish\"").is_err());
        assert!(parse("-3").is_err());
        assert_eq!(serde_json::to_string(&FontWeight(500)).unwrap(), "500");
    }
}

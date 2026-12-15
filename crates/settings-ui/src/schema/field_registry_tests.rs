// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::{all_fields, FieldControl};
use std::collections::HashSet;

#[test]
fn json_paths_are_unique() {
    let fields = all_fields();
    let mut seen = HashSet::new();
    for field in &fields {
        assert!(
            seen.insert(field.json_path),
            "duplicate json_path `{}`",
            field.json_path
        );
    }
}

#[test]
fn slider_fields_define_valid_equal_interval_scales() {
    for field in all_fields() {
        if let FieldControl::Slider {
            min,
            max,
            intervals,
            ..
        } = field.control
        {
            assert!(
                min < max,
                "{} must have an increasing range",
                field.json_path
            );
            assert!(intervals > 0, "{} must have an interval", field.json_path);
        }
    }

    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "appearance.tabIconCount")
        .expect("tab icon slider");
    let FieldControl::Slider {
        min,
        max,
        intervals,
        ticks,
        ..
    } = field.control
    else {
        panic!("tab icon count must use a slider");
    };
    assert_eq!((min, max, intervals, ticks), (0.0, 3.0, 3, true));
}

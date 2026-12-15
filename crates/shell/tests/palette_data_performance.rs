#[path = "../src/palette_data.rs"]
mod palette_data;
#[path = "common/palette_fixture.rs"]
mod palette_fixture;

use std::rc::Rc;
use std::time::{Duration, Instant};

use labonair_command_palette::DynamicRows;
use labonair_commands_core::{CommandContext, CommandDescriptor, CommandIcon, CommandId};

use palette_fixture::{static_row_command_descriptors, static_submenus};

fn pre_package_navigator_descriptors() -> Vec<CommandDescriptor> {
    vec![
        CommandDescriptor::new(CommandId::new("tab::Switch"), "Switch Tab…", "Layout")
            .with_icon(CommandIcon::Terminal)
            .with_search_terms(&["tab picker", "go to tab"])
            .without_palette_row(),
        CommandDescriptor::new(
            CommandId::new("terminal::Manage"),
            "Terminal: See / Manage Terminals",
            "Terminal",
        )
        .with_search_terms(&[
            "background host",
            "background sessions",
            "terminal sessions",
        ])
        .with_icon(CommandIcon::Terminal)
        .without_palette_row(),
        CommandDescriptor::new(
            CommandId::new("view::ChangeUiDensity"),
            "Change UI Density…",
            "View",
        )
        .with_icon(CommandIcon::PanelTop)
        .without_palette_row(),
        CommandDescriptor::new(
            CommandId::new("terminal::ChangeCursorStyle"),
            "Change Terminal Cursor Style…",
            "Terminal",
        )
        .with_contexts(&[CommandContext::Terminal, CommandContext::SshTerminal])
        .with_icon(CommandIcon::Terminal)
        .without_palette_row(),
        CommandDescriptor::new(
            CommandId::new("editor::GoToSymbol"),
            "Go to Symbol…",
            "Editor",
        )
        .with_contexts(&[CommandContext::Editor])
        .with_search_terms(&["symbol search", "function", "method", "outline"])
        .with_icon(CommandIcon::FileCode)
        .without_palette_row(),
    ]
}

fn hidden_language_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("editor::ChangeLanguage"),
        "Change Language Mode…",
        "Editor",
    )
    .with_contexts(&[CommandContext::Editor])
    .with_aliases(&["syntax", "highlighting", "language server", "lsp"])
    .with_icon(CommandIcon::FileCode)
    .without_palette_row()
}

fn measure_static_assembly(before_package: bool, iterations: u32) -> Duration {
    let started = Instant::now();
    for _ in 0..iterations {
        let mut commands = static_row_command_descriptors();
        commands.push(hidden_language_descriptor());
        if before_package {
            commands.extend(pre_package_navigator_descriptors());
        }
        let _ = palette_data::build_palette_data(
            commands,
            static_submenus(),
            Some(DynamicRows(Rc::new(|_, _, _| Vec::new()))),
        );
    }
    started.elapsed() / iterations
}

#[test]
fn build_palette_data_stays_within_the_baseline() {
    const WARMUP_ITERATIONS: u32 = 10;
    const SAMPLES: usize = 7;
    const ITERATIONS_PER_SAMPLE: u32 = 100;

    for _ in 0..WARMUP_ITERATIONS {
        let _ = measure_static_assembly(true, 1);
        let _ = measure_static_assembly(false, 1);
    }

    let mut before = Vec::with_capacity(SAMPLES);
    let mut after = Vec::with_capacity(SAMPLES);
    for sample in 0..SAMPLES {
        if sample % 2 == 0 {
            before.push(measure_static_assembly(true, ITERATIONS_PER_SAMPLE));
            after.push(measure_static_assembly(false, ITERATIONS_PER_SAMPLE));
        } else {
            after.push(measure_static_assembly(false, ITERATIONS_PER_SAMPLE));
            before.push(measure_static_assembly(true, ITERATIONS_PER_SAMPLE));
        }
    }
    before.sort_unstable();
    after.sort_unstable();
    let before_median = before[SAMPLES / 2];
    let after_median = after[SAMPLES / 2];

    assert!(
        after_median.as_nanos() * 100 <= before_median.as_nanos() * 120,
        "build_palette_data after-package median was {after_median:?}; before-package median {before_median:?}"
    );
    eprintln!(
        "build_palette_data: before {before_median:?}, after {after_median:?} per build; median of {SAMPLES} samples × {ITERATIONS_PER_SAMPLE} iterations"
    );
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `labonair` command-line entry point bundled next to the GUI executable.
//! It never links the UI: with no arguments it starts the app, otherwise it
//! runs a control command against the running one.
#![expect(
    clippy::print_stderr,
    reason = "the `labonair` CLI reports launch and usage errors on stderr; that output is its interface"
)]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let app_args: Vec<String> = args
        .iter()
        .filter(|arg| *arg == "--safe-mode")
        .cloned()
        .collect();
    let code = match labonair_cli::dispatch(args) {
        Ok(labonair_cli::Dispatch::StartApp) => match labonair_cli::launch::launch_app(&app_args) {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("labonair: {error}");
                1
            }
        },
        Ok(labonair_cli::Dispatch::RunCli(args)) => labonair_cli::run(&args),
        Err(error) => {
            eprintln!("labonair: {error}\nRun `labonair help` for usage.");
            2
        }
    };
    std::process::exit(code);
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Executable command contributions from capability owners.
//!
//! This crate owns the GPUI-facing command registry, validated calls, the
//! dispatch pipeline, services installed by the shell, confirmation prompts,
//! and palette preview handlers. It knows neither the application shell nor
//! any product module. The `test-support` feature exposes fakes for tests.

mod call;
mod decision;
mod dispatch;
mod policy;
mod preview;
mod registry;
mod services;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

#[cfg(test)]
mod dispatch_tests;

pub use call::{Call, Handler};
pub use decision::{decision_channel, DecisionReceiver, DecisionSender};
pub use dispatch::{dispatch, dispatch_user, dispatch_user_to};
pub use labonair_commands_core::{
    Access, Actor, CommandDescriptor, CommandError, CommandErrorCode, CommandId,
    CommandRegistryError, CommandResult, CommandTarget, Decision, HostAccess, PreviewRequest,
    Scope,
};
pub use preview::PreviewHandlerRegistry;
pub use registry::{Commands, ToggleFlip, ToggleState};
pub use services::{
    present_confirmation, CommandServices, ConfirmationPresenter, ConfirmationPrompt, ErrorSink,
    HostAccessSource, TargetResolver,
};

// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::rc::Rc;

use gpui::{AnyWindowHandle, App, Global, SharedString, Task};
use labonair_commands_core::{
    CommandDescriptor, CommandError, CommandTarget, HostAccess, HostReach, ResolvedTarget, Scope,
};

use crate::DecisionSender;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmationPrompt {
    pub title: SharedString,
    pub message: SharedString,
    pub confirm_label: SharedString,
}

impl ConfirmationPrompt {
    pub fn new(
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        confirm_label: impl Into<SharedString>,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
        }
    }
}

pub type ConfirmationPresenter =
    Rc<dyn Fn(AnyWindowHandle, ConfirmationPrompt, DecisionSender, &mut App) -> bool>;

/// Turns the target a caller named into public ids and the SSH hosts behind
/// them. The workspace implements it.
pub trait TargetResolver {
    /// `required` is the descriptor's `target_required`; an empty `target`
    /// then never falls back to the active item.
    fn resolve(
        &self,
        scope: Scope,
        target: &CommandTarget,
        required: bool,
        host_reach: HostReach,
        cx: &App,
    ) -> Result<ResolvedTarget, CommandError>;
}

/// Source of the SSH host access policy. The returned task runs on the
/// background executor and must not touch the app.
pub trait HostAccessSource {
    fn snapshot(&self, cx: &App) -> Task<Result<HostAccess, String>>;
}

/// Reports a failed user-initiated command.
pub type ErrorSink = Rc<dyn Fn(&CommandDescriptor, &CommandError, &mut App)>;

/// What the shell supplies to the dispatcher. A missing part makes the
/// commands that need it `unavailable`.
#[derive(Clone, Default)]
pub struct CommandServices {
    pub resolver: Option<Rc<dyn TargetResolver>>,
    pub host_access: Option<Rc<dyn HostAccessSource>>,
    pub error_sink: Option<ErrorSink>,
    pub main_window: Option<AnyWindowHandle>,
    pub confirmation_presenter: Option<ConfirmationPresenter>,
}

impl Global for CommandServices {}

pub fn present_confirmation(
    window: AnyWindowHandle,
    prompt: ConfirmationPrompt,
    decision: DecisionSender,
    cx: &mut App,
) -> bool {
    let presenter = cx
        .try_global::<CommandServices>()
        .and_then(|services| services.confirmation_presenter.clone());
    presenter.is_some_and(|presenter| presenter(window, prompt, decision, cx))
}

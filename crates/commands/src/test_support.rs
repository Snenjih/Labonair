// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Fakes for tests of the dispatcher and of crates that register commands.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use gpui::{AnyWindowHandle, App, Task};
use labonair_commands_core::{
    Actor, CommandDescriptor, CommandError, CommandId, CommandResult, CommandTarget, HostAccess,
    HostReach, ResolvedTarget, Scope,
};
use serde_json::Value;

use crate::{Commands, ErrorSink, HostAccessSource, TargetResolver};

/// A resolver that returns a configured answer and counts its calls.
pub struct FakeResolver {
    answer: RefCell<Result<ResolvedTarget, CommandError>>,
    queued: RefCell<VecDeque<Result<ResolvedTarget, CommandError>>>,
    calls: Cell<usize>,
}

impl FakeResolver {
    pub fn new(answer: Result<ResolvedTarget, CommandError>) -> Rc<Self> {
        Rc::new(Self {
            answer: RefCell::new(answer),
            queued: RefCell::default(),
            calls: Cell::new(0),
        })
    }

    /// Resolve a terminal target with pane identity and SSH host context.
    pub fn with_pane(pane: impl Into<String>, hosts: impl IntoIterator<Item = String>) -> Rc<Self> {
        Self::new(Ok(ResolvedTarget {
            pane: Some(pane.into()),
            hosts: hosts.into_iter().collect(),
            ..Default::default()
        }))
    }

    /// Answer the next call with `answer`, then fall back to the configured
    /// answer. Queued answers are consumed in order.
    pub fn answer_next(&self, answer: Result<ResolvedTarget, CommandError>) {
        self.queued.borrow_mut().push_back(answer);
    }

    pub fn set_answer(&self, answer: Result<ResolvedTarget, CommandError>) {
        *self.answer.borrow_mut() = answer;
    }

    pub fn calls(&self) -> usize {
        self.calls.get()
    }
}

impl TargetResolver for FakeResolver {
    fn resolve(
        &self,
        _scope: Scope,
        _target: &CommandTarget,
        _required: bool,
        _host_reach: HostReach,
        _cx: &App,
    ) -> Result<ResolvedTarget, CommandError> {
        self.calls.set(self.calls.get() + 1);
        match self.queued.borrow_mut().pop_front() {
            Some(answer) => answer,
            None => self.answer.borrow().clone(),
        }
    }
}

/// A host access source that returns a configured snapshot or error and
/// counts its calls.
pub struct FakeHostAccess {
    answer: RefCell<Result<HostAccess, String>>,
    calls: Cell<usize>,
}

impl FakeHostAccess {
    pub fn new(answer: Result<HostAccess, String>) -> Rc<Self> {
        Rc::new(Self {
            answer: RefCell::new(answer),
            calls: Cell::new(0),
        })
    }

    pub fn set_answer(&self, answer: Result<HostAccess, String>) {
        *self.answer.borrow_mut() = answer;
    }

    pub fn calls(&self) -> usize {
        self.calls.get()
    }
}

impl HostAccessSource for FakeHostAccess {
    fn snapshot(&self, _cx: &App) -> Task<Result<HostAccess, String>> {
        self.calls.set(self.calls.get() + 1);
        Task::ready(self.answer.borrow().clone())
    }
}

/// An error sink that records what it was given.
#[derive(Default)]
pub struct RecordingSink {
    errors: RefCell<Vec<(CommandId, CommandError)>>,
}

impl RecordingSink {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    pub fn errors(&self) -> Vec<(CommandId, CommandError)> {
        self.errors.borrow().clone()
    }

    /// The sink to install in `CommandServices::error_sink`.
    pub fn sink(self: &Rc<Self>) -> ErrorSink {
        let recorder = Rc::clone(self);
        Rc::new(move |descriptor, error, _cx| {
            recorder
                .errors
                .borrow_mut()
                .push((descriptor.id, error.clone()));
        })
    }
}

/// What a recording handler saw.
#[derive(Clone)]
pub struct RecordedCall {
    pub args: Value,
    pub actor: Actor,
    pub target: ResolvedTarget,
    pub window: Option<AnyWindowHandle>,
    pub force: bool,
    pub hosts: HostAccess,
}

/// Register `descriptor` with a handler that records every call and answers
/// with `result`.
#[allow(
    clippy::expect_used,
    reason = "test helper: a bad descriptor is a bug in the test"
)]
pub fn record_calls(
    commands: &mut Commands,
    descriptor: CommandDescriptor,
    result: CommandResult,
) -> Rc<RefCell<Vec<RecordedCall>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let recorder = Rc::clone(&calls);
    commands
        .register(
            descriptor,
            Rc::new(move |call, _cx| {
                recorder.borrow_mut().push(RecordedCall {
                    args: call.args,
                    actor: call.actor,
                    target: call.target,
                    window: call.window,
                    force: call.force,
                    hosts: call.hosts,
                });
                Task::ready(result.clone())
            }),
        )
        .expect("record_calls: descriptor must be classified and unique");
    calls
}

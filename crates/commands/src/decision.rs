// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use futures::channel::oneshot;
use labonair_commands_core::Decision;

/// Create the two ends of a confirmation prompt. The owner keeps the sender
/// with its pending state; the handler awaits the receiver.
pub fn decision_channel() -> (DecisionSender, DecisionReceiver) {
    let (sender, receiver) = oneshot::channel();
    (DecisionSender(sender), DecisionReceiver(receiver))
}

/// Answers a prompt. Dropping it unanswered counts as [`Decision::Cancelled`].
pub struct DecisionSender(oneshot::Sender<Decision>);

impl DecisionSender {
    pub fn send(self, decision: Decision) {
        // The receiver is gone when the waiting task was dropped; nobody is left to answer.
        self.0.send(decision).ok();
    }
}

/// Resolves with the answer, or [`Decision::Cancelled`] when the sender is dropped.
pub struct DecisionReceiver(oneshot::Receiver<Decision>);

impl Future for DecisionReceiver {
    type Output = Decision;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Decision> {
        match Pin::new(&mut self.0).poll(cx) {
            Poll::Ready(Ok(decision)) => Poll::Ready(decision),
            Poll::Ready(Err(oneshot::Canceled)) => Poll::Ready(Decision::Cancelled),
            Poll::Pending => Poll::Pending,
        }
    }
}

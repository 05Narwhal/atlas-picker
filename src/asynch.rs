// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! `pick_async`: the blocking pick on a thread of its own and a one-shot future, without an
//! async runtime.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread;

use crate::{Error, Picked, Result};

#[derive(Default)]
struct Slot {
    result: Option<Result<Option<Picked>>>,
    waker: Option<Waker>,
}

/// The answer of [`crate::Dialog::pick_async`]: resolves when the user has answered.
#[must_use = "a future does nothing until awaited"]
pub struct PickFuture {
    slot: Arc<Mutex<Slot>>,
}

impl std::fmt::Debug for PickFuture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PickFuture")
    }
}

impl Future for PickFuture {
    type Output = Result<Option<Picked>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.result.take() {
            Some(result) => Poll::Ready(result),
            None => {
                slot.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// Puts the result in the slot, also when the work panicked (then as [`Error::Failed`]), and
/// wakes the waiting task.
struct Sender {
    slot: Arc<Mutex<Slot>>,
    sent: bool,
}

impl Sender {
    fn send(&mut self, result: Result<Option<Picked>>) {
        let waker = {
            let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
            slot.result = Some(result);
            slot.waker.take()
        };
        self.sent = true;
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        if !self.sent {
            self.send(Err(Error::Failed {
                code: None,
                stderr: "the picker thread stopped without an answer".to_owned(),
            }));
        }
    }
}

pub(crate) fn spawn(work: impl FnOnce() -> Result<Option<Picked>> + Send + 'static) -> PickFuture {
    let slot = Arc::new(Mutex::new(Slot::default()));
    let mut sender = Sender {
        slot: Arc::clone(&slot),
        sent: false,
    };
    let started = thread::Builder::new()
        .name("atlas-picker".into())
        .spawn(move || {
            let result = work();
            sender.send(result);
        });
    if let Err(error) = started {
        // The closure (and its sender) was dropped with the failed spawn; say why instead.
        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
        slot.result = Some(Err(Error::Launch(error)));
    }
    PickFuture { slot }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::task::Wake;

    struct Flag(AtomicBool);
    impl Wake for Flag {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    fn block_on(mut future: PickFuture) -> Result<Option<Picked>> {
        let flag = Arc::new(Flag(AtomicBool::new(false)));
        let waker = Waker::from(Arc::clone(&flag));
        let mut cx = Context::from_waker(&waker);
        loop {
            if let Poll::Ready(result) = Pin::new(&mut future).poll(&mut cx) {
                return result;
            }
            while !flag.0.swap(false, Ordering::SeqCst) {
                thread::yield_now();
            }
        }
    }

    #[test]
    fn the_answer_arrives() {
        let result = block_on(spawn(|| Ok(None)));
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn a_panic_is_an_error_not_a_hang() {
        let result = block_on(spawn(|| panic!("boom")));
        assert!(matches!(result, Err(Error::Failed { .. })));
    }
}

//! Cancellation and queue primitives shared by backend implementations.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::state::{Command, PtzAction, Request};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A one-way flag that sleeping threads can wait on (R2).
#[derive(Debug, Default)]
pub struct CancelToken {
    cancelled: Mutex<bool>,
    changed: Condvar,
}

impl CancelToken {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn cancel(&self) {
        *lock(&self.cancelled) = true;
        self.changed.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        *lock(&self.cancelled)
    }

    /// Sleeps for `duration` or until cancelled. Returns true when cancelled.
    pub fn sleep(&self, duration: Duration) -> bool {
        let guard = lock(&self.cancelled);
        let (guard, _) = self
            .changed
            .wait_timeout_while(guard, duration, |cancelled| !*cancelled)
            .unwrap_or_else(PoisonError::into_inner);
        *guard
    }

    /// Blocks until cancelled.
    pub fn wait(&self) {
        let guard = lock(&self.cancelled);
        drop(
            self.changed
                .wait_while(guard, |cancelled| !*cancelled)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}

fn is_ptz_start(request: &Request) -> bool {
    matches!(
        request.command,
        Command::Ptz {
            action: PtzAction::Start,
            ..
        }
    )
}

/// `(serial, channel)` of a PTZ STOP.
fn ptz_stop_target(request: &Request) -> Option<(&str, u8)> {
    match &request.command {
        Command::Ptz {
            serial,
            channel,
            action: PtzAction::Stop,
            ..
        } => Some((serial, *channel)),
        _ => None,
    }
}

#[derive(Debug)]
struct QueueState {
    items: VecDeque<Request>,
    closed: bool,
}

impl QueueState {
    /// Frees one slot for `incoming` when the queue is full (R3).
    ///
    /// 1. The oldest queued PTZ START is dropped: a newer command supersedes
    ///    it and its STOP stays queued.
    /// 2. An older queued STOP for the same camera is dropped when `incoming`
    ///    is a STOP for that camera: the newer STOP has the same effect.
    ///
    /// Anything else is never dropped, so the caller is told to reject
    /// `incoming` instead. A STOP is therefore dropped only when an
    /// equivalent STOP stays queued.
    fn make_room(&mut self, incoming: &Request) -> bool {
        if let Some(index) = self.items.iter().position(is_ptz_start) {
            self.items.remove(index);
            return true;
        }
        if let Some(target) = ptz_stop_target(incoming)
            && let Some(index) = self
                .items
                .iter()
                .position(|r| ptz_stop_target(r) == Some(target))
        {
            self.items.remove(index);
            return true;
        }
        false
    }
}

/// Bounded multi-producer queue with a blocking `pop` for the worker thread.
#[derive(Debug)]
pub struct RequestQueue {
    state: Mutex<QueueState>,
    ready: Condvar,
    capacity: usize,
}

impl RequestQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::new(QueueState {
                items: VecDeque::new(),
                closed: false,
            }),
            ready: Condvar::new(),
            capacity,
        }
    }

    /// Returns false when `request` was not queued (queue closed, or full of
    /// requests that must not be dropped). A repeated identical PTZ START is
    /// coalesced and counts as queued.
    pub fn push(&self, request: Request) -> bool {
        let mut state = lock(&self.state);
        if state.closed {
            return false;
        }
        if is_ptz_start(&request) && state.items.back() == Some(&request) {
            return true;
        }
        if state.items.len() >= self.capacity && !state.make_room(&request) {
            return false;
        }
        state.items.push_back(request);
        self.ready.notify_one();
        true
    }

    /// Blocks until a request is available. Returns `None` once closed;
    /// requests still queued at that point are abandoned.
    pub fn pop(&self) -> Option<Request> {
        let state = lock(&self.state);
        let mut state = self
            .ready
            .wait_while(state, |s| s.items.is_empty() && !s.closed)
            .unwrap_or_else(PoisonError::into_inner);
        if state.closed {
            None
        } else {
            state.items.pop_front()
        }
    }

    pub fn close(&self) {
        lock(&self.state).closed = true;
        self.ready.notify_all();
    }

    pub fn len(&self) -> usize {
        lock(&self.state).items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests;

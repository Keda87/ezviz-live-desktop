//! The boundary between the UI and everything that talks to the network.
//!
//! The UI thread calls [`Backend::send`] and [`Backend::poll`] and never
//! blocks. Implementations own their worker threads (R1), cancel them
//! cooperatively (R2), bound every queue (R3), and tag every [`Response`] with
//! the generation of the [`Request`] it answers (R6).
#![forbid(unsafe_code)]

use std::sync::Arc;

use crate::state::{Request, Response};

pub mod live;
pub mod mock;
pub mod workers;

/// Called from worker threads after an event was queued, so the UI thread
/// wakes up (`egui::Context::request_repaint`).
pub type Wake = Arc<dyn Fn() + Send + Sync>;

pub trait Backend {
    /// Queues a request. Never blocks and never fails the caller: a request
    /// the backend cannot queue is logged and dropped.
    fn send(&mut self, request: Request);

    /// Returns the responses that arrived since the last call, oldest first.
    fn poll(&mut self) -> Vec<Response>;
}

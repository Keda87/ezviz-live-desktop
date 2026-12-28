//! System notifications on their own thread: showing one talks to another
//! process and must not block the UI.
#![forbid(unsafe_code)]

use std::io;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;
use std::time::Duration;

/// Notifications waiting to be shown; more are dropped (R3).
const QUEUE: usize = 4;
/// How long a shutdown waits for a notification being shown (R1).
const GRACE: Duration = Duration::from_secs(2);

pub struct Notifier {
    queue: Option<SyncSender<(String, String)>>,
    /// Disconnects when the thread ends.
    ended: Receiver<()>,
}

impl Notifier {
    pub fn new() -> io::Result<Self> {
        let (queue, pending) = sync_channel::<(String, String)>(QUEUE);
        let (guard, ended) = sync_channel::<()>(0);
        thread::Builder::new()
            .name("notify".into())
            .spawn(move || {
                let _guard = guard;
                for (title, body) in pending {
                    let shown = notify_rust::Notification::new()
                        .appname("EZVIZ Live")
                        .summary(&title)
                        .body(&body)
                        .icon("ezviz-live")
                        .show();
                    if let Err(error) = shown {
                        tracing::warn!(%error, "cannot show a notification");
                    }
                }
            })?;
        Ok(Self {
            queue: Some(queue),
            ended,
        })
    }

    pub fn show(&self, title: String, body: String) {
        if let Some(queue) = &self.queue
            && queue.try_send((title, body)).is_err()
        {
            tracing::warn!("notification dropped");
        }
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        self.queue = None;
        let _ = self.ended.recv_timeout(GRACE);
    }
}

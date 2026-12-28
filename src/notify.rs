//! System notifications on their own thread: showing one talks to another
//! process and must not block the UI.
#![forbid(unsafe_code)]

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;
use std::time::Duration;

/// Notifications waiting to be shown; more are dropped (R3).
const QUEUE: usize = 4;
/// How long a shutdown waits for a notification being shown (R1).
const GRACE: Duration = Duration::from_secs(2);

/// Called on a system thread when the user clicks a notification. Windows
/// only: macOS brings the app to the front by itself.
pub type OnClick = Arc<dyn Fn() + Send + Sync>;

pub struct Notifier {
    queue: Option<SyncSender<(String, String)>>,
    /// Disconnects when the thread ends.
    ended: Receiver<()>,
}

impl Notifier {
    pub fn new(on_click: OnClick) -> io::Result<Self> {
        let (queue, pending) = sync_channel::<(String, String)>(QUEUE);
        let (guard, ended) = sync_channel::<()>(0);
        thread::Builder::new()
            .name("notify".into())
            .spawn(move || {
                let _guard = guard;
                platform::init();
                for (title, body) in pending {
                    if let Err(error) = platform::show(&title, &body, &on_click) {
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

#[cfg(not(windows))]
mod platform {
    use super::OnClick;

    /// Without a sender the library looks for an app named "use_default", and
    /// macOS then asks the user to choose one.
    pub fn init() {
        #[cfg(target_os = "macos")]
        // The bundle id in packaging/macos/build-dmg.sh.
        if let Err(error) = notify_rust::set_application("io.github.keda87.ezviz-live") {
            tracing::warn!(%error, "not installed as an app; notifications may not appear");
        }
    }

    pub fn show(title: &str, body: &str, _: &OnClick) -> Result<(), notify_rust::error::Error> {
        notify_rust::Notification::new()
            .appname("EZVIZ Live")
            .summary(title)
            .body(body)
            .icon("ezviz-live")
            .show()
            .map(drop)
    }
}

#[cfg(windows)]
mod platform {
    use super::OnClick;
    use tauri_winrt_notification::{Error, Toast};

    /// The sender the installer registers, see packaging/windows/ezviz-live.iss.
    const APP_ID: &str = "Keda87.EzvizLive";

    pub fn init() {}

    /// Windows drops notifications of unknown senders, so a copy that was not
    /// installed borrows the one of PowerShell.
    fn sender() -> &'static str {
        let installed =
            std::env::current_exe().is_ok_and(|exe| exe.with_file_name("unins000.exe").exists());
        if installed {
            APP_ID
        } else {
            Toast::POWERSHELL_APP_ID
        }
    }

    pub fn show(title: &str, body: &str, on_click: &OnClick) -> Result<(), Error> {
        let on_click = on_click.clone();
        Toast::new(sender())
            .title(title)
            .text1(body)
            .on_activated(move |_| {
                on_click();
                Ok(())
            })
            .show()
    }
}

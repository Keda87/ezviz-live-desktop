//! Safe wrapper around one libmpv core handle and its event thread.

use std::ffi::{CStr, CString, c_char, c_int};
use std::fmt;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use super::loader::Libmpv;
use super::sys::{
    MPV_END_FILE_REASON_ERROR, MPV_END_FILE_REASON_REDIRECT, MPV_EVENT_END_FILE,
    MPV_EVENT_FILE_LOADED, MPV_EVENT_NONE, MPV_EVENT_PROPERTY_CHANGE, MPV_EVENT_SHUTDOWN,
    MPV_FORMAT_FLAG, MpvEvent, MpvEventEndFile, MpvEventProperty, MpvHandle,
};

/// Options applied before `mpv_initialize`. Caller options are applied after
/// these and win.
pub const DEFAULT_OPTIONS: [(&str, &str); 7] = [
    ("vo", "libmpv"),
    ("idle", "yes"),
    ("input-default-bindings", "no"),
    ("input-vo-keyboard", "no"),
    ("osc", "no"),
    ("keep-open", "yes"),
    ("terminal", "no"),
];

/// Capacity of the event queue between the event thread and the UI. Events are
/// rare (a handful per stream), so reaching it means the UI stopped polling.
const EVENT_QUEUE_CAPACITY: usize = 64;

/// How long one `mpv_wait_event` call may block. `mpv_wakeup` interrupts it
/// earlier; the timeout only bounds the damage of a missed wake-up.
const WAIT_SLICE_SECONDS: f64 = 0.5;

/// What the application needs to know about playback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    /// The file or stream was opened and playback is starting.
    FileLoaded,
    /// The `paused-for-cache` property changed.
    Buffering(bool),
    /// A file ended. `error` is set when libmpv reports a failure; end of
    /// file and requested stops carry `None`. Note that with `keep-open=yes`
    /// libmpv does not send this at the end of a file, only on stops and errors.
    EndFile { error: Option<String> },
    /// The core is shutting down; no events follow.
    Shutdown,
}

/// A failed libmpv call.
#[derive(Debug)]
pub enum MpvError {
    /// `mpv_create` returned NULL.
    Create,
    /// A libmpv call returned a negative status.
    Api {
        call: String,
        code: i32,
        message: String,
    },
    /// An argument contained an interior NUL byte.
    InvalidString(String),
    /// The event thread could not be spawned.
    Thread(String),
}

impl fmt::Display for MpvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MpvError::Create => write!(f, "mpv_create failed"),
            MpvError::Api {
                call,
                code,
                message,
            } => write!(f, "{call} failed: {message} ({code})"),
            MpvError::InvalidString(s) => write!(f, "string contains a NUL byte: {s:?}"),
            MpvError::Thread(e) => write!(f, "cannot spawn the mpv event thread: {e}"),
        }
    }
}

impl std::error::Error for MpvError {}

/// Raw handle that may move to the event thread: the libmpv client API is
/// thread-safe, and `mpv_wait_event` is only ever called from that thread.
#[derive(Clone, Copy)]
struct SendHandle(*mut MpvHandle);

// SAFETY: see the type documentation; the pointer is only passed to libmpv
// functions that are documented as thread-safe.
unsafe impl Send for SendHandle {}

/// One libmpv core with its event thread.
///
/// Teardown order (spec R5): the owner of the render context frees it first
/// (`VideoRenderer::free`), then `Mpv` is dropped: playback stops, the event
/// thread is signalled and joined, and only then is the core destroyed.
pub struct Mpv {
    lib: Arc<Libmpv>,
    handle: NonNull<MpvHandle>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    events: Receiver<PlayerEvent>,
}

impl Mpv {
    /// Creates and initialises a core.
    ///
    /// `options` are applied after [`DEFAULT_OPTIONS`] and before
    /// initialisation, so a headless test can pass `vo=null`. `on_event` runs on
    /// the event thread after each event is queued (use it to request a repaint).
    pub fn new(
        lib: Arc<Libmpv>,
        options: &[(&str, &str)],
        on_event: impl Fn() + Send + 'static,
    ) -> Result<Self, MpvError> {
        init_numeric_locale();
        let api = *lib.api();
        // SAFETY: `create` was resolved from the loaded library and has no preconditions.
        let raw = unsafe { (api.create)() };
        let handle = NonNull::new(raw).ok_or(MpvError::Create)?;

        // From here on the handle is destroyed if setup fails.
        let setup = (|| {
            for (name, value) in DEFAULT_OPTIONS
                .iter()
                .copied()
                .chain(options.iter().copied())
            {
                let (c_name, c_value) = (c_string(name)?, c_string(value)?);
                // SAFETY: valid handle, valid NUL-terminated strings; mpv copies them.
                let code = unsafe {
                    (api.set_option_string)(handle.as_ptr(), c_name.as_ptr(), c_value.as_ptr())
                };
                check(&lib, &format!("set option {name}={value}"), code)?;
            }
            // SAFETY: valid handle that has not been initialised yet.
            let code = unsafe { (api.initialize)(handle.as_ptr()) };
            check(&lib, "mpv_initialize", code)?;
            let property = c_string("paused-for-cache")?;
            // SAFETY: valid, initialised handle and a NUL-terminated name.
            let code = unsafe {
                (api.observe_property)(handle.as_ptr(), 0, property.as_ptr(), MPV_FORMAT_FLAG)
            };
            check(&lib, "observe paused-for-cache", code)
        })();
        if let Err(err) = setup {
            // SAFETY: valid handle, nothing else references it yet.
            unsafe { (api.terminate_destroy)(handle.as_ptr()) };
            return Err(err);
        }

        let stop = Arc::new(AtomicBool::new(false));
        let (tx, events) = sync_channel(EVENT_QUEUE_CAPACITY);
        let thread = {
            let (lib, stop) = (Arc::clone(&lib), Arc::clone(&stop));
            let handle = SendHandle(handle.as_ptr());
            std::thread::Builder::new()
                .name("mpv-events".into())
                .spawn(move || event_loop(&lib, handle, &stop, &tx, &on_event))
        };
        let thread = match thread {
            Ok(thread) => thread,
            Err(error) => {
                // SAFETY: valid handle, no thread uses it.
                unsafe { (api.terminate_destroy)(handle.as_ptr()) };
                return Err(MpvError::Thread(error.to_string()));
            }
        };
        Ok(Self {
            lib,
            handle,
            stop,
            thread: Some(thread),
            events,
        })
    }

    /// Sets a property at runtime (`mpv_set_property_string`).
    pub fn set_property(&self, name: &str, value: &str) -> Result<(), MpvError> {
        let (c_name, c_value) = (c_string(name)?, c_string(value)?);
        // SAFETY: valid, initialised handle and NUL-terminated strings; mpv
        // copies them.
        let code = unsafe {
            (self.lib.api().set_property_string)(
                self.handle.as_ptr(),
                c_name.as_ptr(),
                c_value.as_ptr(),
            )
        };
        check(&self.lib, &format!("set property {name}={value}"), code)
    }

    /// [`load`](Self::load)s `url` with the demuxer options it needs (see
    /// [`url_options`]). They apply to this file only.
    pub fn load_url(&self, url: &str) -> Result<(), MpvError> {
        match url_options(url) {
            Some(options) => self.command(&loadfile_args(self.lib.minor(), url, options)),
            None => self.load(url),
        }
    }

    /// Starts playing `url` (a URL or a local path), replacing the current file.
    pub fn load(&self, url: &str) -> Result<(), MpvError> {
        self.command(&["loadfile", url, "replace"])
    }

    /// Stops playback and unloads the current file; the core stays alive (`idle=yes`).
    pub fn stop(&self) -> Result<(), MpvError> {
        self.command(&["stop"])
    }

    /// Next queued event, if any.
    pub fn poll(&self) -> Option<PlayerEvent> {
        self.events.try_recv().ok()
    }

    /// Waits up to `timeout` for the next event.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<PlayerEvent> {
        self.events.recv_timeout(timeout).ok()
    }

    /// The loaded library this core belongs to.
    pub fn lib(&self) -> &Arc<Libmpv> {
        &self.lib
    }

    /// The raw core handle, for creating the render context.
    pub(crate) fn raw_handle(&self) -> *mut MpvHandle {
        self.handle.as_ptr()
    }

    fn command(&self, args: &[&str]) -> Result<(), MpvError> {
        let owned: Vec<CString> = args.iter().map(|a| c_string(a)).collect::<Result<_, _>>()?;
        let mut argv: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
        argv.push(std::ptr::null());
        // SAFETY: valid handle; `argv` is a NULL-terminated array of pointers
        // into `owned`, which outlives the call.
        let code = unsafe { (self.lib.api().command)(self.handle.as_ptr(), argv.as_ptr()) };
        check(&self.lib, &format!("command {}", args[0]), code)
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        let api = *self.lib.api();
        // Playback stops first so a blocking network read is cancelled.
        if let Err(err) = self.stop() {
            tracing::debug!("stop during teardown: {err}");
        }
        self.stop.store(true, Ordering::Release);
        // SAFETY: valid handle; `mpv_wakeup` may be called from any thread.
        unsafe { (api.wakeup)(self.handle.as_ptr()) };
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the mpv event thread panicked");
        }
        // SAFETY: the event thread is joined, so nothing else uses the handle,
        // and the owner freed the render context before dropping `Mpv`
        // (render.h requires that order).
        unsafe { (api.terminate_destroy)(self.handle.as_ptr()) };
    }
}

fn event_loop(
    lib: &Libmpv,
    handle: SendHandle,
    stop: &AtomicBool,
    tx: &SyncSender<PlayerEvent>,
    on_event: &dyn Fn(),
) {
    let api = lib.api();
    while !stop.load(Ordering::Acquire) {
        // SAFETY: valid handle until `Mpv::drop` joins this thread; only this
        // thread calls `wait_event`, and the returned event stays valid until
        // the next `wait_event` call.
        let event = unsafe { &*(api.wait_event)(handle.0, WAIT_SLICE_SECONDS) };
        let translated = match event.event_id {
            MPV_EVENT_NONE => continue,
            MPV_EVENT_SHUTDOWN => Some(PlayerEvent::Shutdown),
            MPV_EVENT_FILE_LOADED => Some(PlayerEvent::FileLoaded),
            MPV_EVENT_END_FILE => end_file_event(lib, event),
            MPV_EVENT_PROPERTY_CHANGE => buffering_event(event),
            _ => None,
        };
        let shutdown = event.event_id == MPV_EVENT_SHUTDOWN;
        if let Some(player_event) = translated {
            if tx.try_send(player_event).is_ok() {
                on_event();
            } else {
                tracing::warn!("player event queue full or closed; event dropped");
            }
        }
        if shutdown {
            break;
        }
    }
}

fn end_file_event(lib: &Libmpv, event: &MpvEvent) -> Option<PlayerEvent> {
    if event.data.is_null() {
        return None;
    }
    // SAFETY: for MPV_EVENT_END_FILE `data` points to an `mpv_event_end_file`
    // owned by libmpv; the mirrored prefix is read before the next wait_event.
    let end = unsafe { &*(event.data as *const MpvEventEndFile) };
    match end.reason {
        MPV_END_FILE_REASON_REDIRECT => None,
        MPV_END_FILE_REASON_ERROR => Some(PlayerEvent::EndFile {
            error: Some(error_message(lib, end.error)),
        }),
        _ => Some(PlayerEvent::EndFile { error: None }),
    }
}

fn buffering_event(event: &MpvEvent) -> Option<PlayerEvent> {
    if event.data.is_null() {
        return None;
    }
    // SAFETY: for MPV_EVENT_PROPERTY_CHANGE `data` points to an
    // `mpv_event_property` owned by libmpv.
    let property = unsafe { &*(event.data as *const MpvEventProperty) };
    if property.name.is_null() || property.format != MPV_FORMAT_FLAG || property.data.is_null() {
        return None;
    }
    // SAFETY: `name` is a NUL-terminated string owned by libmpv.
    let name = unsafe { CStr::from_ptr(property.name) };
    if name.to_bytes() != b"paused-for-cache" {
        return None;
    }
    // SAFETY: with format MPV_FORMAT_FLAG, `data` points to a C int.
    let flag = unsafe { *(property.data as *const c_int) };
    Some(PlayerEvent::Buffering(flag != 0))
}

/// Per-file options for `url`. A raw Annex B stream (`.h264`, `.hevc`: no
/// container, no timestamps) needs its format named and untimed playback;
/// every other URL plays with the defaults. These are not set as properties
/// because `demuxer-lavf-format` cannot be reset: mpv up to at least 0.38
/// takes an empty value for a format name and then fails every load.
fn url_options(url: &str) -> Option<&'static str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("h264") => Some("untimed=yes,demuxer-lavf-format=h264"),
        Some("hevc") => Some("untimed=yes,demuxer-lavf-format=hevc"),
        _ => None,
    }
}

/// `loadfile` with per-file options. mpv 0.38 (client API 2.3) inserted a
/// playlist index before the options.
fn loadfile_args<'a>(api_minor: u32, url: &'a str, options: &'a str) -> Vec<&'a str> {
    if api_minor >= 3 {
        vec!["loadfile", url, "replace", "-1", options]
    } else {
        vec!["loadfile", url, "replace", options]
    }
}

fn c_string(value: &str) -> Result<CString, MpvError> {
    CString::new(value).map_err(|_| MpvError::InvalidString(value.to_owned()))
}

pub(crate) fn error_message(lib: &Libmpv, code: c_int) -> String {
    // SAFETY: `error_string` accepts any code and returns a static string.
    let text = unsafe { (lib.api().error_string)(code) };
    if text.is_null() {
        return format!("mpv error {code}");
    }
    // SAFETY: non-null result of `mpv_error_string` is NUL-terminated and static.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

fn check(lib: &Libmpv, call: &str, code: c_int) -> Result<(), MpvError> {
    if code >= 0 {
        return Ok(());
    }
    Err(MpvError::Api {
        call: call.to_owned(),
        code,
        message: error_message(lib, code),
    })
}

/// Forces `LC_NUMERIC` to "C", exactly once per process (libmpv refuses to
/// initialise under another numeric locale: it parses and prints floats with
/// the C library).
///
/// `setlocale` is not thread-safe: it mutates process-global state that other
/// threads may read. `main` therefore calls this first thing, before any
/// thread exists; [`Mpv::new`] calls it too (library users, tests), where the
/// `Once` makes it a no-op after the first call, so concurrent callers cannot
/// race each other. Nothing else in the crate changes the locale afterwards.
pub fn init_numeric_locale() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        #[cfg(unix)]
        // SAFETY: valid NUL-terminated name. The call runs once; it is only
        // race-free if the process has no other thread reading the locale yet,
        // which is why `main` calls it before spawning anything. Callers that
        // use `Mpv` from a multi-threaded host must call this at startup.
        unsafe {
            libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
        }
    });
}

/// The current `LC_NUMERIC` locale name (diagnostics for the S0 findings).
#[cfg(unix)]
pub fn numeric_locale() -> Option<String> {
    // SAFETY: querying with a NULL locale never modifies anything.
    let current = unsafe { libc::setlocale(libc::LC_NUMERIC, std::ptr::null()) };
    if current.is_null() {
        None
    } else {
        // SAFETY: non-null result of setlocale is a NUL-terminated string.
        Some(
            unsafe { CStr::from_ptr(current) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}

#[cfg(not(unix))]
pub fn numeric_locale() -> Option<String> {
    None
}

#[cfg(test)]
mod tests;

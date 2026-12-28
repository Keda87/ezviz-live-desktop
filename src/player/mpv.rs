//! Safe wrapper around one libmpv core handle and its event thread.

use std::ffi::{CStr, CString, c_char, c_int};
use std::fmt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::loader::Libmpv;
use super::sys::{
    MPV_END_FILE_REASON_ERROR, MPV_END_FILE_REASON_REDIRECT, MPV_EVENT_COMMAND_REPLY,
    MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_LOG_MESSAGE, MPV_EVENT_NONE,
    MPV_EVENT_PLAYBACK_RESTART, MPV_EVENT_PROPERTY_CHANGE, MPV_EVENT_SHUTDOWN, MPV_FORMAT_DOUBLE,
    MPV_FORMAT_FLAG, MpvEvent, MpvEventEndFile, MpvEventLogMessage, MpvEventProperty, MpvHandle,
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

/// Seconds of already played video a recording starts with. mpv can only begin
/// at a key frame if the group of pictures after it is complete, so starting
/// right now would leave the beginning of the file undecodable. Cameras send a
/// key frame every 2 to 4 seconds.
const RECORDING_LEAD: f64 = 5.0;

/// Shortest time between two [`PlayerEvent::RecorderError`]s: a full disk makes
/// every packet fail, which would flood the event queue.
const RECORDER_ERROR_INTERVAL: Duration = Duration::from_secs(1);

/// Id of asynchronous commands whose result nobody waits for.
const UNREPORTED: u64 = u64::MAX;

/// A raw live stream without a new picture for this long counts as buffering.
const STALL: Duration = Duration::from_secs(1);

/// `time-pos` and `duration` as `f64` bits, kept by the event thread: asking
/// the core from the render thread can deadlock it (render.h, "Threading").
/// NaN while unavailable.
struct Clock {
    position: AtomicU64,
    length: AtomicU64,
    /// The file is a raw live stream, see [`url_options`].
    raw: AtomicBool,
}

impl Default for Clock {
    fn default() -> Self {
        let unknown = || AtomicU64::new(f64::NAN.to_bits());
        Self {
            position: unknown(),
            length: unknown(),
            raw: AtomicBool::new(false),
        }
    }
}

impl Clock {
    fn get(value: &AtomicU64) -> Option<f64> {
        Some(f64::from_bits(value.load(Ordering::Relaxed))).filter(|v| v.is_finite())
    }
}

/// What the application needs to know about playback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    /// The file or stream was opened and playback is starting.
    FileLoaded,
    /// The first picture is on screen (also sent again after a seek).
    PlaybackRestart,
    /// The asynchronous command `id` finished.
    CommandDone { id: u64, error: Option<String> },
    /// Something could not be written to the recording. One packet may be
    /// refused, or all from now on; the command itself still succeeds.
    RecorderError,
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
    /// A file path that is not valid Unicode; libmpv takes UTF-8 only.
    InvalidPath(PathBuf),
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
            MpvError::InvalidPath(path) => write!(f, "path is not valid Unicode: {path:?}"),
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
    clock: Arc<Clock>,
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
            check(&lib, "observe paused-for-cache", code)?;
            for name in ["time-pos", "duration"] {
                let property = c_string(name)?;
                // SAFETY: valid, initialised handle and a NUL-terminated name.
                let code = unsafe {
                    (api.observe_property)(handle.as_ptr(), 0, property.as_ptr(), MPV_FORMAT_DOUBLE)
                };
                check(&lib, &format!("observe {name}"), code)?;
            }
            // The only way to learn about write errors of a recording.
            let level = c_string("error")?;
            // SAFETY: valid, initialised handle and a NUL-terminated level.
            let code = unsafe { (api.request_log_messages)(handle.as_ptr(), level.as_ptr()) };
            check(&lib, "request log messages", code)
        })();
        if let Err(err) = setup {
            // SAFETY: valid handle, nothing else references it yet.
            unsafe { (api.terminate_destroy)(handle.as_ptr()) };
            return Err(err);
        }

        let stop = Arc::new(AtomicBool::new(false));
        let (tx, events) = sync_channel(EVENT_QUEUE_CAPACITY);
        let clock = Arc::new(Clock::default());
        let thread = {
            let (lib, stop) = (Arc::clone(&lib), Arc::clone(&stop));
            let handle = SendHandle(handle.as_ptr());
            let clock = Arc::clone(&clock);
            std::thread::Builder::new()
                .name("mpv-events".into())
                .spawn(move || event_loop(&lib, handle, &stop, &tx, &clock, &on_event))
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
            clock,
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
        let options = url_options(url);
        self.clock.raw.store(options.is_some(), Ordering::Relaxed);
        match options {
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

    /// Saves the current picture, in the resolution of the video, to `path`.
    /// Encoding takes a while, so this returns at once and
    /// [`PlayerEvent::CommandDone`] with `id` reports the result.
    pub fn screenshot(&self, id: u64, path: &Path) -> Result<(), MpvError> {
        self.command_async(id, &["screenshot-to-file", path_str(path)?, "video"])
    }

    /// Copies the stream into `path`, without encoding it again; the extension
    /// selects the container. [`PlayerEvent::CommandDone`] with `id` follows
    /// when the file is complete, after [`stop_recording`](Self::stop_recording)
    /// or the end of playback, or when it cannot be written.
    ///
    /// The file starts up to [`RECORDING_LEAD`] seconds and one group of
    /// pictures in the past, as far as the back buffer reaches.
    pub fn start_recording(&self, id: u64, path: &Path) -> Result<(), MpvError> {
        let position = Clock::get(&self.clock.position).unwrap_or(0.0);
        let start = format!("{:.3}", (position - RECORDING_LEAD).max(0.0));
        self.command_async(id, &["dump-cache", &start, "no", path_str(path)?])
    }

    /// Asynchronous as well: a synchronous command would overtake a start that
    /// is still queued, and that recording would never end.
    pub fn stop_recording(&self) -> Result<(), MpvError> {
        self.command_async(UNREPORTED, &["dump-cache", "no", "no", ""])
    }

    /// Position and length of the file, in seconds, as last reported.
    pub fn position(&self) -> Option<(f64, f64)> {
        Some((
            Clock::get(&self.clock.position)?,
            Clock::get(&self.clock.length)?,
        ))
    }

    /// Jumps to `seconds` and plays on. Does not wait for the core, so it is
    /// safe on the render thread.
    pub fn seek(&self, seconds: f64) -> Result<(), MpvError> {
        let seconds = format!("{seconds:.3}");
        self.command_async(UNREPORTED, &["seek", &seconds, "absolute+exact"])?;
        self.resume()
    }

    /// Ends a pause; `keep-open` sets one at the end of a file.
    pub fn resume(&self) -> Result<(), MpvError> {
        self.command_async(UNREPORTED, &["set", "pause", "no"])
    }

    /// Queues a command; [`PlayerEvent::CommandDone`] with `id` reports its result.
    fn command_async(&self, id: u64, args: &[&str]) -> Result<(), MpvError> {
        with_argv(args, |argv| {
            // SAFETY: valid handle; `argv` is a NULL-terminated array of
            // NUL-terminated strings, which mpv copies before returning.
            let code =
                unsafe { (self.lib.api().command_async)(self.handle.as_ptr(), id, argv.as_ptr()) };
            check(&self.lib, &format!("command {}", args[0]), code)
        })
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
        with_argv(args, |argv| {
            // SAFETY: valid handle; `argv` is a NULL-terminated array of
            // NUL-terminated strings that outlive the call.
            let code = unsafe { (self.lib.api().command)(self.handle.as_ptr(), argv.as_ptr()) };
            check(&self.lib, &format!("command {}", args[0]), code)
        })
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
    clock: &Clock,
    on_event: &dyn Fn(),
) {
    let api = lib.api();
    let send = |event| {
        if tx.try_send(event).is_ok() {
            on_event();
        } else {
            tracing::warn!("player event queue full or closed; event dropped");
        }
    };
    let mut recorder_error: Option<Instant> = None;
    let mut last_picture: Option<Instant> = None;
    let mut stalled = false;
    while !stop.load(Ordering::Acquire) {
        // SAFETY: valid handle until `Mpv::drop` joins this thread; only this
        // thread calls `wait_event`, and the returned event stays valid until
        // the next `wait_event` call.
        let event = unsafe { &*(api.wait_event)(handle.0, WAIT_SLICE_SECONDS) };
        let translated = match event.event_id {
            MPV_EVENT_NONE => None,
            MPV_EVENT_SHUTDOWN => Some(PlayerEvent::Shutdown),
            MPV_EVENT_FILE_LOADED => Some(PlayerEvent::FileLoaded),
            MPV_EVENT_PLAYBACK_RESTART => Some(PlayerEvent::PlaybackRestart),
            MPV_EVENT_LOG_MESSAGE => {
                let quiet = recorder_error.is_some_and(|at| at.elapsed() < RECORDER_ERROR_INTERVAL);
                let event = (!quiet).then(|| recorder_error_event(event)).flatten();
                if event.is_some() {
                    recorder_error = Some(Instant::now());
                }
                event
            }
            MPV_EVENT_COMMAND_REPLY if event.reply_userdata == UNREPORTED => None,
            MPV_EVENT_COMMAND_REPLY => Some(PlayerEvent::CommandDone {
                id: event.reply_userdata,
                error: (event.error < 0).then(|| error_message(lib, event.error)),
            }),
            MPV_EVENT_END_FILE => end_file_event(lib, event),
            MPV_EVENT_PROPERTY_CHANGE => {
                if let Some(position) = update_clock(clock, event) {
                    last_picture = position.is_finite().then(Instant::now);
                }
                buffering_event(event)
            }
            _ => None,
        };
        let shutdown = event.event_id == MPV_EVENT_SHUTDOWN;
        if let Some(player_event) = translated {
            send(player_event);
        }
        // Raw streams play without `paused-for-cache`, see `url_options`.
        let stalls = clock.raw.load(Ordering::Relaxed)
            && last_picture.is_some_and(|shown| shown.elapsed() >= STALL);
        if stalls != stalled {
            stalled = stalls;
            send(PlayerEvent::Buffering(stalled));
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

/// Errors of mpv's `recorder` module; everything else is not of interest.
fn recorder_error_event(event: &MpvEvent) -> Option<PlayerEvent> {
    if event.data.is_null() {
        return None;
    }
    // SAFETY: for MPV_EVENT_LOG_MESSAGE `data` points to an
    // `mpv_event_log_message` owned by libmpv until the next wait_event.
    let message = unsafe { &*(event.data as *const MpvEventLogMessage) };
    // SAFETY: both fields are NUL-terminated strings owned by libmpv.
    let (prefix, text) = unsafe { (CStr::from_ptr(message.prefix), CStr::from_ptr(message.text)) };
    if prefix.to_bytes() != b"recorder" {
        return None;
    }
    tracing::warn!(error = %text.to_string_lossy().trim_end(), "mpv recorder");
    Some(PlayerEvent::RecorderError)
}

/// Returns the new `time-pos` when it changed, NaN when it became unavailable.
fn update_clock(clock: &Clock, event: &MpvEvent) -> Option<f64> {
    if event.data.is_null() {
        return None;
    }
    // SAFETY: for MPV_EVENT_PROPERTY_CHANGE `data` points to an
    // `mpv_event_property` owned by libmpv.
    let property = unsafe { &*(event.data as *const MpvEventProperty) };
    if property.name.is_null() {
        return None;
    }
    // SAFETY: `name` is a NUL-terminated string owned by libmpv.
    let target = match unsafe { CStr::from_ptr(property.name) }.to_bytes() {
        b"time-pos" => &clock.position,
        b"duration" => &clock.length,
        _ => return None,
    };
    let value = if property.format == MPV_FORMAT_DOUBLE && !property.data.is_null() {
        // SAFETY: with format MPV_FORMAT_DOUBLE, `data` points to a double.
        unsafe { *(property.data as *const f64) }
    } else {
        f64::NAN
    };
    target.store(value.to_bits(), Ordering::Relaxed);
    std::ptr::eq(target, &clock.position).then_some(value)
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
/// container, no timestamps) needs its format named and untimed playback. It
/// is stamped with the time of arrival, or a recording of it is unreadable.
/// With these stamps mpv sees an underrun whenever a picture is a little late,
/// and by default pauses for a second to fill its cache: hence `cache-pause=no`.
/// Every other URL plays with the defaults. These are not set as properties
/// because `demuxer-lavf-format` cannot be reset: mpv up to at least 0.38
/// takes an empty value for a format name and then fails every load.
fn url_options(url: &str) -> Option<&'static str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("h264") => Some(
            "untimed=yes,cache-pause=no,demuxer-lavf-o=use_wallclock_as_timestamps=1,demuxer-lavf-format=h264",
        ),
        Some("hevc") => Some(
            "untimed=yes,cache-pause=no,demuxer-lavf-o=use_wallclock_as_timestamps=1,demuxer-lavf-format=hevc",
        ),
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

/// Calls `call` with `args` as the NULL-terminated array libmpv expects.
fn with_argv(
    args: &[&str],
    call: impl FnOnce(&[*const c_char]) -> Result<(), MpvError>,
) -> Result<(), MpvError> {
    let owned: Vec<CString> = args.iter().map(|a| c_string(a)).collect::<Result<_, _>>()?;
    let mut argv: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    call(&argv)
}

fn path_str(path: &Path) -> Result<&str, MpvError> {
    path.to_str()
        .ok_or_else(|| MpvError::InvalidPath(path.to_owned()))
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

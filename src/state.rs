//! Pure application state machine: types shared with the backend and the
//! reducer. No GUI, no threads, no I/O; time is injected.
#![forbid(unsafe_code)]

mod alarms;

pub use alarms::{AlarmWatch, POLL_INTERVAL};

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a stream may stay in `Starting` before it is declared failed.
pub const STARTUP_DEADLINE: Duration = Duration::from_secs(25);
/// A live stream without a picture for this long is started again. The stream
/// server needs up to 50 s to notice a dropped camera and reconnect (or to give
/// up); acting sooner would turn an outage it survives into a failed start.
pub const STALL_LIMIT: Duration = Duration::from_secs(60);
/// How long a [`Toast`] stays on screen.
pub const TOAST_TIME: Duration = Duration::from_secs(5);
/// Length of the recording downloaded for an alarm.
pub const CLIP_SECONDS: u8 = 30;
/// PTZ speed bounds and default (parity with the Python app).
pub const SPEED_MIN: u8 = 1;
pub const SPEED_MAX: u8 = 10;
pub const SPEED_DEFAULT: u8 = 4;

/// Indonesian status strings (parity inventory).
pub mod text {
    pub const LOADING_DEVICES: &str = "Memuat perangkat...";
    pub const READY: &str = "Siap. Pilih kamera lalu klik Start.";
    pub const NO_CAMERAS: &str = "Tidak ada kamera dengan VTM di akun ini.";
    pub const CAMERA_OFFLINE: &str = "Kamera offline.";
    pub const OPENING_STREAM: &str = "Membuka stream...";
    pub const CONNECTING: &str = "Menghubungkan ke kamera...";
    pub const PLAYING: &str = "Video tampil.";
    pub const BUFFERING: &str = "Buffering...";
    pub const STREAM_STOPPED: &str = "Stream berhenti. Lihat log.";
    pub const STREAM_TIMEOUT: &str = "Stream timeout. Lihat log.";
    pub const SCREENSHOT_SAVED: &str = "Screenshot disimpan:";
    pub const SCREENSHOT_FAILED: &str = "Screenshot gagal. Lihat log.";
    pub const RECORDING_SAVED: &str = "Rekaman disimpan:";
    pub const RECORDING_FAILED: &str = "Rekaman gagal. Lihat log.";
    pub const LOGIN_FIELDS_REQUIRED: &str = "Email dan password harus diisi.";
    pub const LOGIN_TITLE: &str = "Login EZVIZ";
    pub const LOGIN_FAILED_TITLE: &str = "Login gagal";
    pub const NOTICE_TITLE: &str = "EZVIZ";
    pub const PLAYING_CLIP: &str = "Memutar rekaman.";
    pub const CLIP_UNPLAYABLE: &str = "Rekaman tidak bisa dibuka. Unduh lagi.";
    pub const DOWNLOAD_FAILED: &str = "Unduhan rekaman gagal. Lihat log.";
    pub const CLIP_SAVED: &str = "Rekaman diunduh:";
    pub const CLIP_INCOMPLETE: &str = "Rekaman diunduh, tetapi belum utuh:";
    pub const BACK_TO_LIVE: &str = "Ke live";
    pub const MOTION_DETECTED: &str = "Gerakan terdeteksi";
}

/// A string that must never reach logs: `Debug` is redacted.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The only way to read the value; call sites are the backend.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Identifies one request/response conversation. Results whose generation is
/// not the current one are discarded (R6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Generation(pub u64);

/// One camera channel from the pagelist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub serial: String,
    pub channel: u8,
    pub label: String,
    pub online: bool,
    pub encrypted: bool,
    /// Motion detection is armed, as last known.
    pub armed: bool,
}

impl Channel {
    /// Splits the label `Name  (SERIAL chN)` into the name and `SERIAL chN`.
    pub fn label_parts(&self) -> (&str, &str) {
        let label = self.label.as_str();
        label
            .rsplit_once("  (")
            .map_or((label, ""), |(name, rest)| {
                (name, rest.strip_suffix(')').unwrap_or(rest))
            })
    }
}

/// One alarm of the selected camera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alarm {
    pub id: String,
    /// `YYYY-MM-DD HH:MM:SS`, so it sorts by time.
    pub time: String,
    /// Signed download link: whoever has it can read the picture (R7).
    pub picture: Option<Secret>,
}

/// A downloaded recording (MPEG-PS).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipFile {
    pub path: PathBuf,
    /// False when a part is missing or damaged. The camera may still have been
    /// recording, so another download can bring more.
    pub complete: bool,
}

/// The recording being downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    /// Alarm id.
    pub id: String,
    pub since: Instant,
}

/// Position and length of the playing recording, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipPosition {
    pub at: u64,
    pub length: u64,
}

/// Result of downloading the recording of an alarm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipStatus {
    Ready(ClipFile),
    Failed,
}

/// An alarm picture: a decoded thumbnail (RGBA8) and the file for the preview.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Arc<[u8]>,
    /// The decrypted image file at full size.
    pub file: Arc<[u8]>,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtzCommand {
    Up,
    Down,
    Left,
    Right,
}

impl PtzCommand {
    /// Wire name used by the EZVIZ cloud API.
    pub fn as_str(self) -> &'static str {
        match self {
            PtzCommand::Up => "UP",
            PtzCommand::Down => "DOWN",
            PtzCommand::Left => "LEFT",
            PtzCommand::Right => "RIGHT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtzAction {
    Start,
    Stop,
}

impl PtzAction {
    pub fn as_str(self) -> &'static str {
        match self {
            PtzAction::Start => "START",
            PtzAction::Stop => "STOP",
        }
    }
}

/// The eight pad directions, in reading order of the pad (row by row).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PtzDirection {
    UpLeft,
    Up,
    UpRight,
    Left,
    Right,
    DownLeft,
    Down,
    DownRight,
}

impl PtzDirection {
    pub const ALL: [PtzDirection; 8] = [
        PtzDirection::UpLeft,
        PtzDirection::Up,
        PtzDirection::UpRight,
        PtzDirection::Left,
        PtzDirection::Right,
        PtzDirection::DownLeft,
        PtzDirection::Down,
        PtzDirection::DownRight,
    ];

    /// Commands sent in order; a diagonal sends its two commands and the
    /// backend stops at the first error.
    pub fn commands(self) -> &'static [PtzCommand] {
        use PtzCommand::*;
        match self {
            PtzDirection::UpLeft => &[Up, Left],
            PtzDirection::Up => &[Up],
            PtzDirection::UpRight => &[Up, Right],
            PtzDirection::Left => &[Left],
            PtzDirection::Right => &[Right],
            PtzDirection::DownLeft => &[Down, Left],
            PtzDirection::Down => &[Down],
            PtzDirection::DownRight => &[Down, Right],
        }
    }
}

/// Requests to the backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Login {
        email: String,
        password: Secret,
    },
    SubmitMfa {
        code: Secret,
    },
    CancelLogin,
    LoadChannels,
    Ptz {
        serial: String,
        channel: u8,
        commands: &'static [PtzCommand],
        action: PtzAction,
        speed: u8,
    },
    StartStream {
        serial: String,
        channel: u8,
        decrypt: bool,
    },
    StopStream,
    LoadAlarms {
        serial: String,
        channel: u8,
    },
    LoadAlarmImage {
        serial: String,
        id: String,
        url: Secret,
    },
    /// Saves the SD card footage from the time of an alarm to a file.
    DownloadClip {
        serial: String,
        channel: u8,
        /// Camera name, for the file name.
        camera: String,
        id: String,
        /// Camera time, as [`Alarm::time`].
        time: String,
        encrypted: bool,
    },
}

/// Results from the backend. The token never appears here: the live backend
/// keeps and persists it (R7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    LoginOk,
    MfaRequired(String),
    LoginFailed(String),
    Channels(Vec<Channel>),
    ChannelsFailed(String),
    PtzFailed(String),
    StreamReady {
        url: String,
    },
    StreamFailed(String),
    StreamEnded,
    /// Newest first.
    Alarms(Vec<Alarm>),
    AlarmsFailed(String),
    /// `None`: the picture could not be downloaded or decrypted.
    AlarmImage {
        id: String,
        picture: Option<Picture>,
    },
    /// `None`: the recording could not be downloaded or saved.
    Clip {
        id: String,
        file: Option<ClipFile>,
    },
}

/// A command plus the generation of the conversation it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub generation: Generation,
    pub command: Command,
}

/// An event plus the generation of the request it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub generation: Generation,
    pub event: Event,
}

/// Events reported by the player (mpv) for the current stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    FileLoaded,
    /// The first picture is visible.
    PictureShown,
    Buffering(bool),
    EndFile {
        error: Option<String>,
    },
}

/// Outcome of a [`Effect::Screenshot`] or a recording. Files are full paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureEvent {
    ScreenshotSaved(String),
    ScreenshotFailed,
    RecordingSaved(String),
    /// The running recording could not start or broke off.
    RecordingAborted,
    /// A recording that was already ended could not be saved.
    RecordingFailed,
}

/// What the user did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// First input of the process: `has_token` tells whether a token file exists.
    Boot {
        has_token: bool,
    },
    /// The `Login ulang` button.
    Relogin,
    SubmitLogin {
        email: String,
        password: Secret,
    },
    SubmitMfa {
        code: Secret,
    },
    /// Cancel on the MFA step: the dialog stays open on the credentials step.
    CancelMfa,
    /// The login dialog was closed or cancelled.
    CloseLogin,
    SelectChannel(usize),
    SetSpeed(u8),
    /// Start/Stop button or double-click on a row.
    ToggleStream,
    TakeScreenshot,
    ToggleRecording,
    /// The joystick asks for motion; replaces any motion already running.
    PtzDrive {
        direction: PtzDirection,
        speed: u8,
    },
    PtzRelease,
    FocusLost,
    /// The window is closing.
    Close,
    DismissNotice,
    /// The sidebar tab: the alarm history, or the camera list.
    ShowHistory(bool),
    /// Fetch the recording of an alarm, by alarm id.
    DownloadClip(String),
    PlayClip(String),
    /// Jump in the playing recording, in milliseconds from its start.
    Seek(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Intent(Intent),
    Backend(Response),
    Player {
        generation: Generation,
        event: PlayerEvent,
    },
    Capture {
        generation: Generation,
        event: CaptureEvent,
    },
    /// Where the playing recording is, as reported by the player.
    ClipPosition(ClipPosition),
    /// Time passed; the deadline check uses the `now` given to [`reduce`].
    Tick,
}

/// Side effects the caller must execute, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Send(Request),
    PlayerLoad {
        generation: Generation,
        url: String,
    },
    PlayerStop,
    Screenshot {
        generation: Generation,
    },
    StartRecording {
        generation: Generation,
    },
    StopRecording,
    /// Tell the user even when the window is not looked at.
    Notify {
        title: String,
        body: String,
    },
    /// Jump to this many milliseconds into the playing file.
    PlayerSeek(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Session {
    LoggedOut,
    LoggingIn,
    MfaPending { prompt: String },
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Idle,
    Starting { deadline: Instant },
    Playing,
    Buffering,
}

/// A modal message the UI must show until dismissed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub text: String,
}

/// A short message that disappears by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub text: String,
    pub error: bool,
    until: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recording {
    since: Instant,
    /// Whole seconds since the start, updated by `Tick`.
    pub seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActivePtz {
    serial: String,
    channel: u8,
    direction: PtzDirection,
    speed: u8,
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub session: Session,
    pub stream: Stream,
    pub channels: Vec<Channel>,
    pub selected: Option<usize>,
    /// Highest PTZ speed the joystick reaches.
    pub speed: u8,
    pub status: String,
    pub login_open: bool,
    pub notice: Option<Notice>,
    pub toast: Option<Toast>,
    /// Ends with the stream at the latest.
    pub recording: Option<Recording>,
    /// Alarms of the selected camera; follows the selection on `Tick`.
    pub watch: Option<AlarmWatch>,
    /// The history tab is selected.
    pub history_open: bool,
    /// Downloaded recordings, by alarm id.
    pub clips: HashMap<String, ClipStatus>,
    /// At most one at a time.
    pub download: Option<Download>,
    /// The running "stream" is the recording of this alarm.
    pub playing_clip: Option<String>,
    pub clip_position: Option<ClipPosition>,
    /// The running stream has shown its first picture.
    picture: bool,
    /// The request that opened the live stream. The selection may have moved on
    /// since, and starting again must not switch cameras.
    live_request: Option<Command>,
    /// Since when the live stream has been waiting for a picture.
    stalled: Option<Instant>,
    /// Why video cannot play (libmpv missing); disables Start.
    video_error: Option<String>,
    ptz_active: Option<ActivePtz>,
    /// True while the login dialog was opened from `Ready` via `Relogin`:
    /// cancelling it then restores `Ready` with the channel list untouched.
    resume_ready: bool,
    next_generation: u64,
    login_gen: Option<Generation>,
    channels_gen: Option<Generation>,
    stream_gen: Option<Generation>,
    ptz_gen: Generation,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self {
            session: Session::LoggedOut,
            stream: Stream::Idle,
            channels: Vec::new(),
            selected: None,
            speed: SPEED_DEFAULT,
            status: text::LOADING_DEVICES.to_owned(),
            login_open: false,
            notice: None,
            toast: None,
            recording: None,
            watch: None,
            history_open: false,
            clips: HashMap::new(),
            download: None,
            playing_clip: None,
            clip_position: None,
            picture: false,
            live_request: None,
            stalled: None,
            video_error: None,
            ptz_active: None,
            resume_ready: false,
            next_generation: 2,
            login_gen: None,
            channels_gen: None,
            stream_gen: None,
            ptz_gen: Generation(1),
        }
    }

    pub fn selected_channel(&self) -> Option<&Channel> {
        self.selected.and_then(|i| self.channels.get(i))
    }

    pub fn stream_running(&self) -> bool {
        self.stream != Stream::Idle
    }

    /// Names the running stream or recording: each start gets a new one.
    pub fn stream_generation(&self) -> Option<Generation> {
        self.stream_gen
    }

    /// Label of the Start/Stop button.
    pub fn toggle_label(&self) -> &'static str {
        if self.playing_clip.is_some() {
            text::BACK_TO_LIVE
        } else if self.stream_running() {
            "Stop"
        } else {
            "Start"
        }
    }

    /// The button is enabled when a stream runs or a camera is selected.
    pub fn toggle_enabled(&self) -> bool {
        self.stream_running() || (self.selected_channel().is_some() && self.video_error.is_none())
    }

    /// Records that video cannot play and shows `reason` in the status line.
    /// Login, the channel list and PTZ keep working; Start is disabled.
    pub fn set_video_unavailable(&mut self, reason: &str) {
        self.video_error = Some(reason.to_owned());
        self.set_status(reason);
    }

    /// Screenshots and recordings need a picture.
    pub fn capture_enabled(&self) -> bool {
        self.picture && matches!(self.stream, Stream::Playing | Stream::Buffering)
    }

    /// PTZ buttons work only with a session and a selected camera.
    pub fn ptz_enabled(&self) -> bool {
        self.session == Session::Ready && self.selected_channel().is_some()
    }

    /// True while a START has been sent and its STOP is still owed.
    pub fn ptz_held(&self) -> bool {
        self.ptz_active.is_some()
    }

    /// The instant at which `Tick` will change the state, if any.
    pub fn next_deadline(&self) -> Option<Instant> {
        let startup = match self.stream {
            Stream::Starting { deadline } => Some(deadline),
            _ => None,
        };
        let stall = self.stalled.map(|since| since + STALL_LIMIT);
        let toast = self.toast.as_ref().map(|toast| toast.until);
        let second = self
            .recording
            .map(|r| r.since + Duration::from_secs(r.seconds + 1));
        let poll = self.watch.as_ref().map(AlarmWatch::next_poll);
        [startup, stall, toast, second, poll]
            .into_iter()
            .flatten()
            .min()
    }

    fn issue(&mut self) -> Generation {
        let generation = Generation(self.next_generation);
        self.next_generation += 1;
        generation
    }

    fn set_status(&mut self, status: &str) {
        self.status.clear();
        self.status.push_str(status);
    }

    // PTZ safety rule: every START that is still active gets its STOP.
    fn flush_ptz(&mut self, fx: &mut Vec<Effect>) {
        if let Some(active) = self.ptz_active.take() {
            fx.push(Effect::Send(Request {
                generation: self.ptz_gen,
                command: Command::Ptz {
                    serial: active.serial,
                    channel: active.channel,
                    commands: active.direction.commands(),
                    action: PtzAction::Stop,
                    speed: active.speed,
                },
            }));
        }
    }

    /// Stops the stream if one exists: one `StopStream` per `StartStream`.
    /// `status` replaces the status line when given.
    fn end_stream(&mut self, status: Option<&str>, fx: &mut Vec<Effect>) {
        if self.stream == Stream::Idle {
            return;
        }
        self.flush_ptz(fx);
        self.stream = Stream::Idle;
        self.playing_clip = None;
        self.clip_position = None;
        self.picture = false;
        self.live_request = None;
        self.stalled = None;
        if self.recording.take().is_some() {
            fx.push(Effect::StopRecording);
        }
        fx.push(Effect::PlayerStop);
        if let Some(generation) = self.stream_gen.take() {
            fx.push(Effect::Send(Request {
                generation,
                command: Command::StopStream,
            }));
        }
        if let Some(status) = status {
            self.set_status(status);
        }
    }

    fn cancel_login_worker(&mut self, fx: &mut Vec<Effect>) {
        if let Some(generation) = self.login_gen.take() {
            fx.push(Effect::Send(Request {
                generation,
                command: Command::CancelLogin,
            }));
        }
    }

    fn begin_channel_load(&mut self, fx: &mut Vec<Effect>) {
        self.flush_ptz(fx);
        self.channels.clear();
        self.selected = None;
        self.set_status(text::LOADING_DEVICES);
        let generation = self.issue();
        self.channels_gen = Some(generation);
        fx.push(Effect::Send(Request {
            generation,
            command: Command::LoadChannels,
        }));
    }

    fn on_intent(&mut self, intent: Intent, now: Instant, fx: &mut Vec<Effect>) {
        match intent {
            Intent::Boot { has_token } => {
                if has_token {
                    self.session = Session::Ready;
                    self.begin_channel_load(fx);
                } else {
                    self.login_open = true;
                }
            }
            Intent::Relogin => match self.session {
                Session::Ready => {
                    self.flush_ptz(fx);
                    self.end_stream(None, fx);
                    self.session = Session::LoggedOut;
                    self.login_open = true;
                    self.resume_ready = true;
                }
                Session::LoggedOut if !self.login_open => self.login_open = true,
                _ => {}
            },
            Intent::SubmitLogin { email, password } => {
                if self.session != Session::LoggedOut || !self.login_open {
                    return;
                }
                let email = email.trim().to_owned();
                if email.is_empty() || password.expose().is_empty() {
                    self.notice = Some(Notice {
                        title: text::LOGIN_TITLE.to_owned(),
                        text: text::LOGIN_FIELDS_REQUIRED.to_owned(),
                    });
                    return;
                }
                let generation = self.issue();
                self.login_gen = Some(generation);
                self.session = Session::LoggingIn;
                fx.push(Effect::Send(Request {
                    generation,
                    command: Command::Login { email, password },
                }));
            }
            Intent::SubmitMfa { code } => {
                let Some(generation) = self.login_gen else {
                    return;
                };
                let code = Secret::new(code.expose().trim());
                if !matches!(self.session, Session::MfaPending { .. }) || code.expose().is_empty() {
                    return;
                }
                self.session = Session::LoggingIn;
                fx.push(Effect::Send(Request {
                    generation,
                    command: Command::SubmitMfa { code },
                }));
            }
            Intent::CancelMfa => {
                if matches!(self.session, Session::MfaPending { .. }) {
                    self.cancel_login_worker(fx);
                    self.session = Session::LoggedOut;
                }
            }
            Intent::CloseLogin => {
                if !self.login_open {
                    return;
                }
                self.cancel_login_worker(fx);
                self.login_open = false;
                self.session = if self.resume_ready {
                    Session::Ready
                } else {
                    Session::LoggedOut
                };
                self.resume_ready = false;
            }
            Intent::SelectChannel(index) => {
                if index < self.channels.len() && self.selected != Some(index) {
                    self.flush_ptz(fx);
                    self.selected = Some(index);
                }
            }
            Intent::SetSpeed(speed) => self.speed = speed.clamp(SPEED_MIN, SPEED_MAX),
            Intent::ToggleStream => {
                if self.playing_clip.is_some() {
                    self.end_stream(None, fx);
                    self.start_stream(now, fx);
                } else if self.stream_running() {
                    self.end_stream(None, fx);
                } else {
                    self.start_stream(now, fx);
                }
            }
            Intent::TakeScreenshot => {
                if let Some(generation) = self.stream_gen
                    && self.capture_enabled()
                {
                    fx.push(Effect::Screenshot { generation });
                }
            }
            Intent::ToggleRecording => {
                if self.recording.take().is_some() {
                    fx.push(Effect::StopRecording);
                } else if let Some(generation) = self.stream_gen
                    && self.capture_enabled()
                {
                    self.recording = Some(Recording {
                        since: now,
                        seconds: 0,
                    });
                    fx.push(Effect::StartRecording { generation });
                }
            }
            Intent::PtzDrive { direction, speed } => {
                let speed = speed.clamp(SPEED_MIN, SPEED_MAX);
                if self.session != Session::Ready {
                    return;
                }
                let Some(channel) = self.selected_channel() else {
                    return;
                };
                let (serial, number) = (channel.serial.clone(), channel.channel);
                self.flush_ptz(fx);
                fx.push(Effect::Send(Request {
                    generation: self.ptz_gen,
                    command: Command::Ptz {
                        serial: serial.clone(),
                        channel: number,
                        commands: direction.commands(),
                        action: PtzAction::Start,
                        speed,
                    },
                }));
                self.ptz_active = Some(ActivePtz {
                    serial,
                    channel: number,
                    direction,
                    speed,
                });
            }
            Intent::PtzRelease | Intent::FocusLost => self.flush_ptz(fx),
            Intent::Close => {
                self.flush_ptz(fx);
                self.cancel_login_worker(fx);
                self.end_stream(None, fx);
            }
            Intent::DismissNotice => self.notice = None,
            Intent::ShowHistory(shown) => {
                self.history_open = shown;
                self.next_picture(now, fx);
            }
            Intent::DownloadClip(id) => self.download_clip(id, now, fx),
            Intent::PlayClip(id) => self.play_clip(id, now, fx),
            Intent::Seek(to) => {
                if let Some(position) = &mut self.clip_position {
                    position.at = to.min(position.length);
                    fx.push(Effect::PlayerSeek(position.at));
                }
            }
        }
    }

    fn start_stream(&mut self, now: Instant, fx: &mut Vec<Effect>) {
        if self.session != Session::Ready {
            return;
        }
        if let Some(reason) = self.video_error.clone() {
            self.set_status(&reason);
            return;
        }
        let Some(channel) = self.selected_channel() else {
            return;
        };
        if !channel.online {
            self.set_status(text::CAMERA_OFFLINE);
            return;
        }
        let command = Command::StartStream {
            serial: channel.serial.clone(),
            channel: channel.channel,
            decrypt: channel.encrypted,
        };
        self.open_stream(command, now, fx);
    }

    fn open_stream(&mut self, command: Command, now: Instant, fx: &mut Vec<Effect>) {
        let generation = self.issue();
        self.live_request = Some(command.clone());
        self.stream_gen = Some(generation);
        self.stream = Stream::Starting {
            deadline: now + STARTUP_DEADLINE,
        };
        self.set_status(text::OPENING_STREAM);
        fx.push(Effect::Send(Request {
            generation,
            command,
        }));
    }

    fn on_response(&mut self, response: Response, now: Instant, fx: &mut Vec<Effect>) {
        let Response { generation, event } = response;
        let current = |slot: Option<Generation>| slot == Some(generation);
        match event {
            Event::MfaRequired(prompt) => {
                if current(self.login_gen) && self.session == Session::LoggingIn {
                    self.session = Session::MfaPending { prompt };
                }
            }
            Event::LoginOk => {
                if current(self.login_gen) && self.session == Session::LoggingIn {
                    self.login_gen = None;
                    self.session = Session::Ready;
                    self.login_open = false;
                    self.resume_ready = false;
                    // A new token means a new PTZ conversation: late errors
                    // of the previous one are stale.
                    self.ptz_gen = self.issue();
                    self.clips.clear();
                    self.download = None;
                    self.begin_channel_load(fx);
                }
            }
            Event::LoginFailed(message) => {
                if current(self.login_gen) && self.session == Session::LoggingIn {
                    self.login_gen = None;
                    self.session = Session::LoggedOut;
                    self.notice = Some(Notice {
                        title: text::LOGIN_FAILED_TITLE.to_owned(),
                        text: message,
                    });
                }
            }
            Event::Channels(channels) => {
                if current(self.channels_gen) {
                    self.channels_gen = None;
                    self.flush_ptz(fx);
                    self.selected = if channels.is_empty() { None } else { Some(0) };
                    let status = match (&self.video_error, channels.is_empty()) {
                        (_, true) => text::NO_CAMERAS.to_owned(),
                        (Some(reason), false) => reason.clone(),
                        (None, false) => text::READY.to_owned(),
                    };
                    self.set_status(&status);
                    self.channels = channels;
                }
            }
            Event::ChannelsFailed(message) => {
                if current(self.channels_gen) {
                    self.channels_gen = None;
                    let text = format!("Gagal memuat perangkat: {message}");
                    self.notice = Some(Notice {
                        title: text::NOTICE_TITLE.to_owned(),
                        text: format!("{text}\nCoba login ulang."),
                    });
                    self.status = text;
                }
            }
            Event::PtzFailed(message) => {
                if generation == self.ptz_gen {
                    self.status = format!("PTZ gagal: {message}");
                }
            }
            Event::StreamReady { url } => {
                if current(self.stream_gen) && matches!(self.stream, Stream::Starting { .. }) {
                    self.set_status(text::CONNECTING);
                    fx.push(Effect::PlayerLoad { generation, url });
                }
            }
            Event::StreamFailed(message) => {
                if current(self.stream_gen) {
                    let status = if message.is_empty() {
                        text::STREAM_STOPPED
                    } else {
                        &message
                    };
                    self.end_stream(Some(status), fx);
                }
            }
            Event::StreamEnded => {
                if current(self.stream_gen) {
                    self.end_stream(Some(text::STREAM_STOPPED), fx);
                }
            }
            Event::Alarms(alarms) => self.on_alarms(generation, alarms, now, fx),
            Event::AlarmsFailed(_) => self.on_alarms_failed(generation, now),
            Event::AlarmImage { id, picture } => {
                self.on_alarm_image(generation, id, picture, now, fx);
            }
            Event::Clip { id, file } => {
                if generation == self.ptz_gen {
                    self.on_clip(id, file, now);
                }
            }
        }
    }

    fn on_player(
        &mut self,
        generation: Generation,
        event: PlayerEvent,
        now: Instant,
        fx: &mut Vec<Effect>,
    ) {
        if self.stream_gen != Some(generation) {
            return;
        }
        if event == PlayerEvent::PictureShown {
            self.picture = true;
            if self.stream == Stream::Playing {
                self.stalled = None;
            }
            return;
        }
        if let (PlayerEvent::EndFile { error: Some(_) }, Some(id)) = (&event, &self.playing_clip) {
            // Moved, deleted or damaged: let the user download it again.
            self.clips.remove(id);
            self.end_stream(Some(text::CLIP_UNPLAYABLE), fx);
            return;
        }
        // A recording has nothing to reconnect to.
        let live = self.playing_clip.is_none();
        match (event, self.stream) {
            (PlayerEvent::FileLoaded, Stream::Starting { .. }) => {
                self.stream = Stream::Playing;
                self.stalled = live.then_some(now);
                self.set_status(text::PLAYING);
            }
            (PlayerEvent::Buffering(true), Stream::Playing) => {
                self.stream = Stream::Buffering;
                if live {
                    self.stalled.get_or_insert(now);
                }
                self.set_status(text::BUFFERING);
            }
            (PlayerEvent::Buffering(false), Stream::Buffering) => {
                self.stream = Stream::Playing;
                self.stalled = None;
                self.set_status(text::PLAYING);
            }
            (PlayerEvent::EndFile { error: Some(_) }, Stream::Starting { .. })
            | (PlayerEvent::EndFile { .. }, Stream::Playing | Stream::Buffering) => {
                self.end_stream(Some(text::STREAM_STOPPED), fx);
            }
            _ => {}
        }
    }

    /// Results count even when their stream has ended: the file exists.
    fn on_capture(&mut self, generation: Generation, event: CaptureEvent, now: Instant) {
        let (text, error) = match event {
            CaptureEvent::ScreenshotSaved(file) => {
                (format!("{} {file}", text::SCREENSHOT_SAVED), false)
            }
            CaptureEvent::RecordingSaved(file) => {
                (format!("{} {file}", text::RECORDING_SAVED), false)
            }
            CaptureEvent::ScreenshotFailed => (text::SCREENSHOT_FAILED.to_owned(), true),
            CaptureEvent::RecordingFailed => (text::RECORDING_FAILED.to_owned(), true),
            CaptureEvent::RecordingAborted => {
                if self.stream_gen == Some(generation) {
                    self.recording = None;
                }
                (text::RECORDING_FAILED.to_owned(), true)
            }
        };
        self.toast = Some(Toast {
            text,
            error,
            until: now + TOAST_TIME,
        });
    }

    fn on_tick(&mut self, now: Instant, fx: &mut Vec<Effect>) {
        self.tick_alarms(now, fx);
        if let Stream::Starting { deadline } = self.stream
            && now >= deadline
        {
            self.end_stream(Some(text::STREAM_TIMEOUT), fx);
        }
        if self.stalled.is_some_and(|since| now >= since + STALL_LIMIT)
            && let Some(command) = self.live_request.take()
        {
            self.end_stream(None, fx);
            self.open_stream(command, now, fx);
        }
        if self.toast.as_ref().is_some_and(|toast| now >= toast.until) {
            self.toast = None;
        }
        if let Some(recording) = &mut self.recording {
            recording.seconds = now.saturating_duration_since(recording.since).as_secs();
        }
    }
}

/// Applies one input and returns the effects to execute, in order.
pub fn reduce(state: &mut AppState, input: Input, now: Instant) -> Vec<Effect> {
    let mut fx = Vec::new();
    match input {
        Input::Intent(intent) => state.on_intent(intent, now, &mut fx),
        Input::Backend(response) => state.on_response(response, now, &mut fx),
        Input::Player { generation, event } => {
            state.on_player(generation, event, now, &mut fx);
        }
        Input::Capture { generation, event } => state.on_capture(generation, event, now),
        Input::ClipPosition(position) => {
            if state.playing_clip.is_some() {
                state.clip_position = Some(position);
            }
        }
        Input::Tick => state.on_tick(now, &mut fx),
    }
    fx
}

#[cfg(test)]
mod tests;

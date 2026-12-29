//! The `eframe::App`: `logic` drains backend events and runs the reducer,
//! `ui` draws and turns widget results into intents.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::error::Error;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use egui::{CentralPanel, Frame, Margin, Panel, ViewportCommand};

use crate::backend::Backend;
use crate::buffering::Debounce;
use crate::capture;
use crate::player::mpv::PlayerEvent as MpvEvent;
use crate::player::video::VideoPlayer;
use crate::screenshot;
use crate::state::{
    AppState, CaptureEvent, ClipPosition, Effect, Event, Generation, Input, Intent, PlayerEvent,
    Response, Session, Stream, reduce,
};
use crate::ui::history::History;
use crate::ui::login::{self, LoginForm};
use crate::ui::overlay::Overlay;
use crate::ui::sidebar::{self, SidebarView};
use crate::ui::{theme, video};

/// Shows a system notification: title and body. Must not block.
pub type Notify = Box<dyn Fn(String, String)>;

/// How often the seek bar follows a playing recording.
const POSITION_INTERVAL: Duration = Duration::from_millis(200);

/// Frames rendered before a screenshot is requested, so layout has settled.
const SCREENSHOT_MIN_FRAMES: u32 = 8;
/// Frames after which a screenshot is taken even when no channel arrived.
const SCREENSHOT_MAX_FRAMES: u32 = 600;

struct ScreenshotJob {
    path: PathBuf,
    frames: u32,
    /// Frames seen while the stream was playing (only used with a player).
    playing_frames: u32,
    started: bool,
    requested: bool,
}

/// Frames of live video required before a screenshot when a player is attached.
const SCREENSHOT_PLAYING_FRAMES: u32 = 45;

/// How long a recording may stop growing after a write error before it counts
/// as broken. A single refused packet does not end it.
const RECORDER_GRACE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Capture {
    Screenshot,
    Recording,
}

/// A file the player is still writing; `id` names its command.
struct PendingFile {
    id: u64,
    kind: Capture,
    generation: Generation,
    path: PathBuf,
    /// Size and time of a write error the file has not outgrown yet.
    write_error: Option<(u64, Instant)>,
}

impl PendingFile {
    /// True when nothing was written since a write error.
    fn stuck(&self) -> bool {
        self.write_error
            .is_some_and(|(size, _)| capture::size(&self.path) <= size)
    }
}

/// Files being written by the player.
#[derive(Default)]
struct Captures {
    dir: Option<PathBuf>,
    next_id: u64,
    pending: Vec<PendingFile>,
    /// The recording that has not been ended yet.
    recording: Option<u64>,
}

pub struct App {
    state: AppState,
    /// `None` only after `on_exit` dropped (and joined) the backend.
    backend: Option<Box<dyn Backend>>,
    overlay: Overlay,
    /// Name of the camera that is streaming (the selection may move on).
    live_name: String,
    form: LoginForm,
    focused: bool,
    screenshot: Option<ScreenshotJob>,
    /// `None`: no libmpv (D0 stub answers `PlayerLoad` itself).
    player: Option<VideoPlayer>,
    /// Plays instead of `mock://` URLs, so the mock backend shows real video.
    mock_source: Option<String>,
    player_generation: Option<Generation>,
    captures: Captures,
    notifier: Option<Notify>,
    /// A message for each notification the user clicked.
    clicks: Option<Receiver<()>>,
    history: History,
    buffering: Debounce,
    video_rect: Option<egui::Rect>,
}

impl App {
    /// Creates the app and feeds it the `Boot` intent.
    pub fn new(backend: Box<dyn Backend>, has_token: bool, now: Instant) -> Self {
        let mut app = Self {
            state: AppState::new(),
            backend: Some(backend),
            overlay: Overlay::default(),
            live_name: String::new(),
            form: LoginForm::default(),
            focused: true,
            screenshot: None,
            player: None,
            mock_source: None,
            player_generation: None,
            captures: Captures::default(),
            notifier: None,
            clicks: None,
            history: History::default(),
            buffering: Debounce::default(),
            video_rect: None,
        };
        app.dispatch(Input::Intent(Intent::Boot { has_token }), now);
        app
    }

    /// Attaches the real player. `mock_source` replaces `mock://` URLs.
    pub fn set_player(&mut self, player: VideoPlayer, mock_source: Option<String>) {
        self.player = Some(player);
        self.mock_source = mock_source;
    }

    /// Without this call new motion is only shown in the window.
    pub fn set_notifier(&mut self, notifier: Notify) {
        self.notifier = Some(notifier);
    }

    /// Each message brings the window to the front with the alarm history.
    pub fn set_notification_clicks(&mut self, clicks: Receiver<()>) {
        self.clicks = Some(clicks);
    }

    /// Without this call every screenshot and recording fails.
    pub fn set_captures_dir(&mut self, dir: PathBuf) {
        self.captures.dir = Some(dir);
    }

    /// Records that video cannot play (e.g. libmpv is missing): Start is
    /// disabled and `reason` is shown. Without this call and without a
    /// player, `PlayerLoad` is answered with a stub `FileLoaded`, for
    /// headless composition only.
    pub fn set_video_unavailable(&mut self, reason: &str) {
        self.state.set_video_unavailable(reason);
    }

    /// Takes a screenshot once the channel list is visible, saves it to
    /// `path` and closes the window.
    pub fn screenshot_to(&mut self, path: PathBuf) {
        self.screenshot = Some(ScreenshotJob {
            path,
            frames: 0,
            playing_frames: 0,
            started: false,
            requested: false,
        });
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    pub fn form(&self) -> &LoginForm {
        &self.form
    }

    /// Runs `input` and everything it causes. Effects are executed in order;
    /// the D0 player stub answers `PlayerLoad` with `FileLoaded` at once.
    pub fn dispatch(&mut self, input: Input, now: Instant) {
        let mut queue = VecDeque::from([input]);
        while let Some(input) = queue.pop_front() {
            let stream = self.state.stream_generation();
            let was_running = self.state.stream_running();
            let was_held = self.state.ptz_held();
            let released = matches!(input, Input::Intent(Intent::PtzRelease));
            let focus_lost = matches!(input, Input::Intent(Intent::FocusLost));
            let tick = matches!(input, Input::Tick);
            let effects = reduce(&mut self.state, input, now);
            // A STOP the joystick did not ask for must not be undone by it.
            if focus_lost || (was_held && !released && !self.state.ptz_held()) {
                self.overlay.pad.cancel();
            }
            let started = self.state.stream_running() && self.state.stream_generation() != stream;
            if tick && was_running && !self.state.stream_running() {
                tracing::warn!("the stream did not start in time");
            }
            if started && tick {
                // The same camera again, whatever is selected by now.
                tracing::warn!("no picture for too long; starting the stream again");
            } else if started && let Some(channel) = self.state.selected_channel() {
                channel.label_parts().0.clone_into(&mut self.live_name);
            }
            for effect in effects {
                match effect {
                    Effect::Send(request) => {
                        if let Some(backend) = self.backend.as_mut() {
                            backend.send(request);
                        }
                    }
                    Effect::PlayerLoad { generation, url } => {
                        let Some(player) = &self.player else {
                            // No libmpv: pretend the file loaded.
                            queue.push_back(Input::Player {
                                generation,
                                event: PlayerEvent::FileLoaded,
                            });
                            continue;
                        };
                        self.player_generation = Some(generation);
                        self.buffering = Debounce::default();
                        let url = match (&self.mock_source, url.starts_with("mock://")) {
                            (Some(source), true) => source.clone(),
                            _ => url,
                        };
                        if let Err(error) = player.load(&url) {
                            tracing::warn!(%error, "player load failed");
                            queue.push_back(Input::Player {
                                generation,
                                event: PlayerEvent::EndFile {
                                    error: Some(error.to_string()),
                                },
                            });
                        }
                    }
                    Effect::PlayerSeek(to) => {
                        if let Some(player) = &self.player {
                            player.seek(to as f64 / 1000.0);
                        }
                    }
                    Effect::Notify { title, body } => {
                        if let Some(notify) = &self.notifier {
                            notify(title, body);
                        }
                    }
                    Effect::PlayerStop => {
                        if let Some(player) = &self.player {
                            player.stop();
                        }
                    }
                    Effect::Screenshot { generation } => {
                        if let Err(error) = self.start_capture(Capture::Screenshot, generation) {
                            tracing::warn!(%error, "cannot take a screenshot");
                            queue.push_back(Input::Capture {
                                generation,
                                event: CaptureEvent::ScreenshotFailed,
                            });
                        }
                    }
                    Effect::StartRecording { generation } => {
                        if let Err(error) = self.start_capture(Capture::Recording, generation) {
                            tracing::warn!(%error, "cannot start recording");
                            queue.push_back(Input::Capture {
                                generation,
                                event: CaptureEvent::RecordingAborted,
                            });
                        }
                    }
                    Effect::StopRecording => {
                        if self.captures.recording.take().is_some()
                            && let Some(player) = &self.player
                        {
                            player.stop_recording();
                        }
                    }
                }
            }
        }
    }

    fn start_capture(
        &mut self,
        kind: Capture,
        generation: Generation,
    ) -> Result<(), Box<dyn Error>> {
        let player = self.player.as_ref().ok_or("no player")?;
        let captures = &mut self.captures;
        let dir = captures.dir.as_ref().ok_or("no captures directory")?;
        let extension = match kind {
            Capture::Screenshot => "png",
            // Unlike MP4 it stays readable when the app dies while recording.
            Capture::Recording => "mkv",
        };
        let path = capture::reserve(dir, &self.live_name, &capture::timestamp(), extension)?;
        let id = captures.next_id;
        captures.next_id += 1;
        let started = match kind {
            Capture::Screenshot => player.screenshot(id, &path),
            Capture::Recording => player.start_recording(id, &path),
        };
        if let Err(error) = started {
            capture::discard_empty(&path);
            return Err(error.into());
        }
        if kind == Capture::Recording {
            captures.recording = Some(id);
        }
        captures.pending.push(PendingFile {
            id,
            kind,
            generation,
            path,
            write_error: None,
        });
        Ok(())
    }

    /// The player finished command `id`: tells the user about its file.
    fn finish_capture(&mut self, id: u64, error: Option<String>, now: Instant) {
        let captures = &mut self.captures;
        let Some(index) = captures.pending.iter().position(|file| file.id == id) else {
            return;
        };
        let file = captures.pending.swap_remove(index);
        let shown = file.path.display().to_string();
        let saved = error.is_none() && !file.stuck() && capture::has_media(&file.path);
        if saved {
            tracing::info!(path = %shown, "capture saved");
        } else {
            tracing::warn!(path = %shown, ?error, "capture failed");
            capture::discard_empty(&file.path);
        }
        let event = match (file.kind, saved) {
            (Capture::Screenshot, true) => CaptureEvent::ScreenshotSaved(shown),
            (Capture::Screenshot, false) => CaptureEvent::ScreenshotFailed,
            (Capture::Recording, true) => CaptureEvent::RecordingSaved(shown),
            (Capture::Recording, false) if captures.recording == Some(id) => {
                captures.recording = None;
                CaptureEvent::RecordingAborted
            }
            (Capture::Recording, false) => CaptureEvent::RecordingFailed,
        };
        let generation = file.generation;
        self.dispatch(Input::Capture { generation, event }, now);
    }

    /// Notes a write error of the recording in progress.
    fn on_recorder_error(&mut self, now: Instant) {
        let pending = &mut self.captures.pending;
        if let Some(file) = pending.iter_mut().find(|f| f.kind == Capture::Recording) {
            let size = capture::size(&file.path);
            file.write_error.get_or_insert((size, now));
        }
    }

    /// Ends a recording that stopped growing after a write error, such as a
    /// full disk: mpv would go on without saving anything.
    fn check_recording(&mut self, ctx: &egui::Context, now: Instant) {
        let captures = &mut self.captures;
        let Some(id) = captures.recording else {
            return;
        };
        let Some(file) = captures.pending.iter_mut().find(|file| file.id == id) else {
            return;
        };
        let Some((_, since)) = file.write_error else {
            return;
        };
        let waited = now.saturating_duration_since(since);
        if waited < RECORDER_GRACE {
            ctx.request_repaint_after(RECORDER_GRACE - waited);
            return;
        }
        if !file.stuck() {
            file.write_error = None;
            return;
        }
        tracing::warn!(path = %file.path.display(), "recording broke off");
        let generation = file.generation;
        captures.recording = None;
        if let Some(player) = &self.player {
            player.stop_recording();
        }
        let event = CaptureEvent::RecordingAborted;
        self.dispatch(Input::Capture { generation, event }, now);
    }

    /// `App::logic`: drain the backend, detect focus loss, tick the deadline.
    pub fn logic(&mut self, ctx: &egui::Context, now: Instant) {
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if self.focused && !focused {
            self.dispatch(Input::Intent(Intent::FocusLost), now);
        }
        self.focused = focused;

        if self.clicks.as_ref().is_some_and(|c| c.try_recv().is_ok()) {
            tracing::info!("notification clicked");
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            self.overlay.sidebar_visible = true;
            self.dispatch(Input::Intent(Intent::ShowHistory(true)), now);
        }

        let responses = self.backend.as_mut().map(|b| b.poll()).unwrap_or_default();
        for response in responses {
            log_failure(&response);
            self.dispatch(Input::Backend(response), now);
        }
        self.poll_player(now);
        self.poll_position(ctx, now);
        self.check_recording(ctx, now);
        if let Some(wait) = self.buffering.wait(now) {
            ctx.request_repaint_after(wait);
        }
        self.dispatch(Input::Tick, now);
        if let Some(deadline) = self.state.next_deadline() {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
        }
    }

    /// Moves libmpv events into the reducer, tagged with the load generation.
    fn poll_player(&mut self, now: Instant) {
        let Some(generation) = self.player_generation else {
            return;
        };
        let mut events = Vec::new();
        while let Some(event) = self.player.as_ref().and_then(VideoPlayer::poll) {
            events.push(match event {
                MpvEvent::FileLoaded => PlayerEvent::FileLoaded,
                MpvEvent::PlaybackRestart => PlayerEvent::PictureShown,
                MpvEvent::CommandDone { id, error } => {
                    self.finish_capture(id, error, now);
                    continue;
                }
                MpvEvent::RecorderError => {
                    self.on_recorder_error(now);
                    continue;
                }
                MpvEvent::Buffering(on) => match self.buffering.set(on, now) {
                    Some(on) => stall_event(on),
                    None => continue,
                },
                MpvEvent::EndFile { error } => {
                    match &error {
                        Some(error) => tracing::warn!(%error, "playback failed"),
                        None => tracing::info!("playback ended"),
                    }
                    PlayerEvent::EndFile { error }
                }
                MpvEvent::Shutdown => continue,
            });
        }
        events.extend(self.buffering.tick(now).map(stall_event));
        for event in events {
            self.dispatch(Input::Player { generation, event }, now);
        }
    }

    /// Feeds the seek bar while a recording plays.
    fn poll_position(&mut self, ctx: &egui::Context, now: Instant) {
        if self.state.playing_clip.is_none() {
            return;
        }
        ctx.request_repaint_after(POSITION_INTERVAL);
        // Until the file is loaded the player still reports the live stream.
        if !matches!(self.state.stream, Stream::Playing | Stream::Buffering) {
            return;
        }
        let Some((at, length)) = self.player.as_ref().and_then(VideoPlayer::position) else {
            return;
        };
        let millis = |seconds: f64| (seconds.max(0.0) * 1000.0) as u64;
        let position = ClipPosition {
            at: millis(at),
            length: millis(length),
        };
        self.dispatch(Input::ClipPosition(position), now);
    }

    /// Paints the video into the rectangle that `draw` recorded.
    fn paint_video(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let (Some(rect), Some(player)) = (self.video_rect, self.player.as_mut()) else {
            return;
        };
        if matches!(self.state.stream, Stream::Idle) {
            return;
        }
        let ppp = ui.ctx().pixels_per_point();
        let width = (rect.width() * ppp).round() as u32;
        let height = (rect.height() * ppp).round() as u32;
        if let Some(id) = player.texture(frame, width, height) {
            egui::Image::new(egui::load::SizedTexture::new(id, rect.size())).paint_at(ui, rect);
        }
    }

    /// `App::ui`: draw everything, then apply the intents it produced.
    pub fn draw(&mut self, ui: &mut egui::Ui, now: Instant) {
        let mut intents = Vec::new();
        if self.overlay.sidebar_visible {
            Panel::left("sidebar")
                .exact_size(theme::SIDEBAR_WIDTH)
                .resizable(false)
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(theme::PANEL)
                        .inner_margin(Margin::same(theme::PANEL_PADDING)),
                )
                .show(ui, |ui| {
                    let view = SidebarView::from_state(&self.state);
                    let history = &mut self.history;
                    let state = &self.state;
                    intents.extend(sidebar::show(ui, &view, |ui| history.show(ui, state)));
                });
        }
        let video_rect = CentralPanel::default()
            .frame(Frame::NONE)
            .show(ui, video::show)
            .inner;
        self.video_rect = Some(video_rect);

        let ctx = ui.ctx().clone();
        intents.extend(
            self.overlay
                .show(&ctx, video_rect, &self.state, &self.live_name),
        );
        if self.state.login_open {
            let step = login::step_of(&self.state.session);
            intents.extend(login::show(&ctx, &mut self.form, step));
        }
        intents.extend(self.history.show_preview(&ctx, &self.state, now));
        if let Some(notice) = &self.state.notice {
            intents.extend(login::show_notice(&ctx, notice));
        }
        for intent in intents {
            self.dispatch(Input::Intent(intent), now);
        }
        self.drive_screenshot(&ctx, now);
    }

    fn drive_screenshot(&mut self, ctx: &egui::Context, now: Instant) {
        let has_player = self.player.is_some();
        let loaded = !self.state.channels.is_empty() && self.state.session == Session::Ready;
        let playing = matches!(self.state.stream, Stream::Playing | Stream::Buffering);
        let Some(job) = self.screenshot.as_mut() else {
            return;
        };
        job.frames += 1;
        if playing {
            job.playing_frames += 1;
        }
        // With a player attached the screenshot shows live video: start the
        // selected camera once and wait for frames.
        let start = has_player && loaded && !job.started;
        job.started |= start;
        let settled = if has_player {
            job.playing_frames >= SCREENSHOT_PLAYING_FRAMES
        } else {
            loaded && job.frames >= SCREENSHOT_MIN_FRAMES
        };
        let ready = settled || job.frames >= SCREENSHOT_MAX_FRAMES;
        if start {
            self.dispatch(Input::Intent(Intent::ToggleStream), now);
            ctx.request_repaint();
            return;
        }
        let Some(job) = self.screenshot.as_mut() else {
            return;
        };
        if ready && !job.requested {
            job.requested = true;
            let path = job.path.clone();
            let closer = ctx.clone();
            ctx.request_screenshot(move |image| {
                match screenshot::save_png(&path, &image) {
                    Ok(()) => tracing::info!(path = %path.display(), "screenshot saved"),
                    Err(error) => tracing::error!(%error, "cannot save screenshot"),
                }
                closer.send_viewport_cmd(ViewportCommand::Close);
            });
        }
        ctx.request_repaint();
    }

    /// Window closing: STOP any active PTZ, stop the stream, then drop the
    /// backend, which joins its threads.
    pub fn shutdown(&mut self, now: Instant) {
        self.dispatch(Input::Intent(Intent::Close), now);
        self.backend = None;
    }
}

/// Without these lines nothing in the log shows that the picture froze.
fn stall_event(stalled: bool) -> PlayerEvent {
    if stalled {
        tracing::warn!("video stalled");
    } else {
        tracing::info!("video resumed");
    }
    PlayerEvent::Buffering(stalled)
}

/// Failures go to the log; the status line only carries the fixed texts.
fn log_failure(response: &Response) {
    match &response.event {
        Event::LoginFailed(message) => tracing::warn!(%message, "login failed"),
        Event::ChannelsFailed(message) => tracing::warn!(%message, "loading channels failed"),
        Event::PtzFailed(message) => tracing::warn!(%message, "PTZ failed"),
        Event::StreamFailed(message) => tracing::warn!(%message, "stream failed"),
        Event::StreamEnded => tracing::warn!("stream ended"),
        Event::AlarmsFailed(message) => tracing::warn!(%message, "loading alarms failed"),
        _ => {}
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        App::logic(self, ctx, Instant::now());
        // A minimized window gets no `ui`, but mpv still has to hand over its
        // pictures: left waiting it falls behind a raw live stream until the
        // stream server gives up on it. One pixel is enough, nobody looks.
        // eframe keeps the GL context current here with a single window.
        if !ctx.input(|i| i.viewport().visible()).unwrap_or(true)
            && !matches!(self.state.stream, Stream::Idle)
            && let Some(player) = self.player.as_mut()
        {
            player.texture(frame, 1, 1);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.draw(ui, Instant::now());
        self.paint_video(ui, frame);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.shutdown(Instant::now());
        if let (Some(mut player), Some(gl)) = (self.player.take(), gl) {
            player.free(gl);
        }
        // The core is gone, so files that are still empty stay empty.
        for file in self.captures.pending.drain(..) {
            capture::discard_empty(&file.path);
        }
    }
}

#[cfg(test)]
mod tests;

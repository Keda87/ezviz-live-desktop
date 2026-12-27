//! The `eframe::App`: `logic` drains backend events and runs the reducer,
//! `ui` draws and turns widget results into intents.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

use egui::{CentralPanel, Frame, Margin, Panel, ViewportCommand};

use crate::backend::Backend;
use crate::buffering::Debounce;
use crate::player::mpv::PlayerEvent as MpvEvent;
use crate::player::video::VideoPlayer;
use crate::screenshot;
use crate::state::{
    AppState, Effect, Event, Generation, Input, Intent, PlayerEvent, Response, Session, Stream,
    reduce,
};
use crate::ui::login::{self, LoginForm};
use crate::ui::overlay::Overlay;
use crate::ui::sidebar::{self, SidebarView};
use crate::ui::{theme, video};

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
            let was_running = self.state.stream_running();
            let was_held = self.state.ptz_held();
            let released = matches!(input, Input::Intent(Intent::PtzRelease));
            let focus_lost = matches!(input, Input::Intent(Intent::FocusLost));
            let effects = reduce(&mut self.state, input, now);
            // A STOP the joystick did not ask for must not be undone by it.
            if focus_lost || (was_held && !released && !self.state.ptz_held()) {
                self.overlay.pad.cancel();
            }
            if !was_running
                && self.state.stream_running()
                && let Some(channel) = self.state.selected_channel()
            {
                sidebar::split_label(&channel.label)
                    .0
                    .clone_into(&mut self.live_name);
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
                    Effect::PlayerStop => {
                        if let Some(player) = &self.player {
                            player.stop();
                        }
                    }
                }
            }
        }
    }

    /// `App::logic`: drain the backend, detect focus loss, tick the deadline.
    pub fn logic(&mut self, ctx: &egui::Context, now: Instant) {
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if self.focused && !focused {
            self.dispatch(Input::Intent(Intent::FocusLost), now);
        }
        self.focused = focused;

        let responses = self.backend.as_mut().map(|b| b.poll()).unwrap_or_default();
        for response in responses {
            log_failure(&response);
            self.dispatch(Input::Backend(response), now);
        }
        self.poll_player(now);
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
                MpvEvent::Buffering(on) => match self.buffering.set(on, now) {
                    Some(on) => PlayerEvent::Buffering(on),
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
        events.extend(self.buffering.tick(now).map(PlayerEvent::Buffering));
        for event in events {
            self.dispatch(Input::Player { generation, event }, now);
        }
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
                    intents.extend(sidebar::show(ui, &view));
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

/// Failures go to the log; the status line only carries the fixed texts.
fn log_failure(response: &Response) {
    match &response.event {
        Event::LoginFailed(message) => tracing::warn!(%message, "login failed"),
        Event::ChannelsFailed(message) => tracing::warn!(%message, "loading channels failed"),
        Event::PtzFailed(message) => tracing::warn!(%message, "PTZ failed"),
        Event::StreamFailed(message) => tracing::warn!(%message, "stream failed"),
        Event::StreamEnded => tracing::warn!("stream ended"),
        _ => {}
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        App::logic(self, ctx, Instant::now());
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
    }
}

#[cfg(test)]
mod tests;

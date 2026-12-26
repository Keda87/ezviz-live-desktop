//! The `eframe::App`: `logic` drains backend events and runs the reducer,
//! `ui` draws and turns widget results into intents.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

use egui::{CentralPanel, Margin, Panel, ViewportCommand};

use crate::backend::Backend;
use crate::screenshot;
use crate::state::{
    AppState, Effect, Event, Input, Intent, PlayerEvent, Response, Session, reduce,
};
use crate::ui::login::{self, LoginForm};
use crate::ui::ptz::PtzPad;
use crate::ui::sidebar::{self, SidebarView};
use crate::ui::{theme, video};

/// Frames rendered before a screenshot is requested, so layout has settled.
const SCREENSHOT_MIN_FRAMES: u32 = 8;
/// Frames after which a screenshot is taken even when no channel arrived.
const SCREENSHOT_MAX_FRAMES: u32 = 600;

struct ScreenshotJob {
    path: PathBuf,
    frames: u32,
    requested: bool,
}

pub struct App {
    state: AppState,
    /// `None` only after `on_exit` dropped (and joined) the backend.
    backend: Option<Box<dyn Backend>>,
    pad: PtzPad,
    form: LoginForm,
    focused: bool,
    screenshot: Option<ScreenshotJob>,
}

impl App {
    /// Creates the app and feeds it the `Boot` intent.
    pub fn new(backend: Box<dyn Backend>, has_token: bool, now: Instant) -> Self {
        let mut app = Self {
            state: AppState::new(),
            backend: Some(backend),
            pad: PtzPad::default(),
            form: LoginForm::default(),
            focused: true,
            screenshot: None,
        };
        app.dispatch(Input::Intent(Intent::Boot { has_token }), now);
        app
    }

    /// Takes a screenshot once the channel list is visible, saves it to
    /// `path` and closes the window.
    pub fn screenshot_to(&mut self, path: PathBuf) {
        self.screenshot = Some(ScreenshotJob {
            path,
            frames: 0,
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
            for effect in reduce(&mut self.state, input, now) {
                match effect {
                    Effect::Send(request) => {
                        if let Some(backend) = self.backend.as_mut() {
                            backend.send(request);
                        }
                    }
                    // D0 has no player: pretend the file loaded. D2 replaces
                    // this arm with `Player::load` and real player events.
                    Effect::PlayerLoad { generation, .. } => queue.push_back(Input::Player {
                        generation,
                        event: PlayerEvent::FileLoaded,
                    }),
                    Effect::PlayerStop => {}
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
        self.dispatch(Input::Tick, now);
        if let Some(deadline) = self.state.next_deadline() {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
        }
    }

    /// `App::ui`: draw everything, then apply the intents it produced.
    pub fn draw(&mut self, ui: &mut egui::Ui, now: Instant) {
        let mut intents = Vec::new();
        let sidebar_outer = theme::SIDEBAR_WIDTH + f32::from(theme::WINDOW_MARGIN);
        Panel::left("sidebar")
            .exact_size(sidebar_outer)
            .resizable(false)
            .show_separator_line(false)
            .frame(theme::root_frame().inner_margin(Margin {
                left: theme::WINDOW_MARGIN,
                right: 0,
                top: theme::WINDOW_MARGIN,
                bottom: theme::WINDOW_MARGIN,
            }))
            .show(ui, |ui| {
                theme::side_card_frame().show(ui, |ui| {
                    ui.set_width(
                        theme::SIDEBAR_WIDTH - 2.0 - 2.0 * f32::from(theme::PANEL_PADDING),
                    );
                    ui.set_min_height(ui.available_height());
                    let view = SidebarView::from_state(&self.state);
                    intents.extend(sidebar::show(ui, &view, &mut self.pad));
                });
            });
        CentralPanel::default()
            .frame(theme::root_frame().inner_margin(Margin {
                left: theme::PANEL_GAP,
                right: theme::WINDOW_MARGIN,
                top: theme::WINDOW_MARGIN,
                bottom: theme::WINDOW_MARGIN,
            }))
            .show(ui, |ui| {
                video::show(ui);
            });

        let ctx = ui.ctx().clone();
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
        self.drive_screenshot(&ctx);
    }

    fn drive_screenshot(&mut self, ctx: &egui::Context) {
        let Some(job) = self.screenshot.as_mut() else {
            return;
        };
        job.frames += 1;
        let loaded = !self.state.channels.is_empty() && self.state.session == Session::Ready;
        let ready =
            (loaded && job.frames >= SCREENSHOT_MIN_FRAMES) || job.frames >= SCREENSHOT_MAX_FRAMES;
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

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui, Instant::now());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown(Instant::now());
    }
}

#[cfg(test)]
mod tests;

//! Everything floating over the video: sidebar toggle, LIVE pill, state
//! message, Start/Stop, PTZ pad and speed. Each floats in its own `Area`, so
//! it stays above the video texture painted into the background layer.
#![forbid(unsafe_code)]

use egui::{
    Align2, Area, ComboBox, Context, Event, Id, Order, Popup, Pos2, Rect, Response, RichText, Role,
    Sense, Shape, Slider, Spinner, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use super::ptz::{self, Joystick};
use super::theme;
use crate::state::{AppState, ClipPosition, Intent, SPEED_MAX, SPEED_MIN, Stream, text};

pub const SPEED_LABEL: &str = "Kecepatan maks";
pub const HIDE_SIDEBAR: &str = "Sembunyikan sidebar";
pub const SHOW_SIDEBAR: &str = "Tampilkan sidebar";
pub const LIVE: &str = "LIVE";
pub const CLIP: &str = "REKAMAN";
pub const REWIND: &str = "-5 dtk";
pub const FORWARD: &str = "+5 dtk";
pub const SEEK: &str = "Posisi rekaman";
/// Milliseconds the rewind and forward buttons jump.
const SEEK_STEP: u64 = 5000;
pub const SCREENSHOT: &str = "Ambil screenshot";
pub const RECORD: &str = "Rekam";
pub const STOP_RECORDING: &str = "Berhenti merekam";

/// Seconds without pointer activity before the controls fade during playback.
const IDLE_SECS: f64 = 3.0;
const FADE_SECS: f64 = 0.4;
const ICON_SIZE: f32 = 44.0;
const TOGGLE_SIZE: Vec2 = vec2(128.0, 48.0);
/// Outer width of the speed panel.
const SPEED_WIDTH: f32 = 112.0;
/// Upper bound for the outer width of the seek bar.
const SEEK_WIDTH: f32 = 360.0;

/// Opacity of the floating controls after `idle` seconds without activity.
/// They only fade during playback, never while a PTZ button is held or the
/// pointer rests on a control.
pub fn fade_opacity(idle: f64, playing: bool, held: bool, hovered: bool) -> f32 {
    if !playing || held || hovered {
        return 1.0;
    }
    (1.0 - (idle - IDLE_SECS) / FADE_SECS).clamp(0.0, 1.0) as f32
}

/// View state of the overlay; none of it belongs in the reducer.
pub struct Overlay {
    pub pad: Joystick,
    pub sidebar_visible: bool,
    last_activity: f64,
    /// Rectangles of the fading controls in the previous frame.
    controls: Vec<Rect>,
    /// Where the user holds the seek slider, in milliseconds.
    seeking: Option<u64>,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            pad: Joystick::default(),
            sidebar_visible: true,
            last_activity: 0.0,
            controls: Vec::new(),
            seeking: None,
        }
    }
}

impl Overlay {
    /// Draws the overlay over `video`. `live_name` names the streaming camera.
    pub fn show(
        &mut self,
        ctx: &Context,
        video: Rect,
        state: &AppState,
        live_name: &str,
    ) -> Vec<Intent> {
        let mut intents = Vec::new();
        let opacity = self.opacity(ctx, state.stream == Stream::Playing);
        self.controls.clear();

        let top_left = video.min + Vec2::splat(theme::MARGIN);
        let toggle = float(
            ctx,
            "sidebar_toggle",
            Align2::LEFT_TOP,
            top_left,
            opacity,
            |ui| {
                if sidebar_button(ui, self.sidebar_visible).clicked() {
                    self.sidebar_visible = !self.sidebar_visible;
                    ui.ctx().request_repaint();
                }
            },
        );
        self.controls.push(toggle);
        if matches!(state.stream, Stream::Playing | Stream::Buffering) {
            let enabled = state.capture_enabled();
            let corner = pos2(video.right() - theme::MARGIN, top_left.y);
            // Never fades while recording, so that nobody forgets about it.
            let visible = if state.recording.is_some() {
                1.0
            } else {
                opacity
            };
            let record = float(ctx, "record", Align2::RIGHT_TOP, corner, visible, |ui| {
                let seconds = state.recording.map(|recording| recording.seconds);
                if record_button(ui, seconds, enabled).clicked() {
                    intents.push(Intent::ToggleRecording);
                }
            });
            let pos = pos2(record.left() - 8.0, top_left.y);
            let shot = float(ctx, "screenshot", Align2::RIGHT_TOP, pos, opacity, |ui| {
                if screenshot_button(ui, enabled).clicked() {
                    intents.push(Intent::TakeScreenshot);
                }
            });
            let buffering = state.stream == Stream::Buffering;
            let pos = pos2(toggle.right() + 8.0, top_left.y);
            let room = shot.left() - 8.0 - pos.x;
            let pill = float(ctx, "live_pill", Align2::LEFT_TOP, pos, opacity, |ui| {
                let clip = state.playing_clip.is_some();
                let tag = if clip { CLIP } else { LIVE };
                live_pill(ui, tag, live_name, buffering, room);
            });
            self.controls.extend([record, shot, pill]);
        }

        state_message(ctx, video, state);
        toast(ctx, video, state);

        let corner = video.max - Vec2::splat(theme::MARGIN);
        let pad = float(
            ctx,
            "ptz_pad",
            Align2::RIGHT_BOTTOM,
            corner,
            opacity,
            |ui| {
                intents.extend(self.pad.show(ui, state.ptz_enabled(), state.speed));
            },
        );
        let speed_corner = pos2(corner.x - ptz::DIAMETER - 8.0, corner.y);
        let speed = float(
            ctx,
            "ptz_speed_panel",
            Align2::RIGHT_BOTTOM,
            speed_corner,
            opacity,
            |ui| {
                speed_selector(ui, state.speed, &mut intents);
            },
        );
        // Centered, but moved left when the PTZ cluster needs the room.
        let limit = speed_corner.x - SPEED_WIDTH - 12.0 - TOGGLE_SIZE.x / 2.0;
        let bottom = pos2(video.center().x.min(limit), corner.y);
        let button = float(
            ctx,
            "stream_toggle",
            Align2::CENTER_BOTTOM,
            bottom,
            opacity,
            |ui| {
                if stream_button(
                    ui,
                    state.stream_running(),
                    state.toggle_label(),
                    state.toggle_enabled(),
                )
                .clicked()
                {
                    intents.push(Intent::ToggleStream);
                }
            },
        );
        self.controls.extend([pad, speed, button]);
        if let Some(position) = state.clip_position {
            // Over the button, unless the speed panel needs the room.
            let limit = speed.left() - 8.0;
            let (pivot, x) = if bottom.x + SEEK_WIDTH / 2.0 > limit {
                (Align2::RIGHT_BOTTOM, limit)
            } else {
                (Align2::CENTER_BOTTOM, bottom.x)
            };
            let above = pos2(x, bottom.y - TOGGLE_SIZE.y - 8.0);
            let bar = float(ctx, "seek_bar", pivot, above, opacity, |ui| {
                seek_bar(ui, position, &mut self.seeking, &mut intents);
            });
            self.controls.push(bar);
        }
        intents
    }

    /// Tracks pointer activity, returns this frame's opacity and schedules
    /// the next repaint the fade needs (none once it is over).
    fn opacity(&mut self, ctx: &Context, playing: bool) -> f32 {
        let (now, active, pointer) = ctx.input(|i| {
            let active = i.events.iter().any(|event| {
                matches!(
                    event,
                    Event::PointerMoved(_) | Event::PointerButton { .. } | Event::Touch { .. }
                )
            });
            (i.time, active, i.pointer.hover_pos())
        });
        if active || !playing {
            self.last_activity = now;
        }
        let held = self.pad.held();
        let hovered = pointer.is_some_and(|p| self.controls.iter().any(|r| r.contains(p)))
            || Popup::is_any_open(ctx);
        let idle = now - self.last_activity;
        let opacity = fade_opacity(idle, playing, held, hovered);
        if playing && !held && !hovered {
            if idle < IDLE_SECS {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(IDLE_SECS - idle));
            } else if opacity > 0.0 {
                ctx.request_repaint();
            }
        }
        opacity
    }
}

fn float(
    ctx: &Context,
    id: &str,
    pivot: Align2,
    pos: Pos2,
    opacity: f32,
    add: impl FnOnce(&mut Ui),
) -> Rect {
    Area::new(Id::unique(id))
        .order(Order::Middle)
        .pivot(pivot)
        .fixed_pos(pos)
        .fade_in(false)
        .show(ctx, |ui| {
            ui.set_opacity(opacity);
            add(ui);
        })
        .response
        .rect
}

/// An empty button floating over the video; the caller paints its icon.
fn icon_button(ui: &mut Ui, width: f32, name: &str, enabled: bool) -> (Rect, Response) {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, ICON_SIZE), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    let painter = ui.painter();
    let radius = f32::from(theme::CONTROL_RADIUS);
    painter.rect_filled(rect, radius, theme::FLOAT);
    if enabled && response.hovered() {
        painter.rect_filled(rect, radius, theme::BUTTON_HOVER);
    }
    (rect, response.on_hover_text(name))
}

fn sidebar_button(ui: &mut Ui, visible: bool) -> Response {
    let name = if visible { HIDE_SIDEBAR } else { SHOW_SIDEBAR };
    let (rect, response) = icon_button(ui, ICON_SIZE, name, true);
    let painter = ui.painter();
    let stroke = Stroke::new(1.6, theme::TEXT);
    let icon = Rect::from_center_size(rect.center(), vec2(20.0, 16.0));
    painter.rect_stroke(icon, 3.0, stroke, StrokeKind::Middle);
    let x = icon.left() + 7.0;
    painter.line_segment([pos2(x, icon.top()), pos2(x, icon.bottom())], stroke);
    response
}

fn screenshot_button(ui: &mut Ui, enabled: bool) -> Response {
    let (rect, response) = icon_button(ui, ICON_SIZE, SCREENSHOT, enabled);
    let color = if enabled {
        theme::TEXT
    } else {
        theme::DISABLED_TEXT
    };
    let painter = ui.painter();
    let stroke = Stroke::new(1.6, color);
    let body = Rect::from_center_size(rect.center() + vec2(0.0, 1.5), vec2(22.0, 15.0));
    painter.rect_stroke(body, 3.0, stroke, StrokeKind::Middle);
    painter.circle_stroke(body.center(), 4.0, stroke);
    let bump = Rect::from_center_size(pos2(body.center().x, body.top() - 1.5), vec2(8.0, 3.0));
    painter.rect_filled(bump, 1.0, color);
    response
}

/// A dot that starts a recording; while `seconds` counts, a square that ends
/// it next to the time.
fn record_button(ui: &mut Ui, seconds: Option<u64>, enabled: bool) -> Response {
    let Some(seconds) = seconds else {
        let (rect, response) = icon_button(ui, ICON_SIZE, RECORD, enabled);
        let color = if enabled {
            theme::LIVE
        } else {
            theme::DISABLED_TEXT
        };
        ui.painter().circle_filled(rect.center(), 8.0, color);
        return response;
    };
    let font = egui::FontId::proportional(14.0);
    let galley = ui
        .painter()
        .layout_no_wrap(clock(seconds), font, theme::TEXT);
    let width = 14.0 + 12.0 + 8.0 + galley.size().x + 14.0;
    let (rect, response) = icon_button(ui, width, STOP_RECORDING, true);
    let icon = Rect::from_min_size(
        pos2(rect.left() + 14.0, rect.center().y - 6.0),
        Vec2::splat(12.0),
    );
    let painter = ui.painter();
    painter.rect_filled(icon, 2.0, theme::LIVE);
    let text = pos2(icon.right() + 8.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(text, galley, theme::TEXT);
    response
}

/// `mm:ss`, or `h:mm:ss` from one hour on.
fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Result of a screenshot or a recording.
fn toast(ctx: &Context, video: Rect, state: &AppState) {
    let Some(toast) = &state.toast else {
        return;
    };
    let color = if toast.error {
        theme::ERROR
    } else {
        theme::TEXT
    };
    Area::new(Id::unique("toast"))
        .order(Order::Middle)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(pos2(video.center().x, video.top() + 72.0))
        .fade_in(false)
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_width((video.width() - 2.0 * theme::MARGIN).min(420.0));
            ui.vertical_centered(|ui| {
                theme::float_frame().show(ui, |ui| {
                    ui.label(RichText::new(&toast.text).color(color));
                });
            });
        });
}

/// Rewind, slider and forward of the playing recording. While the user holds
/// the slider, `seeking` keeps it there: if it followed the recording, every
/// step would count as a change and jump back again.
fn seek_bar(
    ui: &mut Ui,
    position: ClipPosition,
    seeking: &mut Option<u64>,
    intents: &mut Vec<Intent>,
) {
    theme::float_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.button(REWIND).clicked() {
                intents.push(Intent::Seek(position.at.saturating_sub(SEEK_STEP)));
            }
            let mut at = seeking.unwrap_or(position.at);
            let slider = ui.add(Slider::new(&mut at, 0..=position.length).show_value(false));
            slider.widget_info(|| WidgetInfo::slider(true, at as f64, SEEK));
            if slider.changed() {
                intents.push(Intent::Seek(at));
            }
            *seeking = slider.is_pointer_button_down_on().then_some(at);
            if ui.button(FORWARD).clicked() {
                intents.push(Intent::Seek(position.at + SEEK_STEP));
            }
            ui.label(format!(
                "{} / {}",
                clock(at / 1000),
                clock(position.length / 1000)
            ));
        });
    });
}

/// Shows which camera is live, at most `max_width` wide: a long name is cut.
fn live_pill(ui: &mut Ui, tag: &str, name: &str, buffering: bool, max_width: f32) {
    theme::float_frame().show(ui, |ui| {
        ui.set_height(ICON_SIZE - 20.0);
        ui.horizontal_centered(|ui| {
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.0, theme::LIVE);
            let suffix = if buffering {
                format!(" · {}", text::BUFFERING)
            } else {
                String::new()
            };
            // Frame margins and strokes, the dot and the gap after it.
            let room = max_width - 22.0 - 10.0 - ui.spacing().item_spacing.x;
            let font = egui::TextStyle::Body.resolve(ui.style());
            let fits = |text: &str| {
                let galley =
                    ui.painter()
                        .layout_no_wrap(text.to_owned(), font.clone(), theme::TEXT);
                galley.size().x <= room
            };
            let mut text = format!("{tag} · {name}{suffix}");
            let mut short = name;
            while !fits(&text)
                && let Some((end, _)) = short.char_indices().next_back()
            {
                short = &short[..end];
                text = format!("{tag} · {}…{suffix}", short.trim_end());
            }
            ui.add(egui::Label::new(RichText::new(text).strong()).extend());
        });
    });
}

/// The primary button: play triangle or stop square plus its text.
fn stream_button(ui: &mut Ui, running: bool, label: &str, enabled: bool) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(TOGGLE_SIZE, sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    let (fill, color) = match enabled {
        false => (theme::BUTTON_FILL, theme::DISABLED_TEXT),
        true if response.hovered() => (theme::ACCENT_HOVER, theme::ON_ACCENT),
        true => (theme::ACCENT, theme::ON_ACCENT),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, f32::from(theme::CONTROL_RADIUS), fill);
    let galley = painter.layout_no_wrap(label.to_owned(), egui::FontId::proportional(16.0), color);
    let left = rect.center().x - (14.0 + 10.0 + galley.size().x) / 2.0;
    let icon = Rect::from_min_size(pos2(left, rect.center().y - 7.0), Vec2::splat(14.0));
    if running {
        painter.rect_filled(icon.shrink(1.0), 2.0, color);
    } else {
        painter.add(Shape::convex_polygon(
            vec![icon.left_top(), icon.right_center(), icon.left_bottom()],
            color,
            Stroke::NONE,
        ));
    }
    let text_pos = pos2(icon.right() + 10.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(text_pos, galley, color);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

fn speed_selector(ui: &mut Ui, speed: u8, intents: &mut Vec<Intent>) {
    theme::float_frame().show(ui, |ui| {
        ui.set_width(SPEED_WIDTH - 20.0);
        ui.vertical(|ui| {
            let label = ui.label(RichText::new(SPEED_LABEL).size(12.0));
            let combo = ComboBox::from_id_salt("ptz_speed")
                .selected_text(speed.to_string())
                .width(SPEED_WIDTH - 20.0)
                .show_ui(ui, |ui| {
                    for value in SPEED_MIN..=SPEED_MAX {
                        if ui
                            .selectable_label(value == speed, value.to_string())
                            .clicked()
                        {
                            intents.push(Intent::SetSpeed(value));
                        }
                    }
                });
            combo.response.labelled_by(label.id);
        });
    });
}

/// The message over the video: idle, starting or failure. Buffering only
/// shows in the LIVE pill, so the picture stays unobstructed.
fn state_message(ctx: &Context, video: Rect, state: &AppState) {
    let status = state.status.as_str();
    let busy = matches!(state.stream, Stream::Starting { .. });
    // While live only unusual news (a PTZ failure) is worth covering video.
    let banner = matches!(state.stream, Stream::Playing | Stream::Buffering);
    if banner && matches!(status, text::PLAYING | text::BUFFERING) {
        return;
    }
    // The toast takes the place of the banner for a moment.
    if banner && state.toast.is_some() {
        return;
    }
    let width = (video.width() - 2.0 * theme::MARGIN).min(420.0);
    let (pivot, pos) = if banner {
        (
            Align2::CENTER_TOP,
            pos2(video.center().x, video.top() + 72.0),
        )
    } else {
        (Align2::CENTER_CENTER, video.center())
    };
    Area::new(Id::unique("state_message"))
        .order(Order::Middle)
        .pivot(pivot)
        .fixed_pos(pos)
        .fade_in(false)
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.vertical_centered(|ui| {
                if banner {
                    theme::float_frame().show(ui, |ui| {
                        ui.label(RichText::new(status).color(theme::ERROR));
                    });
                } else if busy {
                    theme::float_frame().show(ui, |ui| {
                        ui.add(Spinner::new().size(32.0).color(theme::TEXT));
                        ui.label(RichText::new(status).size(16.0));
                    });
                } else {
                    idle_message(ui, status);
                }
            });
        });
}

fn idle_message(ui: &mut Ui, status: &str) {
    let (message, color) = match status {
        text::READY | text::LOADING_DEVICES => (status, theme::TEXT),
        // Left over from a stream the user stopped.
        text::PLAYING | text::BUFFERING | text::OPENING_STREAM | text::CONNECTING => {
            (text::READY, theme::TEXT)
        }
        _ => (status, theme::ERROR),
    };
    camera_glyph(ui, theme::MUTED);
    ui.add_space(8.0);
    ui.label(RichText::new(message).size(18.0).color(color));
}

fn camera_glyph(ui: &mut Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(64.0, 40.0), Sense::hover());
    let painter = ui.painter();
    let stroke = Stroke::new(2.0, color);
    let body = Rect::from_min_size(rect.min + vec2(2.0, 4.0), vec2(42.0, 32.0));
    painter.rect_stroke(body, 6.0, stroke, StrokeKind::Middle);
    painter.circle_stroke(body.center(), 8.0, stroke);
    let y = rect.center().y;
    painter.add(Shape::closed_line(
        vec![
            pos2(body.right() + 4.0, y - 5.0),
            pos2(rect.right() - 2.0, y - 13.0),
            pos2(rect.right() - 2.0, y + 13.0),
            pos2(body.right() + 4.0, y + 5.0),
        ],
        stroke,
    ));
}

#[cfg(test)]
mod tests;

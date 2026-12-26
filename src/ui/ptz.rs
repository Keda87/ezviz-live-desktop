//! The virtual analog joystick for PTZ. The knob's angle picks one of eight
//! directions, its distance from the centre the speed. [`Stick`] is the pure
//! mapping and throttle; [`Joystick`] is the widget around it. A drag-only
//! widget reports `dragged()` from the moment the pointer presses it until
//! release, also when the pointer has left it.
#![forbid(unsafe_code)]

use std::f32::consts::{FRAC_PI_4, PI, TAU};
use std::time::Duration;

use egui::{Align2, FontId, Pos2, Rect, Role, Sense, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2};

use super::theme;
use crate::state::{Intent, PtzDirection, SPEED_MIN};

/// Diameter of the joystick base.
pub const DIAMETER: f32 = 140.0;
const KNOB_RADIUS: f32 = 24.0;
/// How far the knob centre travels; at this distance it touches the rim.
const TRAVEL: f32 = DIAMETER / 2.0 - KNOB_RADIUS;
/// Height of the line above the base that names direction and speed.
const CAPTION: f32 = 22.0;
/// Accessible name of the joystick (also what UI tests look for).
pub const NAME: &str = "Joystick PTZ";

/// Fraction of the travel in which nothing moves.
const DEAD_ZONE: f32 = 0.2;
/// Once moving, the knob must come this close to the centre to stop.
const DEAD_ZONE_EXIT: f32 = 0.17;
/// Extra angle a knob may wander before the direction changes.
const SECTOR_SLACK: f32 = 5.0 * PI / 180.0;
/// Extra travel, in speed steps, before the speed changes.
const SPEED_SLACK: f32 = 0.25;
/// A change is sent once it has been stable this long, ...
const STABLE_SECS: f64 = 0.15;
/// ... or once this long has passed since the last command.
const INTERVAL_SECS: f64 = 0.3;

/// Sectors clockwise from the right (screen coordinates: y grows downwards).
const SECTORS: [PtzDirection; 8] = [
    PtzDirection::Right,
    PtzDirection::DownRight,
    PtzDirection::Down,
    PtzDirection::DownLeft,
    PtzDirection::Left,
    PtzDirection::UpLeft,
    PtzDirection::Up,
    PtzDirection::UpRight,
];

fn label(direction: PtzDirection) -> &'static str {
    match direction {
        PtzDirection::UpLeft => "atas kiri",
        PtzDirection::Up => "atas",
        PtzDirection::UpRight => "atas kanan",
        PtzDirection::Left => "kiri",
        PtzDirection::Right => "kanan",
        PtzDirection::DownLeft => "bawah kiri",
        PtzDirection::Down => "bawah",
        PtzDirection::DownRight => "bawah kanan",
    }
}

/// One motion command of the joystick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drive {
    pub direction: PtzDirection,
    pub speed: u8,
}

/// Turns knob positions into `PtzDrive`/`PtzRelease` intents. Time is passed
/// in, in seconds.
#[derive(Debug, Default)]
pub struct Stick {
    /// The command last sent and not yet released.
    applied: Option<Drive>,
    /// A change waiting out the throttle, with the time it appeared.
    pending: Option<(Drive, f64)>,
    /// When the last command of this gesture was sent.
    changed_at: Option<f64>,
    /// Where the knob points, before throttling; the base of the hysteresis.
    aim: Option<(usize, u8)>,
}

impl Stick {
    pub fn applied(&self) -> Option<Drive> {
        self.applied
    }

    /// `offset` is the knob position in units of its travel.
    pub fn update(&mut self, offset: Vec2, max_speed: u8, now: f64) -> Option<Intent> {
        let length = offset.length().min(1.0);
        let limit = if self.aim.is_some() {
            DEAD_ZONE_EXIT
        } else {
            DEAD_ZONE
        };
        if length < limit {
            self.aim = None;
            self.pending = None;
            // A stop is never delayed.
            return self.applied.take().map(|_| {
                self.changed_at = Some(now);
                Intent::PtzRelease
            });
        }
        let angle = offset.y.atan2(offset.x).rem_euclid(TAU);
        let sector = match self.aim {
            Some((previous, _))
                if angle_between(angle, previous as f32 * FRAC_PI_4)
                    <= FRAC_PI_4 / 2.0 + SECTOR_SLACK =>
            {
                previous
            }
            _ => (angle / FRAC_PI_4).round() as usize % 8,
        };
        let steps = ((length - DEAD_ZONE) / (1.0 - DEAD_ZONE)).max(0.0) * f32::from(max_speed);
        let speed = match self.aim {
            Some((_, previous))
                if previous <= max_speed
                    && steps >= f32::from(previous - 1) - SPEED_SLACK
                    && steps <= f32::from(previous) + SPEED_SLACK =>
            {
                previous
            }
            _ => (steps as u8 + 1).clamp(SPEED_MIN, max_speed),
        };
        self.aim = Some((sector, speed));
        let wanted = Drive {
            direction: SECTORS[sector],
            speed,
        };
        if self.applied == Some(wanted) {
            self.pending = None;
            return None;
        }
        let since = match self.pending {
            Some((drive, since)) if drive == wanted => since,
            _ => now,
        };
        self.pending = Some((wanted, since));
        if self.due_in(now).is_some_and(|wait| wait > 0.0) {
            return None;
        }
        self.pending = None;
        self.applied = Some(wanted);
        self.changed_at = Some(now);
        Some(Intent::PtzDrive {
            direction: wanted.direction,
            speed: wanted.speed,
        })
    }

    /// Seconds until the pending change may be sent.
    pub fn due_in(&self, now: f64) -> Option<f64> {
        let (_, since) = self.pending?;
        let due = self.changed_at.map_or(now, |changed| {
            (since + STABLE_SECS).min(changed + INTERVAL_SECS)
        });
        Some((due - now).max(0.0))
    }

    /// The pointer let go: STOP at once, and forget the gesture.
    pub fn release(&mut self) -> Option<Intent> {
        std::mem::take(self).applied.map(|_| Intent::PtzRelease)
    }
}

fn angle_between(a: f32, b: f32) -> f32 {
    let difference = (a - b).rem_euclid(TAU);
    difference.min(TAU - difference)
}

/// The joystick widget.
#[derive(Debug, Default)]
pub struct Joystick {
    stick: Stick,
    held: bool,
    /// The motion was stopped from outside; ignore the pointer until release.
    cancelled: bool,
}

impl Joystick {
    /// True while the pointer holds the joystick.
    pub fn held(&self) -> bool {
        self.held
    }

    /// A safety rule already sent the STOP: nothing more moves until the
    /// pointer is released and pressed again.
    pub fn cancel(&mut self) {
        self.stick = Stick::default();
        self.cancelled = true;
    }

    /// Draws the joystick and returns the intent of this frame, if any.
    pub fn show(&mut self, ui: &mut Ui, enabled: bool, max_speed: u8) -> Option<Intent> {
        let (area, _) = ui.allocate_exact_size(vec2(DIAMETER, DIAMETER + CAPTION), Sense::hover());
        let base = Rect::from_min_size(area.min + vec2(0.0, CAPTION), Vec2::splat(DIAMETER));
        let center = base.center();
        let sense = if enabled {
            Sense::drag()
        } else {
            Sense::hover()
        };
        let response = ui.interact(base, ui.scope_id().with(NAME), sense);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, NAME));
        // The corners of the square around the round base do not count.
        let inside = ui
            .input(|i| i.pointer.press_origin())
            .is_some_and(|origin| origin.distance(center) <= DIAMETER / 2.0);
        self.held = enabled && inside && response.dragged();

        let mut knob = Vec2::ZERO;
        let intent = match response.interact_pointer_pos() {
            Some(pointer) if self.held && !self.cancelled => {
                let mut offset = (pointer - center) / TRAVEL;
                offset /= offset.length().max(1.0);
                knob = offset * TRAVEL;
                let now = ui.input(|i| i.time);
                let intent = self.stick.update(offset, max_speed, now);
                if let Some(wait) = self.stick.due_in(now) {
                    ui.ctx()
                        .request_repaint_after(Duration::from_secs_f64(wait));
                }
                intent
            }
            _ => {
                if !self.held {
                    self.cancelled = false;
                }
                self.stick.release()
            }
        };
        self.paint(ui, center, knob, enabled);
        intent
    }

    fn paint(&self, ui: &Ui, center: Pos2, knob: Vec2, enabled: bool) {
        let painter = ui.painter();
        let radius = DIAMETER / 2.0;
        painter.circle(
            center,
            radius,
            theme::FLOAT,
            Stroke::new(1.0, theme::BORDER),
        );
        let tick = if enabled {
            theme::MUTED
        } else {
            theme::DISABLED_TEXT
        };
        for direction in [
            vec2(1.0, 0.0),
            vec2(0.0, 1.0),
            vec2(-1.0, 0.0),
            vec2(0.0, -1.0),
        ] {
            painter.line_segment(
                [
                    center + direction * (radius - 12.0),
                    center + direction * (radius - 5.0),
                ],
                Stroke::new(2.0, tick),
            );
        }
        let fill = if enabled {
            theme::ACCENT
        } else {
            theme::BUTTON_FILL
        };
        painter.circle_filled(center + knob, KNOB_RADIUS, fill);
        if let Some(drive) = self.stick.applied() {
            let text = format!("{} · {}", label(drive.direction), drive.speed);
            let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), theme::TEXT);
            let at = pos2(center.x, center.y - radius - CAPTION / 2.0);
            let rect = Align2::CENTER_CENTER.anchor_size(at, galley.size());
            painter.rect_filled(rect.expand2(vec2(8.0, 3.0)), 8.0, theme::FLOAT);
            painter.galley(rect.min, galley, theme::TEXT);
        }
    }
}

#[cfg(test)]
mod tests;

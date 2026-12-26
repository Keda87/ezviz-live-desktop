//! The eight-direction PTZ pad. Buttons use `Sense::drag()`: a drag-only
//! widget reports `dragged()` from the moment the pointer presses it until
//! release, also when the pointer has left the button. START is the rising
//! edge, STOP the falling edge.
#![forbid(unsafe_code)]

use egui::{Color32, Painter, Pos2, Rect, Role, Sense, Stroke, Ui, Vec2, WidgetInfo};

use super::theme;
use crate::state::{Intent, PtzDirection};

/// Side of one (square) hit target.
const TARGET: f32 = 44.0;
/// Distance from the pad center to a button center. At 64 px neighbouring
/// hit targets do not overlap.
const RING: f32 = 64.0;
/// Diameter of the round pad.
pub const DIAMETER: f32 = 2.0 * (RING + TARGET / 2.0) + 4.0;

/// Accessible name of a pad button (also what UI tests look for).
pub fn label(direction: PtzDirection) -> &'static str {
    match direction {
        PtzDirection::UpLeft => "PTZ atas kiri",
        PtzDirection::Up => "PTZ atas",
        PtzDirection::UpRight => "PTZ atas kanan",
        PtzDirection::Left => "PTZ kiri",
        PtzDirection::Right => "PTZ kanan",
        PtzDirection::DownLeft => "PTZ bawah kiri",
        PtzDirection::Down => "PTZ bawah",
        PtzDirection::DownRight => "PTZ bawah kanan",
    }
}

/// Unit vector of the arrow (screen coordinates: y grows downwards).
fn vector(direction: PtzDirection) -> Vec2 {
    let (x, y) = match direction {
        PtzDirection::UpLeft => (-1.0, -1.0),
        PtzDirection::Up => (0.0, -1.0),
        PtzDirection::UpRight => (1.0, -1.0),
        PtzDirection::Left => (-1.0, 0.0),
        PtzDirection::Right => (1.0, 0.0),
        PtzDirection::DownLeft => (-1.0, 1.0),
        PtzDirection::Down => (0.0, 1.0),
        PtzDirection::DownRight => (1.0, 1.0),
    };
    Vec2::new(x, y).normalized()
}

/// Intents for the change from `previous` to `current` held direction:
/// a release for the old one, then a press for the new one.
pub fn edges(previous: Option<PtzDirection>, current: Option<PtzDirection>) -> Vec<Intent> {
    let mut intents = Vec::new();
    if previous != current {
        if previous.is_some() {
            intents.push(Intent::PtzRelease);
        }
        if let Some(direction) = current {
            intents.push(Intent::PtzPress(direction));
        }
    }
    intents
}

/// Draws an arrow (shaft plus two head strokes) centered on `center`.
fn paint_arrow(painter: &Painter, center: Pos2, direction: PtzDirection, color: Color32) {
    let v = vector(direction);
    let stroke = Stroke::new(2.0, color);
    let tip = center + v * 7.0;
    let tail = center - v * 7.0;
    painter.line_segment([tail, tip], stroke);
    for angle in [0.75_f32, -0.75] {
        let (sin, cos) = angle.sin_cos();
        let back = Vec2::new(-v.x * cos + v.y * sin, -v.x * sin - v.y * cos) * 5.5;
        painter.line_segment([tip, tip + back], stroke);
    }
}

/// Edge-detection state of the pad.
#[derive(Debug, Default)]
pub struct PtzPad {
    held: Option<PtzDirection>,
}

impl PtzPad {
    pub fn held(&self) -> Option<PtzDirection> {
        self.held
    }

    /// Draws the round pad ([`DIAMETER`] square) and returns the
    /// press/release intents of this frame. A disabled pad releases whatever
    /// it held.
    pub fn show(&mut self, ui: &mut Ui, enabled: bool) -> Vec<Intent> {
        let (pad, _) = ui.allocate_exact_size(Vec2::splat(DIAMETER), Sense::hover());
        ui.painter().circle(
            pad.center(),
            DIAMETER / 2.0,
            theme::FLOAT,
            Stroke::new(1.0, theme::BORDER),
        );
        ui.painter().circle_filled(pad.center(), 6.0, theme::BORDER);
        let mut current = None;
        for direction in PtzDirection::ALL {
            if pad_button(ui, pad.center(), direction, enabled) {
                current = Some(direction);
            }
        }
        let intents = edges(self.held, current);
        self.held = current;
        intents
    }
}

/// Draws one button; returns true while the pointer holds it down.
fn pad_button(ui: &mut Ui, pad: Pos2, direction: PtzDirection, enabled: bool) -> bool {
    let sense = if enabled {
        Sense::drag()
    } else {
        Sense::hover()
    };
    let rect = Rect::from_center_size(pad + vector(direction) * RING, Vec2::splat(TARGET));
    let response = ui.interact(rect, ui.scope_id().with(label(direction)), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label(direction)));
    let held = enabled && response.dragged();
    let fill = if held {
        Some(theme::BUTTON_PRESSED)
    } else if response.hovered() && enabled {
        Some(theme::BUTTON_HOVER)
    } else {
        None
    };
    if let Some(fill) = fill {
        ui.painter()
            .circle_filled(rect.center(), TARGET / 2.0, fill);
    }
    let color = if enabled {
        theme::BUTTON_TEXT
    } else {
        theme::DISABLED_TEXT
    };
    paint_arrow(ui.painter(), rect.center(), direction, color);
    held
}

#[cfg(test)]
mod tests;

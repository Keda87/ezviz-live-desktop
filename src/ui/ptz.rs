//! The eight-direction PTZ pad. Buttons use `Sense::drag()`: a drag-only
//! widget reports `dragged()` from the moment the pointer presses it until
//! release, also when the pointer has left the button. START is the rising
//! edge, STOP the falling edge.
#![forbid(unsafe_code)]

use egui::{Color32, Painter, Pos2, Rect, Response, Role, Sense, Stroke, Ui, Vec2, WidgetInfo};

use super::theme;
use crate::state::{Intent, PtzDirection};

const BUTTON_HEIGHT: f32 = 34.0;
const GAP: f32 = 6.0;

/// Pad layout, row by row; `None` is the empty center cell.
const LAYOUT: [[Option<PtzDirection>; 3]; 3] = [
    [
        Some(PtzDirection::UpLeft),
        Some(PtzDirection::Up),
        Some(PtzDirection::UpRight),
    ],
    [Some(PtzDirection::Left), None, Some(PtzDirection::Right)],
    [
        Some(PtzDirection::DownLeft),
        Some(PtzDirection::Down),
        Some(PtzDirection::DownRight),
    ],
];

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
    let stroke = Stroke::new(1.6, color);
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

    /// Draws the pad and returns the press/release intents of this frame.
    /// A disabled pad releases whatever it held.
    pub fn show(&mut self, ui: &mut Ui, enabled: bool) -> Vec<Intent> {
        let width = (ui.available_width() - 2.0 * GAP) / 3.0;
        let mut current = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(GAP);
            for row in LAYOUT {
                ui.horizontal(|ui| {
                    for cell in row {
                        let size = Vec2::new(width, BUTTON_HEIGHT);
                        match cell {
                            Some(direction) => {
                                let pressed = pad_button(ui, direction, size, enabled);
                                if pressed {
                                    current = Some(direction);
                                }
                            }
                            None => {
                                ui.allocate_exact_size(size, Sense::hover());
                            }
                        }
                    }
                });
            }
        });
        let intents = edges(self.held, current);
        self.held = current;
        intents
    }
}

/// Draws one button; returns true while the pointer holds it down.
fn pad_button(ui: &mut Ui, direction: PtzDirection, size: Vec2, enabled: bool) -> bool {
    let sense = if enabled {
        Sense::drag()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label(direction)));
    let held = enabled && response.dragged();
    paint_button(ui, rect, &response, direction, enabled, held);
    held
}

fn paint_button(
    ui: &Ui,
    rect: Rect,
    response: &Response,
    direction: PtzDirection,
    enabled: bool,
    held: bool,
) {
    let (fill, border) = if held {
        (theme::BUTTON_PRESSED, theme::BUTTON_HOVER_BORDER)
    } else if response.hovered() && enabled {
        (theme::BUTTON_HOVER, theme::BUTTON_HOVER_BORDER)
    } else {
        (theme::BUTTON_FILL, theme::BUTTON_BORDER)
    };
    let mut arrow = theme::BUTTON_TEXT;
    let painter = ui.painter();
    let (fill, border) = if enabled {
        (fill, border)
    } else {
        arrow = Color32::from_rgb(0x64, 0x74, 0x8b);
        (
            Color32::from_rgb(0x16, 0x1d, 0x28),
            Color32::from_rgb(0x20, 0x29, 0x38),
        )
    };
    painter.rect(
        rect.shrink(0.5),
        egui::CornerRadius::same(theme::CONTROL_RADIUS),
        fill,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    paint_arrow(painter, rect.center(), direction, arrow);
}

#[cfg(test)]
mod tests;

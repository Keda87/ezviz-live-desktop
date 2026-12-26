//! The video area: fills the space right of the sidebar. The returned
//! rectangle is where the player texture goes.
#![forbid(unsafe_code)]

use egui::{Rect, Sense, Ui};

use super::theme;

/// Paints the background over the available space and returns it.
pub fn show(ui: &mut Ui) -> Rect {
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, theme::WINDOW);
    rect
}

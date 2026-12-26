//! The video card: a black rounded box with a 1 px border. D0 draws no video;
//! the returned rectangle is where the player texture goes later.
#![forbid(unsafe_code)]

use egui::{Rect, Sense, Ui};

use super::theme;

/// Fills the available space with the card and returns the inner rectangle.
pub fn show(ui: &mut Ui) -> Rect {
    theme::video_card_frame()
        .show(ui, |ui| {
            let size = ui.available_size();
            ui.allocate_exact_size(size, Sense::hover()).0
        })
        .inner
}

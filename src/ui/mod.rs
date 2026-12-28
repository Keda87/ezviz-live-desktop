//! egui building blocks. Each one is a free function over `egui::Ui` plus a
//! small view-model, so it can be tested with `egui_kittest` without a window.
#![forbid(unsafe_code)]

pub mod history;
pub mod login;
pub mod overlay;
pub mod ptz;
pub mod sidebar;
pub mod theme;
pub mod video;

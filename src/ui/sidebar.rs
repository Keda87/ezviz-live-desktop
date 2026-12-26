//! The 340 px sidebar: title, camera list, PTZ pad, speed, Start/Stop,
//! `Login ulang` and the status line.
#![forbid(unsafe_code)]

use egui::{Align, Button, ComboBox, Layout, Panel, RichText, ScrollArea, Ui, Vec2};

use super::ptz::PtzPad;
use super::theme;
use crate::channels;
use crate::state::{AppState, Channel, Intent, SPEED_MAX, SPEED_MIN};

pub const TITLE: &str = "EZVIZ Live";
pub const SUBTITLE: &str = "Live view kamera cloud";
pub const SECTION_CAMERAS: &str = "KAMERA";
pub const SECTION_PTZ: &str = "KONTROL PTZ";
pub const SPEED_LABEL: &str = "Kecepatan PTZ";
pub const RELOGIN: &str = "Login ulang";
const ROW_HEIGHT: f32 = 38.0;

/// Everything the sidebar draws, borrowed from the state.
pub struct SidebarView<'a> {
    pub channels: &'a [Channel],
    pub selected: Option<usize>,
    pub speed: u8,
    pub toggle_label: &'a str,
    pub toggle_enabled: bool,
    pub ptz_enabled: bool,
    pub status: &'a str,
}

impl<'a> SidebarView<'a> {
    pub fn from_state(state: &'a AppState) -> Self {
        Self {
            channels: &state.channels,
            selected: state.selected,
            speed: state.speed,
            toggle_label: state.toggle_label(),
            toggle_enabled: state.toggle_enabled(),
            ptz_enabled: state.ptz_enabled(),
            status: &state.status,
        }
    }
}

/// Draws the sidebar contents and returns the intents of this frame.
pub fn show(ui: &mut Ui, view: &SidebarView<'_>, pad: &mut PtzPad) -> Vec<Intent> {
    let mut intents = Vec::new();
    ui.spacing_mut().item_spacing.y = 10.0;
    ui.label(theme::title(TITLE));
    ui.label(theme::subtitle(SUBTITLE));
    ui.add_space(-2.0);
    ui.label(theme::section_label(SECTION_CAMERAS));

    // The bottom group has a fixed height; the camera list takes the rest.
    Panel::bottom("sidebar_bottom")
        .frame(egui::Frame::NONE)
        .show_separator_line(false)
        .resizable(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(theme::section_label(SECTION_PTZ));
            intents.extend(pad.show(ui, view.ptz_enabled));
            speed_row(ui, view.speed, &mut intents);
            if theme::primary_button(ui, view.toggle_enabled, view.toggle_label).clicked() {
                intents.push(Intent::ToggleStream);
            }
            if theme::secondary_button(ui, true, RELOGIN).clicked() {
                intents.push(Intent::Relogin);
            }
            theme::status_label(ui, view.status);
        });

    camera_list(ui, view, &mut intents);
    intents
}

fn speed_row(ui: &mut Ui, speed: u8, intents: &mut Vec<Intent>) {
    ui.horizontal(|ui| {
        let label = ui.label(SPEED_LABEL);
        let width = ui.available_width();
        let combo = ComboBox::from_id_salt("ptz_speed")
            .selected_text(speed.to_string())
            .width(width - 24.0)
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
}

fn camera_list(ui: &mut Ui, view: &SidebarView<'_>, intents: &mut Vec<Intent>) {
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.with_layout(Layout::top_down_justified(Align::LEFT), |ui| {
                for (index, channel) in view.channels.iter().enumerate() {
                    let selected = view.selected == Some(index);
                    let color = if selected {
                        egui::Color32::WHITE
                    } else {
                        theme::LIST_TEXT
                    };
                    let text = RichText::new(channels::row_text(channel)).color(color);
                    let row =
                        Button::selectable(selected, text).min_size(Vec2::new(0.0, ROW_HEIGHT));
                    let response = ui.add(row).on_hover_text(channels::row_tooltip(channel));
                    if response.clicked() {
                        intents.push(Intent::SelectChannel(index));
                    }
                    if response.double_clicked() {
                        intents.push(Intent::ToggleStream);
                    }
                }
            });
        });
}

//! The slim sidebar: title, camera list and the account action.
#![forbid(unsafe_code)]

use egui::{
    FontId, Frame, Panel, Rect, Response, Role, ScrollArea, Sense, TextStyle, TextWrapMode, Ui,
    WidgetInfo, WidgetText, pos2, vec2,
};

use super::theme;
use crate::channels;
use crate::state::{AppState, Channel, Intent};

pub const TITLE: &str = "EZVIZ Live";
pub const SECTION_CAMERAS: &str = "KAMERA";
pub const SECTION_ACCOUNT: &str = "AKUN";
pub const TAB_CAMERAS: &str = "Kamera";
pub const TAB_HISTORY: &str = "Riwayat";
pub const RELOGIN: &str = "Login ulang";
pub const OFFLINE: &str = "offline";
const ROW_HEIGHT: f32 = 48.0;

/// Everything the sidebar draws, borrowed from the state.
pub struct SidebarView<'a> {
    pub channels: &'a [Channel],
    pub selected: Option<usize>,
    /// `Some(history selected)` when the tabs are shown: the selected camera
    /// has motion detection armed.
    pub history_tab: Option<bool>,
}

impl<'a> SidebarView<'a> {
    pub fn from_state(state: &'a AppState) -> Self {
        Self {
            channels: &state.channels,
            selected: state.selected,
            history_tab: state
                .selected_channel()
                .is_some_and(|channel| channel.armed)
                .then_some(state.history_open),
        }
    }
}

/// Draws the sidebar contents and returns the intents of this frame.
/// `history` draws the body of the history tab.
pub fn show(ui: &mut Ui, view: &SidebarView<'_>, history: impl FnOnce(&mut Ui)) -> Vec<Intent> {
    let mut intents = Vec::new();
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.label(theme::title(TITLE));
    ui.add_space(8.0);
    match view.history_tab {
        Some(selected) => {
            ui.horizontal(|ui| {
                for (label, shown) in [(TAB_CAMERAS, false), (TAB_HISTORY, true)] {
                    if ui.selectable_label(selected == shown, label).clicked() {
                        intents.push(Intent::ShowHistory(shown));
                    }
                }
            });
        }
        None => {
            ui.label(theme::section_label(SECTION_CAMERAS));
        }
    }

    // The account group has a fixed height; the camera list takes the rest.
    Panel::bottom("sidebar_bottom")
        .frame(Frame::NONE)
        .resizable(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(8.0);
            ui.label(theme::section_label(SECTION_ACCOUNT));
            if theme::secondary_button(ui, RELOGIN).clicked() {
                intents.push(Intent::Relogin);
            }
        });

    if view.history_tab == Some(true) {
        history(ui);
        return intents;
    }
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for (index, channel) in view.channels.iter().enumerate() {
                let response = camera_row(ui, channel, view.selected == Some(index))
                    .on_hover_text(channels::row_tooltip(channel));
                if response.clicked() {
                    intents.push(Intent::SelectChannel(index));
                }
                if response.double_clicked() {
                    intents.push(Intent::ToggleStream);
                }
            }
        });
    intents
}

fn camera_row(ui: &mut Ui, channel: &Channel, selected: bool) -> Response {
    let size = vec2(ui.available_width(), ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(Role::Button, true, selected, channels::row_text(channel))
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    let radius = f32::from(theme::CONTROL_RADIUS);
    if selected {
        painter.rect_filled(rect, radius, theme::ACCENT_TINT);
        let bar = Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, ROW_HEIGHT - 16.0));
        painter.rect_filled(bar, 1.5, theme::ACCENT);
    } else if response.hovered() {
        painter.rect_filled(rect, radius, theme::BUTTON_FILL);
    }
    let (dot, name_color) = if channel.online {
        (theme::ONLINE, theme::TEXT)
    } else {
        (theme::OFFLINE, theme::MUTED)
    };
    painter.circle_filled(pos2(rect.left() + 16.0, rect.center().y), 4.0, dot);

    let (name, detail) = channel.label_parts();
    let detail = if channel.online {
        detail.to_owned()
    } else {
        format!("{OFFLINE} · {detail}")
    };
    let width = rect.width() - 36.0;
    let line = |text: &str, size: f32| {
        WidgetText::from(text).into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            width,
            FontId::new(size, TextStyle::Body.resolve(ui.style()).family),
        )
    };
    let left = rect.left() + 28.0;
    let name = line(name, 14.0);
    let detail = line(&detail, 11.0);
    let top = rect.center().y - (name.size().y + detail.size().y) / 2.0;
    let detail_pos = pos2(left, top + name.size().y);
    ui.painter()
        .galley_with_override_text_color(pos2(left, top), name, name_color);
    ui.painter()
        .galley_with_override_text_color(detail_pos, detail, theme::MUTED);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

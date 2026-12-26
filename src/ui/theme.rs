//! Neutral dark tokens: palette, `Visuals`, `Style` and the few widget
//! helpers that need their own colors.
#![forbid(unsafe_code)]

use std::sync::Arc;

use egui::{
    Align2, Button, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    Frame, Margin, Response, RichText, Role, Sense, Stroke, StrokeKind, Style, TextStyle, Ui, Vec2,
    WidgetInfo,
};

/// Corner radius of floating panels and dialogs.
pub const PANEL_RADIUS: u8 = 12;
/// Corner radius of buttons, list rows and inputs.
pub const CONTROL_RADIUS: u8 = 4;
/// Width of the sidebar.
pub const SIDEBAR_WIDTH: f32 = 220.0;
/// Inner margin of the sidebar.
pub const PANEL_PADDING: i8 = 12;
/// Distance of floating controls from the video edges.
pub const MARGIN: f32 = 16.0;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Video area behind the picture and the state messages.
pub const WINDOW: Color32 = rgb(0x141414);
/// Sidebar and dialogs.
pub const PANEL: Color32 = rgb(0x1c1c1c);
pub const BORDER: Color32 = rgb(0x333333);
pub const TEXT: Color32 = rgb(0xe8e8e8);
pub const MUTED: Color32 = rgb(0xa3a3a3);
/// The one accent: selection and the primary button.
pub const ACCENT: Color32 = rgb(0xabd2fa);
pub const ACCENT_HOVER: Color32 = rgb(0xc5e0fc);
/// Text on [`ACCENT`], which is light: white would be unreadable.
pub const ON_ACCENT: Color32 = rgb(0x0a0a0a);
/// [`ACCENT`] at low opacity: selected rows.
pub const ACCENT_TINT: Color32 = Color32::from_rgba_premultiplied(24, 30, 35, 36);
pub const ERROR: Color32 = rgb(0xf87171);
pub const ONLINE: Color32 = rgb(0x64b37c);
pub const OFFLINE: Color32 = rgb(0x6b6b6b);
pub const LIVE: Color32 = rgb(0xef4444);
pub const BUTTON_FILL: Color32 = rgb(0x2a2a2a);
pub const BUTTON_TEXT: Color32 = TEXT;
pub const BUTTON_HOVER: Color32 = rgb(0x363636);
pub const BUTTON_PRESSED: Color32 = rgb(0x454545);
/// Semi-transparent backdrop of everything floating over the video.
pub const FLOAT: Color32 = Color32::from_rgba_premultiplied(17, 17, 17, 220);
pub const DISABLED_TEXT: Color32 = rgb(0x7a7a7a);
pub const INPUT_FILL: Color32 = rgb(0x121212);

fn radius(value: u8) -> CornerRadius {
    CornerRadius::same(value)
}

/// Android's system font, bundled so every OS renders the same
/// (SIL OFL 1.1, see `assets/fonts/OFL.txt`).
const ROBOTO: &[u8] = include_bytes!("../../assets/fonts/Roboto-Regular.ttf");

/// egui's default fonts with Roboto in front; they stay as fallback for the
/// symbols Roboto lacks.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let name = "Roboto".to_owned();
    fonts
        .font_data
        .insert(name.clone(), Arc::new(FontData::from_static(ROBOTO)));
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, name);
    fonts
}

/// Applies the dark theme and the font to `ctx`.
pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, configure);
}

/// Sets every color, radius and size of the application style.
pub fn configure(style: &mut Style) {
    let visuals = &mut style.visuals;
    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = WINDOW;
    visuals.window_fill = PANEL;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = radius(PANEL_RADIUS);
    visuals.menu_corner_radius = radius(CONTROL_RADIUS);
    visuals.extreme_bg_color = INPUT_FILL;
    visuals.faint_bg_color = PANEL;
    visuals.selection.bg_fill = ACCENT_TINT;
    visuals.selection.stroke = Stroke::new(1.0, TEXT);

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = PANEL;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    for (state, fill) in [
        (&mut widgets.inactive, BUTTON_FILL),
        (&mut widgets.hovered, BUTTON_HOVER),
        (&mut widgets.active, BUTTON_PRESSED),
        (&mut widgets.open, BUTTON_FILL),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, BORDER);
        state.fg_stroke = Stroke::new(1.0, TEXT);
        state.corner_radius = radius(CONTROL_RADIUS);
        state.expansion = 0.0;
    }
    widgets.noninteractive.corner_radius = radius(CONTROL_RADIUS);

    let spacing = &mut style.spacing;
    spacing.item_spacing = Vec2::new(8.0, 10.0);
    spacing.button_padding = Vec2::new(12.0, 8.0);
    spacing.interact_size = Vec2::new(40.0, 34.0);
    spacing.combo_width = 80.0;

    style
        .text_styles
        .get_mut(&TextStyle::Body)
        .expect("Body text style")
        .size = 13.0;
    style
        .text_styles
        .get_mut(&TextStyle::Button)
        .expect("Button text style")
        .size = 13.0;
    style
        .text_styles
        .get_mut(&TextStyle::Small)
        .expect("Small text style")
        .size = 11.0;
}

pub fn title(text: &str) -> RichText {
    RichText::new(text).size(18.0).strong()
}

pub fn dialog_title(text: &str) -> RichText {
    RichText::new(text).size(20.0).strong()
}

pub fn subtitle(text: &str) -> RichText {
    RichText::new(text).size(12.0).color(MUTED)
}

pub fn section_label(text: &str) -> RichText {
    RichText::new(text)
        .size(11.0)
        .strong()
        .color(MUTED)
        .extra_letter_spacing(1.0)
}

/// Full-width accent button (dialog submit and OK).
pub fn primary_button(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for (state, fill) in [
            (&mut widgets.inactive, ACCENT),
            (&mut widgets.hovered, ACCENT_HOVER),
            (&mut widgets.active, ACCENT),
        ] {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
        }
        let color = if enabled { ON_ACCENT } else { DISABLED_TEXT };
        let text = RichText::new(text).strong().color(color);
        let width = ui.available_width();
        ui.add_enabled(enabled, Button::new(text).min_size(Vec2::new(width, 36.0)))
    })
    .inner
}

/// Seconds of the hover-in and hover-out fade.
const HOVER_FADE: f32 = 0.15;

/// Full-width quiet button (`Batal`, `Login ulang`): filled so it reads as a
/// button at rest; on hover the fill lightens and the border takes the accent,
/// fading in and out.
pub fn secondary_button(ui: &mut Ui, text: &str) -> Response {
    let size = Vec2::new(ui.available_width(), 36.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    let active = response.hovered() || response.has_focus();
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, active, HOVER_FADE);
    let fill = if response.is_pointer_button_down_on() {
        BUTTON_PRESSED
    } else {
        BUTTON_FILL.lerp_to_gamma(BUTTON_HOVER, hover)
    };
    let border = BORDER.lerp_to_gamma(ACCENT, hover);
    let painter = ui.painter();
    painter.rect(
        rect,
        radius(CONTROL_RADIUS),
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        TextStyle::Button.resolve(ui.style()),
        TEXT,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Frame of a panel floating over the video.
pub fn float_frame() -> Frame {
    Frame::new()
        .fill(FLOAT)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(radius(PANEL_RADIUS))
        .inner_margin(Margin::same(10))
}

/// Frame of the modal dialogs.
pub fn dialog_frame(style: &Style) -> Frame {
    Frame::popup(style)
        .corner_radius(radius(PANEL_RADIUS))
        .inner_margin(Margin::same(20))
}

#[cfg(test)]
mod tests;

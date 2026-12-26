//! Port of the Python stylesheet: palette, `Visuals`, `Style` and the few
//! widget helpers that need per-state colors.
#![forbid(unsafe_code)]

use egui::{
    Button, Color32, CornerRadius, Frame, Margin, Response, RichText, Stroke, Style, TextStyle, Ui,
    Vec2, WidgetText,
};

/// Corner radius of the side panel and the video card.
pub const PANEL_RADIUS: u8 = 14;
/// Corner radius of buttons, list rows, inputs and the status label.
pub const CONTROL_RADIUS: u8 = 8;
/// Width of the side panel, border included.
pub const SIDEBAR_WIDTH: f32 = 340.0;
/// Gap between the window edge and the panels, and between the panels.
pub const WINDOW_MARGIN: i8 = 16;
pub const PANEL_GAP: i8 = 14;
pub const PANEL_PADDING: i8 = 16;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const WINDOW: Color32 = rgb(0x0d1117);
pub const PANEL: Color32 = rgb(0x151b24);
pub const BORDER: Color32 = rgb(0x273142);
pub const TEXT: Color32 = rgb(0xdbe4ee);
pub const TITLE: Color32 = rgb(0xf8fafc);
pub const MUTED: Color32 = rgb(0x8290a3);
pub const SECTION: Color32 = rgb(0x8b98a8);
pub const ACCENT: Color32 = rgb(0x2563eb);
pub const ACCENT_BORDER: Color32 = rgb(0x3b82f6);
pub const ACCENT_HOVER: Color32 = rgb(0x1d4ed8);
pub const ACCENT_PRESSED: Color32 = rgb(0x1e40af);
pub const SELECTION: Color32 = rgb(0x1d4ed8);
pub const BUTTON_FILL: Color32 = rgb(0x202938);
pub const BUTTON_BORDER: Color32 = rgb(0x334155);
pub const BUTTON_TEXT: Color32 = rgb(0xe6edf3);
pub const BUTTON_HOVER: Color32 = rgb(0x283445);
pub const BUTTON_HOVER_BORDER: Color32 = rgb(0x475569);
pub const BUTTON_PRESSED: Color32 = rgb(0x17202d);
pub const SECONDARY_TEXT: Color32 = rgb(0x94a3b8);
pub const LIST_TEXT: Color32 = rgb(0xcbd5e1);
pub const LIST_HOVER: Color32 = rgb(0x1e2938);
/// Semi-transparent backdrop of everything floating over the video.
pub const FLOAT: Color32 = Color32::from_rgba_premultiplied(17, 17, 17, 220);
pub const DISABLED_TEXT: Color32 = rgb(0x7a7a7a);
pub const INPUT_FILL: Color32 = rgb(0x0f141c);
pub const STATUS_FILL: Color32 = rgb(0x101722);
pub const STATUS_BORDER: Color32 = rgb(0x243043);

fn radius(value: u8) -> CornerRadius {
    CornerRadius::same(value)
}

/// Applies the dark theme to `ctx`.
pub fn apply(ctx: &egui::Context) {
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
    visuals.selection.bg_fill = SELECTION;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = PANEL;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    for (state, fill, border, text) in [
        (
            &mut widgets.inactive,
            BUTTON_FILL,
            BUTTON_BORDER,
            BUTTON_TEXT,
        ),
        (
            &mut widgets.hovered,
            BUTTON_HOVER,
            BUTTON_HOVER_BORDER,
            BUTTON_TEXT,
        ),
        (
            &mut widgets.active,
            BUTTON_PRESSED,
            BUTTON_HOVER_BORDER,
            BUTTON_TEXT,
        ),
        (&mut widgets.open, BUTTON_FILL, BUTTON_BORDER, BUTTON_TEXT),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, border);
        state.fg_stroke = Stroke::new(1.0, text);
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

/// The page background that surrounds the two cards.
pub fn root_frame() -> Frame {
    Frame::new().fill(WINDOW)
}

/// Background and border of the sidebar card.
pub fn side_card_frame() -> Frame {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(radius(PANEL_RADIUS))
        .inner_margin(Margin::same(PANEL_PADDING))
}

/// The black video card with its 1 px border.
pub fn video_card_frame() -> Frame {
    Frame::new()
        .fill(Color32::BLACK)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(radius(PANEL_RADIUS))
}

pub fn title(text: &str) -> RichText {
    RichText::new(text).size(22.0).strong().color(TITLE)
}

pub fn dialog_title(text: &str) -> RichText {
    RichText::new(text).size(20.0).strong().color(TITLE)
}

pub fn subtitle(text: &str) -> RichText {
    RichText::new(text).size(11.0).color(MUTED)
}

pub fn section_label(text: &str) -> RichText {
    RichText::new(text)
        .size(10.0)
        .strong()
        .color(SECTION)
        .extra_letter_spacing(1.0)
}

/// Runs `add` with the button colors of one variant.
fn with_button_colors<R>(
    ui: &mut Ui,
    colors: [(Color32, Color32); 3],
    text: Color32,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for (state, (fill, border)) in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ]
        .into_iter()
        .zip(colors)
        {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, border);
            state.fg_stroke = Stroke::new(1.0, text);
        }
        add(ui)
    })
    .inner
}

/// Full-width blue button (Start/Stop, dialog OK).
pub fn primary_button(ui: &mut Ui, enabled: bool, text: impl Into<WidgetText>) -> Response {
    let text = text.into();
    let colors = [
        (ACCENT, ACCENT_BORDER),
        (ACCENT_HOVER, ACCENT_BORDER),
        (ACCENT_PRESSED, ACCENT_BORDER),
    ];
    with_button_colors(ui, colors, Color32::WHITE, |ui| {
        let width = ui.available_width();
        let button = Button::new(text.strong()).min_size(Vec2::new(width, 34.0));
        ui.add_enabled(enabled, button)
    })
}

/// Full-width transparent button (`Login ulang`).
pub fn secondary_button(ui: &mut Ui, enabled: bool, text: impl Into<WidgetText>) -> Response {
    let colors = [
        (Color32::TRANSPARENT, BUTTON_BORDER),
        (LIST_HOVER, BUTTON_HOVER_BORDER),
        (BUTTON_PRESSED, BUTTON_HOVER_BORDER),
    ];
    with_button_colors(ui, colors, SECONDARY_TEXT, |ui| {
        let width = ui.available_width();
        let button = Button::new(text).min_size(Vec2::new(width, 34.0));
        ui.add_enabled(enabled, button)
    })
}

/// The status line: a bordered box with wrapped muted text, at least 44 px high.
pub fn status_label(ui: &mut Ui, text: &str) -> Response {
    Frame::new()
        .fill(STATUS_FILL)
        .stroke(Stroke::new(1.0, STATUS_BORDER))
        .corner_radius(radius(CONTROL_RADIUS))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(28.0);
            ui.add(egui::Label::new(RichText::new(text).color(SECONDARY_TEXT)).wrap());
        })
        .response
}

#[cfg(test)]
mod tests;

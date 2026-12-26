use super::*;

#[test]
fn palette_matches_the_python_stylesheet() {
    let expected = [
        (WINDOW, [0x0d, 0x11, 0x17]),
        (PANEL, [0x15, 0x1b, 0x24]),
        (BORDER, [0x27, 0x31, 0x42]),
        (TEXT, [0xdb, 0xe4, 0xee]),
        (MUTED, [0x82, 0x90, 0xa3]),
        (ACCENT, [0x25, 0x63, 0xeb]),
        (ACCENT_HOVER, [0x1d, 0x4e, 0xd8]),
        (SELECTION, [0x1d, 0x4e, 0xd8]),
        (BUTTON_FILL, [0x20, 0x29, 0x38]),
        (BUTTON_BORDER, [0x33, 0x41, 0x55]),
        (STATUS_FILL, [0x10, 0x17, 0x22]),
        (STATUS_BORDER, [0x24, 0x30, 0x43]),
    ];
    for (color, [r, g, b]) in expected {
        assert_eq!(color, Color32::from_rgb(r, g, b));
    }
}

#[test]
fn configure_applies_colors_and_radii() {
    let mut style = Style::default();
    configure(&mut style);
    let v = &style.visuals;
    assert_eq!(v.panel_fill, WINDOW);
    assert_eq!(v.window_fill, PANEL);
    assert_eq!(v.selection.bg_fill, SELECTION);
    assert_eq!(v.override_text_color, Some(TEXT));
    assert_eq!(v.widgets.inactive.weak_bg_fill, BUTTON_FILL);
    assert_eq!(v.widgets.inactive.bg_stroke.color, BUTTON_BORDER);
    assert_eq!(v.widgets.inactive.corner_radius, CornerRadius::same(8));
    assert_eq!(v.window_corner_radius, CornerRadius::same(14));
}

#[test]
fn frames_use_the_card_radius_and_border() {
    let side = side_card_frame();
    assert_eq!(side.fill, PANEL);
    assert_eq!(side.stroke, Stroke::new(1.0, BORDER));
    assert_eq!(side.corner_radius, CornerRadius::same(14));
    assert_eq!(side.inner_margin, Margin::same(16));
    let video = video_card_frame();
    assert_eq!(video.fill, Color32::BLACK);
    assert_eq!(video.stroke, Stroke::new(1.0, BORDER));
}

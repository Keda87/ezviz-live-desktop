use super::*;

/// WCAG relative luminance of an opaque color.
fn luminance(color: Color32) -> f32 {
    let linear = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn text_colors_reach_4_5_to_1_on_their_backgrounds() {
    // `blend` over white is the worst case behind a floating panel.
    let float_over_white = Color32::WHITE.blend(FLOAT);
    for (text, background) in [
        (TEXT, WINDOW),
        (TEXT, PANEL),
        (TEXT, BUTTON_HOVER),
        (TEXT, float_over_white),
        (TEXT, PANEL.blend(ACCENT_TINT)),
        (MUTED, PANEL),
        (MUTED, PANEL.blend(ACCENT_TINT)),
        (ERROR, WINDOW),
        (ON_ACCENT, ACCENT),
        (ON_ACCENT, ACCENT_HOVER),
    ] {
        let ratio = contrast(text, background);
        assert!(ratio >= 4.5, "{text:?} on {background:?}: {ratio}");
    }
}

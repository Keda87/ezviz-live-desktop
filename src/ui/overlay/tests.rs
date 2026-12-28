use super::*;

#[test]
fn controls_stay_until_three_idle_seconds_then_fade_out() {
    assert_eq!(fade_opacity(0.0, true, false, false), 1.0);
    assert_eq!(fade_opacity(IDLE_SECS, true, false, false), 1.0);
    let halfway = fade_opacity(IDLE_SECS + FADE_SECS / 2.0, true, false, false);
    assert!((halfway - 0.5).abs() < 1e-3, "{halfway}");
    assert_eq!(fade_opacity(IDLE_SECS + 10.0, true, false, false), 0.0);
}

#[test]
fn the_recording_time_gains_hours_when_needed() {
    assert_eq!(clock(0), "00:00");
    assert_eq!(clock(754), "12:34");
    assert_eq!(clock(3 * 3600 + 5 * 60 + 9), "3:05:09");
}

#[test]
fn controls_never_fade_when_not_playing_held_or_hovered() {
    for (playing, held, hovered) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        assert_eq!(fade_opacity(60.0, playing, held, hovered), 1.0);
    }
}

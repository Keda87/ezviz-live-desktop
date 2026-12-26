use super::*;
use PtzDirection::*;

/// Knob offset at `degrees` clockwise from the right, `length` of the travel.
fn at(degrees: f32, length: f32) -> Vec2 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    vec2(cos, sin) * length
}

fn drive(direction: PtzDirection, speed: u8) -> Option<Intent> {
    Some(Intent::PtzDrive { direction, speed })
}

#[test]
fn angle_maps_to_eight_sectors() {
    for (index, direction) in SECTORS.into_iter().enumerate() {
        let mut stick = Stick::default();
        let offset = at(index as f32 * 45.0 + 20.0, 1.0);
        assert_eq!(stick.update(offset, 4, 0.0), drive(direction, 4));
    }
}

#[test]
fn distance_maps_from_one_to_the_maximum_speed() {
    for (length, speed) in [(0.21, 1), (0.45, 2), (0.65, 3), (0.99, 4), (1.0, 4)] {
        let mut stick = Stick::default();
        assert_eq!(stick.update(at(0.0, length), 4, 0.0), drive(Right, speed));
    }
    assert_eq!(
        Stick::default().update(at(0.0, 1.0), 10, 0.0),
        drive(Right, 10)
    );
}

#[test]
fn the_dead_zone_never_moves_and_stops_at_once() {
    let mut stick = Stick::default();
    assert_eq!(stick.update(at(0.0, 0.19), 4, 0.0), None);
    assert_eq!(stick.update(at(0.0, 0.5), 4, 0.01), drive(Right, 2));
    assert_eq!(
        stick.update(at(0.0, 0.1), 4, 0.02),
        Some(Intent::PtzRelease)
    );
    assert_eq!(stick.release(), None);
}

#[test]
fn a_change_waits_until_stable_or_until_the_interval_passed() {
    let mut stick = Stick::default();
    assert_eq!(stick.update(at(0.0, 1.0), 4, 0.0), drive(Right, 4));
    assert_eq!(stick.update(at(90.0, 1.0), 4, 0.05), None);
    assert!((stick.due_in(0.05).unwrap() - STABLE_SECS).abs() < 1e-9);
    assert_eq!(stick.update(at(90.0, 1.0), 4, 0.21), drive(Down, 4));

    // Ever-changing aim: still sent once 300 ms passed since the last command.
    assert_eq!(stick.update(at(180.0, 1.0), 4, 0.30), None);
    assert_eq!(stick.update(at(270.0, 1.0), 4, 0.40), None);
    assert_eq!(stick.update(at(0.0, 1.0), 4, 0.52), drive(Right, 4));
}

#[test]
fn jitter_at_a_boundary_changes_nothing() {
    let mut stick = Stick::default();
    // Speed boundary between 2 and 3 is at 0.6; sector boundary at 22.5°.
    assert_eq!(stick.update(at(20.0, 0.59), 4, 0.0), drive(Right, 2));
    for step in 1..20 {
        let (angle, length) = if step % 2 == 0 {
            (20.0, 0.59)
        } else {
            (26.0, 0.63)
        };
        assert_eq!(stick.update(at(angle, length), 4, f64::from(step)), None);
    }
}

#[test]
fn release_stops_immediately_and_the_next_press_starts_immediately() {
    let mut stick = Stick::default();
    stick.update(at(0.0, 1.0), 4, 0.0);
    assert_eq!(stick.release(), Some(Intent::PtzRelease));
    assert_eq!(stick.update(at(180.0, 1.0), 4, 0.01), drive(Left, 4));
}

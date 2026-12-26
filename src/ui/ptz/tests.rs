use super::*;
use PtzDirection::*;

#[test]
fn pressing_from_idle_emits_a_press() {
    assert_eq!(edges(None, Some(Up)), vec![Intent::PtzPress(Up)]);
}

#[test]
fn releasing_emits_a_release() {
    assert_eq!(edges(Some(Up), None), vec![Intent::PtzRelease]);
}

#[test]
fn holding_or_staying_idle_emits_nothing() {
    assert!(edges(Some(Left), Some(Left)).is_empty());
    assert!(edges(None, None).is_empty());
}

#[test]
fn switching_buttons_releases_before_pressing() {
    assert_eq!(
        edges(Some(Up), Some(Down)),
        vec![Intent::PtzRelease, Intent::PtzPress(Down)]
    );
}

#[test]
fn every_direction_has_a_distinct_label_and_unit_vector() {
    let mut labels: Vec<&str> = PtzDirection::ALL.iter().map(|d| label(*d)).collect();
    labels.sort_unstable();
    labels.dedup();
    assert_eq!(labels.len(), 8);
    for direction in PtzDirection::ALL {
        assert!((vector(direction).length() - 1.0).abs() < 1e-5);
    }
    assert_eq!(vector(Up), Vec2::new(0.0, -1.0));
    assert!(vector(DownRight).x > 0.0 && vector(DownRight).y > 0.0);
}

#[test]
fn layout_contains_each_direction_once_around_an_empty_center() {
    let cells: Vec<Option<PtzDirection>> = LAYOUT.iter().flatten().copied().collect();
    assert_eq!(cells[4], None);
    let mut directions: Vec<PtzDirection> = cells.into_iter().flatten().collect();
    directions.sort_by_key(|d| format!("{d:?}"));
    let mut all = PtzDirection::ALL.to_vec();
    all.sort_by_key(|d| format!("{d:?}"));
    assert_eq!(directions, all);
}

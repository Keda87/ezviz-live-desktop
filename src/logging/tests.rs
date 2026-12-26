use super::*;

#[test]
fn large_file_is_truncated_small_file_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ezviz-live.log");
    fs::write(&path, vec![b'x'; 11]).unwrap();
    assert!(
        !truncate_if_large(&path, 11).unwrap(),
        "exactly at the limit is kept"
    );
    assert_eq!(fs::metadata(&path).unwrap().len(), 11);
    assert!(truncate_if_large(&path, 10).unwrap());
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
}

#[test]
fn missing_file_is_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!truncate_if_large(&dir.path().join("absent.log"), 10).unwrap());
}

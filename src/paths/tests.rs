use super::*;
use std::fs;

fn platform(root: &Path) -> Option<PathBuf> {
    Some(root.join("platform-data"))
}

#[test]
fn default_layout_lives_in_the_platform_data_dir() {
    let exe = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::resolve(false, None, exe.path(), platform(home.path()));
    let data = home.path().join("platform-data");
    assert!(!paths.portable);
    assert_eq!(paths.data_dir, data);
    assert_eq!(paths.token_file, data.join("ezviz_token.json"));
    assert_eq!(paths.logs_dir, data.join("logs"));
    assert_eq!(paths.log_file, data.join("logs").join("ezviz-live.log"));
    assert_eq!(paths.runtime_dir, data.join("runtime"));
}

#[test]
fn portable_flag_moves_everything_next_to_the_executable() {
    let exe = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::resolve(true, None, exe.path(), platform(home.path()));
    let data = exe.path().join("ezviz-live-data");
    assert!(paths.portable);
    assert_eq!(paths.data_dir, data);
    assert_eq!(paths.token_file, data.join("ezviz_token.json"));
    assert_eq!(paths.log_file, data.join("logs").join("ezviz-live.log"));
}

#[test]
fn marker_file_enables_portable_mode() {
    let exe = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    fs::write(exe.path().join("ezviz-live.portable"), b"").unwrap();
    let paths = Paths::resolve(false, None, exe.path(), platform(home.path()));
    assert!(paths.portable);
    assert_eq!(paths.data_dir, exe.path().join("ezviz-live-data"));
}

#[test]
fn a_directory_named_like_the_marker_does_not_count() {
    let exe = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    fs::create_dir(exe.path().join("ezviz-live.portable")).unwrap();
    let paths = Paths::resolve(false, None, exe.path(), platform(home.path()));
    assert!(!paths.portable);
}

#[test]
fn token_file_override_replaces_only_the_token_location() {
    let exe = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let custom = home.path().join("elsewhere.json");
    let paths = Paths::resolve(
        false,
        Some(custom.clone()),
        exe.path(),
        platform(home.path()),
    );
    assert_eq!(paths.token_file, custom);
    assert_eq!(
        paths.logs_dir,
        home.path().join("platform-data").join("logs")
    );
    // Also in portable mode.
    let paths = Paths::resolve(
        true,
        Some(custom.clone()),
        exe.path(),
        platform(home.path()),
    );
    assert_eq!(paths.token_file, custom);
    assert_eq!(
        paths.logs_dir,
        exe.path().join("ezviz-live-data").join("logs")
    );
}

#[test]
fn missing_platform_dir_falls_back_to_the_portable_layout() {
    let exe = tempfile::tempdir().unwrap();
    let paths = Paths::resolve(false, None, exe.path(), None);
    assert!(paths.portable);
    assert_eq!(paths.data_dir, exe.path().join("ezviz-live-data"));
}

#[test]
fn ensure_dirs_creates_the_logs_directory_and_has_token_checks_the_file() {
    let exe = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::resolve(false, None, exe.path(), platform(home.path()));
    assert!(!paths.logs_dir.exists());
    paths.ensure_dirs().unwrap();
    paths.ensure_dirs().unwrap(); // idempotent
    assert!(paths.logs_dir.is_dir());

    assert!(!paths.has_token());
    fs::write(&paths.token_file, b"{}").unwrap();
    assert!(paths.has_token());
}

#[test]
fn captures_go_to_the_downloads_folder_unless_portable_or_missing() {
    let exe = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let downloads = home.path().join("Unduhan");
    let paths = Paths::resolve(false, None, exe.path(), platform(home.path()));
    assert_eq!(paths.captures_dir(Some(downloads.clone())), downloads);
    assert_eq!(paths.captures_dir(None), paths.data_dir.join("captures"));

    let paths = Paths::resolve(true, None, exe.path(), platform(home.path()));
    let dir = paths.captures_dir(Some(downloads));
    assert_eq!(dir, paths.data_dir.join("captures"));
}

#[test]
fn platform_data_dir_is_named_after_the_application() {
    if let Some(dir) = Paths::platform_data_dir() {
        assert!(dir.to_string_lossy().contains("ezviz-live"), "{dir:?}");
    }
}

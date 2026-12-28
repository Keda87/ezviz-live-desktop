//! Files for screenshots and recordings, and the names they get.
#![forbid(unsafe_code)]

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Longest part of a camera name used in a file name, in characters.
const MAX_NAME: usize = 60;

/// The current local time in the form used in file names.
pub fn timestamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H.%M.%S").to_string()
}

/// Creates an empty `<camera> <stamp>.<extension>` in `dir` and returns its
/// path, so that nothing is ever overwritten.
pub fn reserve(dir: &Path, camera: &str, stamp: &str, extension: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let stem = format!("{} {stamp}", file_name_part(camera));
    let mut path = dir.join(format!("{stem}.{extension}"));
    let mut copy = 1;
    loop {
        match File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                copy += 1;
                path = dir.join(format!("{stem} ({copy}).{extension}"));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Bytes at the start of a recording that hold its first cluster, if any. The
/// header before it takes less than 1 KiB plus the codec parameters.
const HEADER_SCAN: u64 = 64 * 1024;
/// Matroska element id of a cluster, which holds the packets.
const CLUSTER_ID: [u8; 4] = [0x1f, 0x43, 0xb6, 0x75];

/// Whether `path` holds a picture or video. mpv writes the header of a
/// recording at once, so a non-empty `.mkv` can still be without any packet.
pub fn has_media(path: &Path) -> bool {
    if path.extension().is_none_or(|extension| extension != "mkv") {
        return size(path) > 0;
    }
    let mut start = Vec::new();
    File::open(path)
        .and_then(|file| file.take(HEADER_SCAN).read_to_end(&mut start))
        .is_ok()
        && start.windows(CLUSTER_ID.len()).any(|id| id == CLUSTER_ID)
}

/// Size of a file, 0 when it cannot be read.
pub fn size(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Removes a reserved file that got no media. One with media is kept even
/// after a failure: the part before it can still be watched.
pub fn discard_empty(path: &Path) {
    if !has_media(path)
        && let Err(error) = fs::remove_file(path)
    {
        tracing::debug!(%error, "cannot remove an empty capture file");
    }
}

/// `name` without characters that a file system may refuse.
fn file_name_part(name: &str) -> String {
    let clean: String = name
        .trim()
        .chars()
        .take(MAX_NAME)
        .map(|c| match c {
            ' ' | '-' | '_' => c,
            c if c.is_alphanumeric() => c,
            _ => '_',
        })
        .collect();
    if clean.is_empty() {
        "Kamera".to_owned()
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_names_cannot_leave_the_directory_or_break_the_file_name() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("new").join("folder");
        let path = reserve(&target, "../Pintu: depan?", "2026-01-02 03.04.05", "png").unwrap();
        assert_eq!(
            path,
            target.join("___Pintu_ depan_ 2026-01-02 03.04.05.png")
        );
        let path = reserve(&target, "  ", "x", "mkv").unwrap();
        assert_eq!(path, target.join("Kamera x.mkv"));
    }

    #[test]
    fn a_second_file_in_the_same_second_never_overwrites_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let first = reserve(dir.path(), "Garasi", "x", "png").unwrap();
        fs::write(&first, b"picture").unwrap();
        let second = reserve(dir.path(), "Garasi", "x", "png").unwrap();
        assert_eq!(second, dir.path().join("Garasi x (2).png"));

        discard_empty(&first);
        discard_empty(&second);
        assert!(first.exists(), "a file with data is kept");
        assert!(!second.exists());
    }

    #[test]
    fn a_recording_with_only_a_header_is_not_media() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mkv");
        fs::write(&path, [0x1a, 0x45, 0xdf, 0xa3, 0, 0, 0]).unwrap();
        assert!(!has_media(&path));
        discard_empty(&path);
        assert!(!path.exists());

        fs::write(&path, [0x1a, 0x45, 0xdf, 0xa3, 0x1f, 0x43, 0xb6, 0x75, 1]).unwrap();
        assert!(has_media(&path));
        discard_empty(&path);
        assert!(path.exists());
    }

    #[test]
    fn a_directory_that_cannot_be_created_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, b"").unwrap();
        assert!(reserve(&file, "Garasi", "x", "png").is_err());
    }
}

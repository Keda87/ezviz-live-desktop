//! R8 soak test of screenshots and recordings. This file holds a single test so
//! that no other test thread distorts the thread and fd counts.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::time::{Duration, Instant};

use ezviz_live::player::loader;
use ezviz_live::player::mpv::{Mpv, PlayerEvent};

fn count(dir: &str) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

fn wait_for(mpv: &Mpv, wanted: impl Fn(&PlayerEvent) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let event = mpv.recv_timeout(left).expect("an event within 10 s");
        if wanted(&event) {
            return;
        }
    }
}

/// One screenshot and one recording, both waited for.
fn capture(mpv: &Mpv, dir: &Path, id: u64) {
    let shot = dir.join(format!("{id}.png"));
    let recording = dir.join(format!("{id}.mkv"));
    let done = |id| move |e: &PlayerEvent| *e == PlayerEvent::CommandDone { id, error: None };
    mpv.screenshot(2 * id, &shot).unwrap();
    wait_for(mpv, done(2 * id));
    mpv.start_recording(2 * id + 1, &recording).unwrap();
    mpv.stop_recording().unwrap();
    wait_for(mpv, done(2 * id + 1));
    for path in [shot, recording] {
        assert!(std::fs::metadata(&path).unwrap().len() > 0, "{path:?}");
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn captures_leave_no_threads_or_fds_behind() {
    let lib = match loader::load() {
        Ok(lib) => lib,
        Err(err) => {
            eprintln!("SKIPPED captures_leave_no_threads_or_fds_behind: {err}");
            return;
        }
    };
    let dir = tempfile::tempdir().unwrap();
    // mpv cannot record its own test sources, so this needs an encoded file.
    let clip = dir.path().join("clip.ts");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc=duration=20:size=320x240:rate=25")
        .args(["-c:v", "libx264", "-bf", "0", "-g", "25"])
        .arg(&clip)
        .status();
    if !made.is_ok_and(|status| status.success()) {
        eprintln!("SKIPPED captures_leave_no_threads_or_fds_behind: no ffmpeg with libx264");
        return;
    }
    let play = || {
        let options = [
            ("vo", "null"),
            ("ao", "null"),
            ("hwdec", "no"),
            ("cache", "yes"),
        ];
        let mpv = Mpv::new(lib.clone(), &options, || {}).expect("mpv starts");
        mpv.load(clip.to_str().unwrap()).unwrap();
        wait_for(&mpv, |e| *e == PlayerEvent::PlaybackRestart);
        mpv
    };
    // Warm-up: libraries start process-wide helper threads on first use.
    let mpv = play();
    capture(&mpv, dir.path(), 0);
    drop(mpv);
    let (threads, fds) = (count("/proc/self/task"), count("/proc/self/fd"));

    let mpv = play();
    capture(&mpv, dir.path(), 0);
    let open_fds = count("/proc/self/fd");
    for id in 1..=30 {
        capture(&mpv, dir.path(), id);
    }
    assert_eq!(count("/proc/self/fd"), open_fds, "fds while playing");
    drop(mpv);

    // Dropping the core also ends a recording that is still running.
    let mpv = play();
    let path = dir.path().join("running.mkv");
    mpv.start_recording(1, &path).unwrap();
    drop(mpv);
    assert_eq!(count("/proc/self/task"), threads, "threads after drop");
    assert_eq!(count("/proc/self/fd"), fds, "fds after drop");
}

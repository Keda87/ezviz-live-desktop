//! Thread hygiene of `Mpv` (spec R1, R5). This file holds a single test so that
//! no other test thread can change the process thread count while it runs.
#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Duration;

use ezviz_live::player::loader;
use ezviz_live::player::mpv::{Mpv, PlayerEvent};

const LONG_CLIP: &str = "av://lavfi:testsrc=size=160x120:rate=25:duration=600";

fn thread_count() -> usize {
    std::fs::read_dir("/proc/self/task").unwrap().count()
}

fn create_play_drop(lib: &Arc<loader::Libmpv>) {
    let options = [("vo", "null"), ("ao", "null"), ("hwdec", "no")];
    let mpv = Mpv::new(Arc::clone(lib), &options, || {}).expect("mpv starts");
    mpv.load(LONG_CLIP).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match mpv.recv_timeout(left) {
            Some(PlayerEvent::FileLoaded) => break,
            Some(_) => continue,
            None => panic!("no FileLoaded within 10 s"),
        }
    }
    // Dropped here: stop, signal, join the event thread, destroy the core.
}

#[test]
fn twenty_create_play_drop_cycles_leave_the_thread_count_unchanged() {
    let lib = match loader::load() {
        Ok(lib) => lib,
        Err(err) => {
            eprintln!("SKIPPED twenty_create_play_drop_cycles: {err}");
            return;
        }
    };
    // Warm-up: libraries start process-wide helper threads on first use.
    create_play_drop(&lib);
    let baseline = thread_count();
    for _ in 0..20 {
        create_play_drop(&lib);
    }
    assert_eq!(thread_count(), baseline);
}

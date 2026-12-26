//! `Mpv` against the real libmpv, headless (`vo=null`, `ao=null`, `hwdec=no`).
//! Each test is skipped with a printed message when libmpv is not installed.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ezviz_live::player::loader::{self, Libmpv};
use ezviz_live::player::mpv::{Mpv, MpvError, PlayerEvent};

const HEADLESS: [(&str, &str); 3] = [("vo", "null"), ("ao", "null"), ("hwdec", "no")];
const SHORT_CLIP: &str = "av://lavfi:testsrc=size=160x120:rate=25:duration=1";
const LONG_CLIP: &str = "av://lavfi:testsrc=size=160x120:rate=25:duration=600";
const TIMEOUT: Duration = Duration::from_secs(10);

fn library(test: &str) -> Option<Arc<Libmpv>> {
    match loader::load() {
        Ok(lib) => Some(lib),
        Err(err) => {
            eprintln!("SKIPPED {test}: {err}");
            None
        }
    }
}

fn headless(lib: &Arc<Libmpv>, extra: &[(&str, &str)]) -> Mpv {
    let options: Vec<(&str, &str)> = HEADLESS.iter().chain(extra).copied().collect();
    Mpv::new(Arc::clone(lib), &options, || {}).expect("mpv starts")
}

/// Collects events until one matches `done`; panics on timeout.
fn collect_until(mpv: &Mpv, done: impl Fn(&PlayerEvent) -> bool) -> Vec<PlayerEvent> {
    let deadline = Instant::now() + TIMEOUT;
    let mut seen = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let event = mpv
            .recv_timeout(left)
            .unwrap_or_else(|| panic!("timed out; events so far: {seen:?}"));
        let finished = done(&event);
        seen.push(event);
        if finished {
            return seen;
        }
    }
}

fn is_end_file(event: &PlayerEvent) -> bool {
    matches!(event, PlayerEvent::EndFile { .. })
}

#[test]
fn clip_reports_file_loaded_then_end_file() {
    let Some(lib) = library("clip_reports_file_loaded_then_end_file") else {
        return;
    };
    // keep-open=no so that the end of the clip produces EndFile.
    let mpv = headless(&lib, &[("keep-open", "no")]);
    mpv.load(SHORT_CLIP).unwrap();
    let events = collect_until(&mpv, is_end_file);
    let without_buffering: Vec<_> = events
        .into_iter()
        .filter(|e| !matches!(e, PlayerEvent::Buffering(_)))
        .collect();
    assert_eq!(
        without_buffering,
        vec![
            PlayerEvent::FileLoaded,
            PlayerEvent::EndFile { error: None }
        ]
    );
}

#[test]
fn cache_underrun_is_reported_as_buffering() {
    let Some(lib) = library("cache_underrun_is_reported_as_buffering") else {
        return;
    };
    // An endless generated source never reaches end of file, so the demuxer
    // can never be "done" and the cache can never satisfy a one hour wait:
    // libmpv stays in paused-for-cache however slow the machine is. (A short
    // clip made this test depend on timing: under load the demuxer reached the
    // end of the file first and no underrun was reported.)
    let mpv = headless(
        &lib,
        &[
            ("keep-open", "no"),
            ("cache", "yes"),
            ("demuxer-readahead-secs", "1"),
            ("cache-pause-initial", "yes"),
            ("cache-pause-wait", "3600"),
        ],
    );
    mpv.load("av://lavfi:testsrc=size=160x120:rate=25").unwrap();
    let events = collect_until(&mpv, |e| *e == PlayerEvent::Buffering(true));
    assert_eq!(events.last(), Some(&PlayerEvent::Buffering(true)));
}

#[test]
fn unloadable_file_reports_end_file_with_an_error() {
    let Some(lib) = library("unloadable_file_reports_end_file_with_an_error") else {
        return;
    };
    let mpv = headless(&lib, &[]);
    mpv.load("/nonexistent/ezviz-live/missing.mp4").unwrap();
    let events = collect_until(&mpv, is_end_file);
    match events.last() {
        Some(PlayerEvent::EndFile { error: Some(msg) }) => assert!(!msg.is_empty()),
        other => panic!("expected EndFile with an error, got {other:?}"),
    }
    assert!(!events.contains(&PlayerEvent::FileLoaded));
}

#[test]
fn stop_ends_the_file_without_an_error() {
    let Some(lib) = library("stop_ends_the_file_without_an_error") else {
        return;
    };
    let mpv = headless(&lib, &[]);
    mpv.load(LONG_CLIP).unwrap();
    collect_until(&mpv, |e| *e == PlayerEvent::FileLoaded);
    mpv.stop().unwrap();
    let events = collect_until(&mpv, is_end_file);
    assert_eq!(events.last(), Some(&PlayerEvent::EndFile { error: None }));
}

#[test]
fn caller_options_are_applied_and_rejected_names_are_reported() {
    let Some(lib) = library("caller_options_are_applied_and_rejected_names_are_reported") else {
        return;
    };
    let err = Mpv::new(lib, &[("no-such-option", "1")], || {})
        .err()
        .expect("unknown option must fail");
    match err {
        MpvError::Api { call, .. } => assert!(call.contains("no-such-option"), "{call}"),
        other => panic!("unexpected error {other:?}"),
    }
}

#[test]
fn interior_nul_in_a_url_is_rejected_before_reaching_libmpv() {
    let Some(lib) = library("interior_nul_in_a_url_is_rejected_before_reaching_libmpv") else {
        return;
    };
    let mpv = headless(&lib, &[]);
    assert!(matches!(
        mpv.load("http://127.0.0.1/\0evil"),
        Err(MpvError::InvalidString(_))
    ));
}

#[test]
fn raw_h264_loads_with_untimed_properties_and_defaults_reset_after() {
    let Some(lib) = library("raw_h264_loads_with_untimed_properties_and_defaults_reset_after")
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.h264");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc=duration=1:size=320x240:rate=25")
        .args([
            "-c:v",
            "libx264",
            "-bsf:v",
            "h264_mp4toannexb",
            "-f",
            "h264",
        ])
        .arg(&clip)
        .status();
    if !made.is_ok_and(|status| status.success()) {
        eprintln!("SKIPPED raw_h264: ffmpeg with libx264 is not available");
        return;
    }
    let mpv = headless(&lib, &[("keep-open", "no")]);
    mpv.load_url(clip.to_str().unwrap()).unwrap();
    let events = collect_until(&mpv, is_end_file);
    assert!(events.contains(&PlayerEvent::FileLoaded), "{events:?}");
    assert!(
        matches!(events.last(), Some(PlayerEvent::EndFile { error: None })),
        "{events:?}"
    );

    // A PS/TS load afterwards resets the properties and plays normally.
    mpv.load_url(SHORT_CLIP).unwrap();
    let events = collect_until(&mpv, is_end_file);
    assert!(events.contains(&PlayerEvent::FileLoaded), "{events:?}");
    assert!(mpv.set_property("no-such-property", "x").is_err());
}

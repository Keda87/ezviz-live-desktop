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
        .filter(|e| !matches!(e, PlayerEvent::Buffering(_) | PlayerEvent::PlaybackRestart))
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
fn raw_h264_options_do_not_leak_into_the_next_load() {
    let Some(lib) = library("raw_h264_options_do_not_leak_into_the_next_load") else {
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

    // A PS/TS load afterwards has the defaults back and plays normally.
    mpv.load_url(SHORT_CLIP).unwrap();
    let events = collect_until(&mpv, is_end_file);
    assert!(events.contains(&PlayerEvent::FileLoaded), "{events:?}");
    assert!(mpv.set_property("no-such-property", "x").is_err());
}

/// Encodes a two second clip, or returns `None` when ffmpeg cannot.
fn clip(path: &std::path::Path, args: &[&str]) -> Option<()> {
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc=duration=2:size=320x240:rate=25")
        .args(["-c:v", "libx264", "-bf", "0", "-g", "25"])
        .args(args)
        .arg(path)
        .status();
    status.is_ok_and(|status| status.success()).then_some(())
}

#[test]
fn a_raw_live_stream_buffers_only_when_the_camera_really_stalls() {
    use std::io::{Read, Write};

    let test = "a_raw_live_stream_buffers_only_when_the_camera_really_stalls";
    let Some(lib) = library(test) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("clip.h264");
    if clip(&source, &["-f", "h264"]).is_none() {
        eprintln!("SKIPPED {test}: ffmpeg with libx264 is not available");
        return;
    }
    let data = std::fs::read(source).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/live.h264", listener.local_addr().unwrap());
    // Arrives a little at a time like a camera, with one long pause.
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
        for (i, part) in data.chunks(data.len().div_ceil(50)).enumerate() {
            std::thread::sleep(Duration::from_millis(if i == 30 { 3000 } else { 60 }));
            if stream.write_all(part).is_err() {
                return;
            }
        }
    });
    let mpv = headless(&lib, &[("keep-open", "no")]);
    mpv.load_url(&url).unwrap();
    let events = collect_until(&mpv, is_end_file);
    server.join().unwrap();
    let buffering: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, PlayerEvent::Buffering(_)))
        // The initial value of `paused-for-cache`.
        .skip_while(|e| **e == PlayerEvent::Buffering(false))
        .collect();
    let expected = [PlayerEvent::Buffering(true), PlayerEvent::Buffering(false)];
    assert_eq!(buffering, expected.iter().collect::<Vec<_>>());
}

#[test]
fn recordings_of_every_served_format_can_be_played() {
    let test = "recordings_of_every_served_format_can_be_played";
    let Some(lib) = library(test) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    // The extensions ezvizapi serves: MPEG-PS and, from RTP cameras, raw H.264.
    for (source, args) in [
        ("clip.ps", ["-f", "vob"]),
        ("clip.ts", ["-f", "mpegts"]),
        ("clip.h264", ["-f", "h264"]),
    ] {
        let source = dir.path().join(source);
        if clip(&source, &args).is_none() {
            eprintln!("SKIPPED {test}: ffmpeg with libx264 is not available");
            return;
        }
        let recording = source.with_added_extension("mkv");
        // A local file is cached like a network stream only on request.
        let mpv = headless(&lib, &[("cache", "yes")]);
        mpv.load_url(source.to_str().unwrap()).unwrap();
        collect_until(&mpv, |e| *e == PlayerEvent::PlaybackRestart);
        mpv.start_recording(7, &recording).unwrap();
        mpv.stop_recording().unwrap();
        let events = collect_until(&mpv, |e| matches!(e, PlayerEvent::CommandDone { .. }));
        let done = PlayerEvent::CommandDone { id: 7, error: None };
        assert_eq!(events.last(), Some(&done), "{source:?}");
        drop(mpv);

        // Unreadable recordings also load without an error: count the packets.
        let probe = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-count_packets", "-of", "csv=p=0"])
            .args(["-show_entries", "stream=nb_read_packets"])
            .arg(&recording)
            .output()
            .expect("ffprobe comes with ffmpeg");
        let packets = String::from_utf8_lossy(&probe.stdout);
        let packets: u32 = packets.trim().parse().unwrap_or(0);
        assert!(packets >= 20, "{source:?}: {packets} of 50 packets");
        assert!(ezviz_live::capture::has_media(&recording), "{source:?}");
    }
}

#[test]
fn a_recording_that_cannot_be_written_reports_an_error() {
    let test = "a_recording_that_cannot_be_written_reports_an_error";
    let Some(lib) = library(test) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("clip.ps");
    if clip(&source, &["-f", "vob"]).is_none() {
        eprintln!("SKIPPED {test}: ffmpeg with libx264 is not available");
        return;
    }
    let mpv = headless(&lib, &[("cache", "yes")]);
    mpv.load_url(source.to_str().unwrap()).unwrap();
    collect_until(&mpv, |e| *e == PlayerEvent::PlaybackRestart);
    mpv.start_recording(1, &dir.path().join("missing").join("x.mkv"))
        .unwrap();
    let events = collect_until(&mpv, |e| matches!(e, PlayerEvent::CommandDone { .. }));
    assert!(
        matches!(
            events.last(),
            Some(PlayerEvent::CommandDone {
                id: 1,
                error: Some(_)
            })
        ),
        "{events:?}"
    );
}

#[test]
fn a_screenshot_is_a_png_in_video_resolution_and_failures_are_reported() {
    let Some(lib) = library("a_screenshot_is_a_png_in_video_resolution") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mpv = headless(&lib, &[]);
    let done = |id: u64| {
        let events = collect_until(&mpv, |e| matches!(e, PlayerEvent::CommandDone { .. }));
        match events.last() {
            Some(PlayerEvent::CommandDone { id: got, error }) if *got == id => error.clone(),
            other => panic!("unexpected {other:?}"),
        }
    };
    mpv.screenshot(1, &dir.path().join("early.png")).unwrap();
    assert!(done(1).is_some(), "nothing is playing yet");

    mpv.load(LONG_CLIP).unwrap();
    collect_until(&mpv, |e| *e == PlayerEvent::PlaybackRestart);
    let path = dir.path().join("shot.png");
    mpv.screenshot(2, &path).unwrap();
    assert_eq!(done(2), None);
    let file = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
    let reader = png::Decoder::new(file).read_info().unwrap();
    assert_eq!((reader.info().width, reader.info().height), (160, 120));

    mpv.screenshot(3, &dir.path().join("missing").join("x.png"))
        .unwrap();
    assert!(done(3).is_some());
}

/// `/dev/full` refuses every write like a full disk. mpv still reports success.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_is_reported_as_a_recorder_error() {
    let test = "a_full_disk_is_reported_as_a_recorder_error";
    let Some(lib) = library(test) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("clip.ps");
    if clip(&source, &["-f", "vob"]).is_none() {
        eprintln!("SKIPPED {test}: ffmpeg with libx264 is not available");
        return;
    }
    let full = dir.path().join("full.mkv");
    std::os::unix::fs::symlink("/dev/full", &full).unwrap();
    let mpv = headless(&lib, &[("cache", "yes")]);
    mpv.load_url(source.to_str().unwrap()).unwrap();
    collect_until(&mpv, |e| *e == PlayerEvent::PlaybackRestart);
    mpv.start_recording(1, &full).unwrap();
    mpv.stop_recording().unwrap();
    collect_until(&mpv, |e| *e == PlayerEvent::RecorderError);
}

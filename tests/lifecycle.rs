//! R8 soak test and the drop-with-in-flight test. This file holds exactly one
//! test so that no other test thread distorts the thread and fd counts.
#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ezviz_live::backend::mock::{MockBackend, MockScript, StreamScript};
use ezviz_live::backend::{Backend, Wake};
use ezviz_live::state::{Command, Event, Generation, Request, Secret};

fn count(dir: &str) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

fn threads() -> usize {
    count("/proc/self/task")
}

fn fds() -> usize {
    count("/proc/self/fd")
}

/// Polls `condition` for up to 5 s.
fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn request(n: u64, command: Command) -> Request {
    Request {
        generation: Generation(n),
        command,
    }
}

#[test]
fn start_stop_cycles_and_drop_leave_no_threads_or_fds_behind() {
    let wake: Wake = Arc::new(|| {});
    let baseline_threads = threads();
    let baseline_fds = fds();

    // Phase 1: 100 start/stop cycles against a mock stream.
    let mut backend = MockBackend::new(MockScript::instant(), wake.clone()).unwrap();
    for n in 1..=100u64 {
        backend.send(request(
            n,
            Command::StartStream {
                serial: "AA1111111".into(),
                channel: 1,
                decrypt: n % 2 == 0,
            },
        ));
        let mut ready = false;
        eventually("StreamReady", || {
            for response in backend.poll() {
                assert_eq!(response.generation, Generation(n), "no stale events");
                ready |= matches!(response.event, Event::StreamReady { .. });
            }
            ready
        });
        backend.send(request(n, Command::StopStream));
    }
    // Only the request worker remains once the last session is joined.
    eventually("stream threads to be joined", || {
        threads() == baseline_threads + 1
    });
    drop(backend);
    assert_eq!(threads(), baseline_threads, "threads after drop");
    assert_eq!(fds(), baseline_fds, "fds after drop");

    // Phase 2: drop with requests in flight returns within a bound.
    let slow = MockScript {
        latency: Duration::from_secs(60),
        stream: StreamScript::Hang,
        ..MockScript::instant()
    };
    let mut backend = MockBackend::new(slow, wake).unwrap();
    backend.send(request(
        1,
        Command::Login {
            email: "a@b.c".into(),
            password: Secret::new("pw"),
        },
    ));
    backend.send(request(2, Command::LoadChannels));
    backend.send(request(
        3,
        Command::StartStream {
            serial: "AA1111111".into(),
            channel: 1,
            decrypt: false,
        },
    ));
    thread::sleep(Duration::from_millis(100)); // the worker sits inside the 60 s delay
    let started = Instant::now();
    drop(backend);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "drop took {:?}",
        started.elapsed()
    );
    assert_eq!(threads(), baseline_threads, "threads after in-flight drop");
    assert_eq!(fds(), baseline_fds, "fds after in-flight drop");
}

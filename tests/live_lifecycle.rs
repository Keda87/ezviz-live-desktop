//! R8 soak for the live backend. One test per file so that no other test
//! thread distorts the thread and fd counts. No real network: logins go to a
//! closed local port and fail at once.
#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ezviz_live::backend::live::{LiveBackend, LiveConfig};
use ezviz_live::backend::{Backend, Wake};
use ezviz_live::state::{Command, Event, Generation, Request, Secret};

fn count(dir: &str) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

#[test]
fn create_use_drop_cycles_leave_no_threads_or_fds_behind() {
    let wake: Wake = Arc::new(|| {});
    let dir = tempfile::tempdir().unwrap();
    let baseline_threads = count("/proc/self/task");
    let baseline_fds = count("/proc/self/fd");
    let config = LiveConfig {
        api_url: Some("127.0.0.1:1".into()),
        plain_http: true,
        feature_code: Some("f".repeat(32)),
    };

    for n in 1..=50u64 {
        let mut backend = LiveBackend::with_config(
            dir.path().join("token.json"),
            dir.path().to_owned(),
            wake.clone(),
            config.clone(),
        )
        .unwrap();
        let send = |backend: &mut LiveBackend, command| {
            backend.send(Request {
                generation: Generation(n),
                command,
            });
        };
        send(
            &mut backend,
            Command::Login {
                email: "a@b.c".into(),
                password: Secret::new("pw"),
            },
        );
        send(&mut backend, Command::LoadChannels);
        send(
            &mut backend,
            Command::StartStream {
                serial: "AA1111111".into(),
                channel: 1,
                decrypt: false,
            },
        );
        // The queued Start is superseded by the Stop: no stream event.
        send(&mut backend, Command::StopStream);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut got = 0;
        while got < 2 {
            assert!(Instant::now() < deadline, "no answers");
            for response in backend.poll() {
                assert!(matches!(
                    response.event,
                    Event::LoginFailed(_) | Event::ChannelsFailed(_) | Event::StreamFailed(_)
                ));
                got += 1;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
    assert_eq!(count("/proc/self/task"), baseline_threads, "threads");
    assert_eq!(count("/proc/self/fd"), baseline_fds, "fds");
}

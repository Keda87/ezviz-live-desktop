use super::*;
use crate::state::{PtzAction, PtzCommand, Secret};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

fn noop() -> Wake {
    Arc::new(|| {})
}

fn backend(script: MockScript) -> MockBackend {
    MockBackend::new(script, noop()).unwrap()
}

fn send(backend: &mut MockBackend, n: u64, command: Command) {
    backend.send(Request {
        generation: Generation(n),
        command,
    });
}

fn login(password: &str) -> Command {
    Command::Login {
        email: "me@example.com".into(),
        password: Secret::new(password),
    }
}

/// Polls until `count` responses arrived; panics after 3 s.
fn collect(backend: &mut MockBackend, count: usize) -> Vec<Response> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut got = Vec::new();
    while got.len() < count {
        assert!(Instant::now() < deadline, "timed out; got {got:?}");
        got.extend(backend.poll());
        thread::sleep(Duration::from_millis(2));
    }
    got
}

fn start_stream(serial: &str) -> Command {
    Command::StartStream {
        serial: serial.into(),
        channel: 1,
        decrypt: false,
    }
}

#[test]
fn login_without_mfa_succeeds_with_the_request_generation() {
    let mut mock = backend(MockScript::instant());
    send(&mut mock, 7, login("anything"));
    assert_eq!(
        collect(&mut mock, 1),
        vec![Response {
            generation: Generation(7),
            event: Event::LoginOk
        }]
    );
}

#[test]
fn wrong_password_fails_the_login() {
    let mut mock = backend(MockScript {
        accepted_password: Some("right".into()),
        ..MockScript::instant()
    });
    send(&mut mock, 1, login("wrong"));
    assert_eq!(
        collect(&mut mock, 1)[0].event,
        Event::LoginFailed("Email atau password salah".into())
    );
    send(&mut mock, 2, login("right"));
    assert_eq!(collect(&mut mock, 1)[0].event, Event::LoginOk);
}

#[test]
fn mfa_requires_the_scripted_code() {
    let mut mock = backend(MockScript {
        mfa_code: Some("123456".into()),
        ..MockScript::instant()
    });
    send(&mut mock, 1, login("pw"));
    assert!(matches!(
        collect(&mut mock, 1)[0].event,
        Event::MfaRequired(_)
    ));
    send(
        &mut mock,
        1,
        Command::SubmitMfa {
            code: Secret::new("000000"),
        },
    );
    assert_eq!(
        collect(&mut mock, 1)[0].event,
        Event::LoginFailed("Kode MFA ditolak: kode salah".into())
    );
    // A code without a pending MFA request is ignored; a fresh login works.
    send(
        &mut mock,
        1,
        Command::SubmitMfa {
            code: Secret::new("123456"),
        },
    );
    send(&mut mock, 2, login("pw"));
    assert!(matches!(
        collect(&mut mock, 1)[0].event,
        Event::MfaRequired(_)
    ));
    send(
        &mut mock,
        2,
        Command::SubmitMfa {
            code: Secret::new("123456"),
        },
    );
    assert_eq!(collect(&mut mock, 1)[0].event, Event::LoginOk);
}

#[test]
fn cancel_login_forgets_the_pending_mfa() {
    let mut mock = backend(MockScript {
        mfa_code: Some("1".into()),
        ..MockScript::instant()
    });
    send(&mut mock, 1, login("pw"));
    collect(&mut mock, 1);
    send(&mut mock, 1, Command::CancelLogin);
    send(
        &mut mock,
        1,
        Command::SubmitMfa {
            code: Secret::new("1"),
        },
    );
    thread::sleep(Duration::from_millis(50));
    assert!(mock.poll().is_empty());
}

#[test]
fn load_channels_returns_the_scripted_list() {
    let mut mock = backend(MockScript::instant());
    send(&mut mock, 3, Command::LoadChannels);
    assert_eq!(
        collect(&mut mock, 1),
        vec![Response {
            generation: Generation(3),
            event: Event::Channels(demo_channels())
        }]
    );
}

#[test]
fn stream_session_reports_ready_and_stop_silences_it() {
    let mut mock = backend(MockScript::instant());
    send(&mut mock, 1, start_stream("AA1111111"));
    assert_eq!(
        collect(&mut mock, 1),
        vec![Response {
            generation: Generation(1),
            event: Event::StreamReady {
                url: "mock://AA1111111_1".into()
            }
        }]
    );
    send(&mut mock, 1, Command::StopStream);
    thread::sleep(Duration::from_millis(50));
    assert!(mock.poll().is_empty());
}

#[test]
fn starting_a_new_stream_replaces_the_previous_session() {
    let mut mock = backend(MockScript::instant());
    send(&mut mock, 1, start_stream("AA1111111"));
    collect(&mut mock, 1);
    send(&mut mock, 2, start_stream("BB2222222"));
    let got = collect(&mut mock, 1);
    assert_eq!(got[0].generation, Generation(2));
    assert_eq!(
        got[0].event,
        Event::StreamReady {
            url: "mock://BB2222222_1".into()
        }
    );
}

#[test]
fn failing_and_ending_scripts_emit_their_event() {
    let mut mock = backend(MockScript {
        stream: StreamScript::Fail {
            after: Duration::ZERO,
        },
        ..MockScript::instant()
    });
    send(&mut mock, 1, start_stream("AA1111111"));
    assert!(matches!(
        collect(&mut mock, 1)[0].event,
        Event::StreamFailed(_)
    ));
    drop(mock);

    let mut mock = backend(MockScript {
        stream: StreamScript::Ready {
            after: Duration::ZERO,
            ends_after: Some(Duration::from_millis(10)),
        },
        ..MockScript::instant()
    });
    send(&mut mock, 1, start_stream("AA1111111"));
    let got = collect(&mut mock, 2);
    assert!(matches!(got[0].event, Event::StreamReady { .. }));
    assert_eq!(got[1].event, Event::StreamEnded);
}

#[test]
fn hanging_script_never_reports_anything() {
    let mut mock = backend(MockScript {
        stream: StreamScript::Hang,
        ..MockScript::instant()
    });
    send(&mut mock, 1, start_stream("AA1111111"));
    thread::sleep(Duration::from_millis(60));
    assert!(mock.poll().is_empty());
}

#[test]
fn ptz_commands_are_processed_in_order_and_start_can_fail() {
    let mut mock = backend(MockScript {
        ptz_error: Some("UP START: gagal".into()),
        ..MockScript::instant()
    });
    let ptz = |action| Command::Ptz {
        serial: "AA1111111".into(),
        channel: 1,
        commands: &[PtzCommand::Up],
        action,
        speed: 4,
    };
    send(&mut mock, 1, ptz(PtzAction::Start));
    send(&mut mock, 1, ptz(PtzAction::Stop));
    let got = collect(&mut mock, 1);
    assert_eq!(got[0].event, Event::PtzFailed("UP START: gagal".into()));
    thread::sleep(Duration::from_millis(30));
    assert!(mock.poll().is_empty(), "STOP does not fail");
    assert_eq!(
        mock.processed(),
        vec![ptz(PtzAction::Start), ptz(PtzAction::Stop)]
    );
}

#[test]
fn every_event_calls_the_wake_callback() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let wake: Wake = {
        let wakes = wakes.clone();
        Arc::new(move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        })
    };
    let mut mock = MockBackend::new(MockScript::instant(), wake).unwrap();
    send(&mut mock, 1, Command::LoadChannels);
    send(&mut mock, 2, Command::LoadChannels);
    collect(&mut mock, 2);
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
}

#[test]
fn drop_returns_promptly_with_requests_in_flight() {
    let mut mock = backend(MockScript {
        latency: Duration::from_secs(60),
        stream: StreamScript::Hang,
        ..MockScript::instant()
    });
    send(&mut mock, 1, login("pw"));
    send(&mut mock, 2, Command::LoadChannels);
    send(&mut mock, 3, start_stream("AA1111111"));
    thread::sleep(Duration::from_millis(50)); // worker is inside the 60 s delay
    let started = Instant::now();
    drop(mock);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn drop_returns_promptly_when_the_event_queue_is_full_and_unread() {
    let mut mock = MockBackend::with_capacity(MockScript::instant(), noop(), 16, 2).unwrap();
    for n in 0..6 {
        send(&mut mock, n, Command::LoadChannels);
    }
    thread::sleep(Duration::from_millis(50)); // worker is blocked on a full queue
    let started = Instant::now();
    drop(mock);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn drop_joins_a_running_stream_session() {
    let mut mock = backend(MockScript {
        stream: StreamScript::Hang,
        ..MockScript::instant()
    });
    send(&mut mock, 1, start_stream("AA1111111"));
    thread::sleep(Duration::from_millis(30));
    let started = Instant::now();
    drop(mock);
    assert!(started.elapsed() < Duration::from_secs(1));
}

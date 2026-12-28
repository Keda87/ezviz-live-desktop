use super::*;
use std::time::{Duration, Instant};

fn channel(serial: &str, online: bool, encrypted: bool) -> Channel {
    Channel {
        serial: serial.to_owned(),
        channel: 1,
        label: format!("Cam  ({serial} ch1)"),
        online,
        encrypted,
        armed: false,
    }
}

/// Online encrypted, online plain, offline.
fn sample_channels() -> Vec<Channel> {
    let armed = |c: Channel| Channel { armed: true, ..c };
    vec![
        armed(channel("AA1111111", true, true)),
        armed(channel("BB2222222", true, false)),
        channel("CC3333333", false, false),
    ]
}

/// Drives the reducer with a controllable clock and records every effect.
struct Rig {
    state: AppState,
    now: Instant,
    log: Vec<Effect>,
}

impl Rig {
    fn new() -> Self {
        Self {
            state: AppState::new(),
            now: Instant::now(),
            log: Vec::new(),
        }
    }

    /// Boots with a token and answers the channel load with the sample list.
    fn ready() -> Self {
        let mut rig = Self::new();
        let fx = rig.intent(Intent::Boot { has_token: true });
        let generation = requests(&fx)[0].generation;
        rig.respond(generation, Event::Channels(sample_channels()));
        rig
    }

    fn input(&mut self, input: Input) -> Vec<Effect> {
        let fx = reduce(&mut self.state, input, self.now);
        self.log.extend(fx.iter().cloned());
        fx
    }

    fn intent(&mut self, intent: Intent) -> Vec<Effect> {
        self.input(Input::Intent(intent))
    }

    fn respond(&mut self, generation: Generation, event: Event) -> Vec<Effect> {
        self.input(Input::Backend(Response { generation, event }))
    }

    fn player(&mut self, generation: Generation, event: PlayerEvent) -> Vec<Effect> {
        self.input(Input::Player { generation, event })
    }

    /// Effects of a tick other than alarm polling, which runs on its own.
    fn tick(&mut self) -> Vec<Effect> {
        let mut fx = self.input(Input::Tick);
        fx.retain(
            |e| !matches!(e, Effect::Send(r) if matches!(r.command, Command::LoadAlarms { .. })),
        );
        fx
    }

    fn advance(&mut self, by: Duration) {
        self.now += by;
    }

    /// Starts the first (online) camera and returns the stream generation.
    fn start_stream(&mut self) -> Generation {
        let fx = self.intent(Intent::ToggleStream);
        let request = requests(&fx)[0];
        assert!(matches!(request.command, Command::StartStream { .. }));
        request.generation
    }

    fn count_commands(&self, wanted: fn(&Command) -> bool) -> usize {
        requests(&self.log)
            .iter()
            .filter(|r| wanted(&r.command))
            .count()
    }
}

fn requests(fx: &[Effect]) -> Vec<&Request> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Send(request) => Some(request),
            _ => None,
        })
        .collect()
}

fn commands(fx: &[Effect]) -> Vec<&Command> {
    requests(fx).into_iter().map(|r| &r.command).collect()
}

fn is_start(c: &Command) -> bool {
    matches!(c, Command::StartStream { .. })
}

fn is_stop(c: &Command) -> bool {
    matches!(c, Command::StopStream)
}

fn creds(email: &str, password: &str) -> Intent {
    Intent::SubmitLogin {
        email: email.to_owned(),
        password: Secret::new(password),
    }
}

fn ptz_actions(fx: &[Effect]) -> Vec<(PtzAction, &'static [PtzCommand])> {
    commands(fx)
        .into_iter()
        .filter_map(|c| match c {
            Command::Ptz {
                action, commands, ..
            } => Some((*action, *commands)),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------- startup

#[test]
fn boot_with_token_is_ready_and_loads_channels() {
    let mut rig = Rig::new();
    let fx = rig.intent(Intent::Boot { has_token: true });
    assert_eq!(rig.state.session, Session::Ready);
    assert!(!rig.state.login_open);
    assert_eq!(commands(&fx), vec![&Command::LoadChannels]);
    assert_eq!(rig.state.status, text::LOADING_DEVICES);
}

#[test]
fn boot_without_token_opens_the_login_dialog() {
    let mut rig = Rig::new();
    let fx = rig.intent(Intent::Boot { has_token: false });
    assert_eq!(rig.state.session, Session::LoggedOut);
    assert!(rig.state.login_open);
    assert!(fx.is_empty());
}

#[test]
fn channels_select_first_row_and_show_ready_status() {
    let rig = Rig::ready();
    assert_eq!(rig.state.channels.len(), 3);
    assert_eq!(rig.state.selected, Some(0));
    assert_eq!(rig.state.status, text::READY);
    assert!(rig.state.toggle_enabled());
}

#[test]
fn empty_channel_list_shows_no_cameras_and_disables_toggle() {
    let mut rig = Rig::new();
    let fx = rig.intent(Intent::Boot { has_token: true });
    rig.respond(requests(&fx)[0].generation, Event::Channels(vec![]));
    assert_eq!(rig.state.status, text::NO_CAMERAS);
    assert_eq!(rig.state.selected, None);
    assert!(!rig.state.toggle_enabled());
}

#[test]
fn channels_failed_sets_status_and_notice() {
    let mut rig = Rig::new();
    let fx = rig.intent(Intent::Boot { has_token: true });
    rig.respond(
        requests(&fx)[0].generation,
        Event::ChannelsFailed("timeout".into()),
    );
    assert_eq!(rig.state.status, "Gagal memuat perangkat: timeout");
    let notice = rig.state.notice.clone().unwrap();
    assert_eq!(notice.title, "EZVIZ");
    assert_eq!(
        notice.text,
        "Gagal memuat perangkat: timeout\nCoba login ulang."
    );
    rig.intent(Intent::DismissNotice);
    assert_eq!(rig.state.notice, None);
}

#[test]
fn stale_channels_result_is_ignored() {
    let mut rig = Rig::new();
    let fx = rig.intent(Intent::Boot { has_token: true });
    let first = requests(&fx)[0].generation;
    rig.respond(first, Event::Channels(sample_channels()));
    // A second load (after a relogin, say) supersedes anything older.
    let second = rig.state.issue();
    rig.state.channels_gen = Some(second);
    rig.respond(first, Event::Channels(vec![]));
    assert_eq!(
        rig.state.channels.len(),
        3,
        "stale result must not replace the list"
    );
}

// ------------------------------------------------------------------ login

#[test]
fn login_with_empty_fields_shows_notice_and_sends_nothing() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    for (email, password) in [("", "pw"), ("a@b.c", ""), ("   ", "pw")] {
        let fx = rig.intent(creds(email, password));
        assert!(fx.is_empty());
        assert_eq!(rig.state.session, Session::LoggedOut);
        let notice = rig.state.notice.take().unwrap();
        assert_eq!(notice.title, "Login EZVIZ");
        assert_eq!(notice.text, "Email dan password harus diisi.");
    }
}

#[test]
fn login_success_goes_ready_and_loads_channels() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    let fx = rig.intent(creds(" me@example.com ", "pw"));
    assert_eq!(rig.state.session, Session::LoggingIn);
    let request = requests(&fx)[0].clone();
    assert_eq!(
        request.command,
        Command::Login {
            email: "me@example.com".into(),
            password: Secret::new("pw")
        }
    );
    let fx = rig.respond(request.generation, Event::LoginOk);
    assert_eq!(rig.state.session, Session::Ready);
    assert!(!rig.state.login_open);
    assert_eq!(commands(&fx), vec![&Command::LoadChannels]);
}

#[test]
fn login_failure_returns_to_logged_out_with_error_notice() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    let generation = requests(&rig.intent(creds("a@b.c", "pw")))[0].generation;
    rig.respond(generation, Event::LoginFailed("salah".into()));
    assert_eq!(rig.state.session, Session::LoggedOut);
    assert!(
        rig.state.login_open,
        "dialog stays open so the user can retry"
    );
    let notice = rig.state.notice.clone().unwrap();
    assert_eq!(
        (notice.title.as_str(), notice.text.as_str()),
        ("Login gagal", "salah")
    );
    // Retry is possible.
    let fx = rig.intent(creds("a@b.c", "pw2"));
    assert_eq!(rig.state.session, Session::LoggingIn);
    assert_eq!(fx.len(), 1);
}

#[test]
fn mfa_flow_submit_returns_to_logging_in() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    let generation = requests(&rig.intent(creds("a@b.c", "pw")))[0].generation;
    rig.respond(generation, Event::MfaRequired("Kode?".into()));
    assert_eq!(
        rig.state.session,
        Session::MfaPending {
            prompt: "Kode?".into()
        }
    );
    // An empty code is ignored.
    assert!(
        rig.intent(Intent::SubmitMfa {
            code: Secret::new("  ")
        })
        .is_empty()
    );
    let fx = rig.intent(Intent::SubmitMfa {
        code: Secret::new(" 123456 "),
    });
    assert_eq!(rig.state.session, Session::LoggingIn);
    let sent = requests(&fx);
    assert_eq!(
        sent[0].generation, generation,
        "MFA continues the same conversation"
    );
    assert_eq!(
        sent[0].command,
        Command::SubmitMfa {
            code: Secret::new("123456")
        }
    );
    rig.respond(generation, Event::LoginOk);
    assert_eq!(rig.state.session, Session::Ready);
}

#[test]
fn cancel_mfa_cancels_the_worker_and_keeps_the_dialog_open() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    let generation = requests(&rig.intent(creds("a@b.c", "pw")))[0].generation;
    rig.respond(generation, Event::MfaRequired("Kode?".into()));
    let fx = rig.intent(Intent::CancelMfa);
    assert_eq!(rig.state.session, Session::LoggedOut);
    assert!(rig.state.login_open);
    assert_eq!(requests(&fx)[0].command, Command::CancelLogin);
    assert_eq!(requests(&fx)[0].generation, generation);
    // A late LoginOk of the cancelled worker is stale.
    rig.respond(generation, Event::LoginOk);
    assert_eq!(rig.state.session, Session::LoggedOut);
}

#[test]
fn close_login_while_logging_in_cancels_the_worker() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    let generation = requests(&rig.intent(creds("a@b.c", "pw")))[0].generation;
    let fx = rig.intent(Intent::CloseLogin);
    assert!(!rig.state.login_open);
    assert_eq!(rig.state.session, Session::LoggedOut);
    assert_eq!(commands(&fx), vec![&Command::CancelLogin]);
    rig.respond(generation, Event::LoginOk);
    assert_eq!(
        rig.state.session,
        Session::LoggedOut,
        "stale LoginOk is ignored"
    );
}

#[test]
fn stale_login_result_is_ignored() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    let first = requests(&rig.intent(creds("a@b.c", "pw")))[0].generation;
    rig.intent(Intent::CloseLogin);
    rig.intent(Intent::Relogin);
    let second = requests(&rig.intent(creds("a@b.c", "pw")))[0].generation;
    assert_ne!(first, second);
    rig.respond(first, Event::LoginFailed("old".into()));
    assert_eq!(rig.state.session, Session::LoggingIn);
    assert_eq!(rig.state.notice, None);
}

#[test]
fn relogin_stops_stream_then_opens_dialog() {
    let mut rig = Rig::ready();
    rig.start_stream();
    let fx = rig.intent(Intent::Relogin);
    assert_eq!(rig.state.session, Session::LoggedOut);
    assert!(rig.state.login_open);
    assert_eq!(rig.state.stream, Stream::Idle);
    assert!(fx.contains(&Effect::PlayerStop));
    assert_eq!(rig.count_commands(is_stop), 1);
}

#[test]
fn cancelling_relogin_restores_ready_with_channels_untouched() {
    let mut rig = Rig::ready();
    rig.intent(Intent::Relogin);
    rig.intent(Intent::CloseLogin);
    assert_eq!(rig.state.session, Session::Ready);
    assert!(!rig.state.login_open);
    assert_eq!(rig.state.channels.len(), 3);
    assert_eq!(rig.state.selected, Some(0));
}

#[test]
fn relogin_success_reloads_channels() {
    let mut rig = Rig::ready();
    rig.intent(Intent::Relogin);
    let generation = requests(&rig.intent(creds("a@b.c", "pw")))[0].generation;
    let fx = rig.respond(generation, Event::LoginOk);
    assert_eq!(commands(&fx), vec![&Command::LoadChannels]);
    assert!(rig.state.channels.is_empty());
    assert_eq!(rig.state.status, text::LOADING_DEVICES);
}

#[test]
fn relogin_when_dialog_was_cancelled_at_startup_reopens_it() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    rig.intent(Intent::CloseLogin);
    assert!(!rig.state.login_open);
    rig.intent(Intent::Relogin);
    assert!(rig.state.login_open);
    assert_eq!(rig.state.session, Session::LoggedOut);
}

// ----------------------------------------------------------------- stream

#[test]
fn start_on_online_camera_emits_start_stream_with_deadline() {
    let mut rig = Rig::ready();
    let fx = rig.intent(Intent::ToggleStream);
    assert_eq!(
        commands(&fx),
        vec![&Command::StartStream {
            serial: "AA1111111".into(),
            channel: 1,
            decrypt: true
        }]
    );
    assert_eq!(
        rig.state.stream,
        Stream::Starting {
            deadline: rig.now + STARTUP_DEADLINE
        }
    );
    assert_eq!(
        rig.state.next_deadline(),
        Some(rig.now + Duration::from_secs(25))
    );
    assert_eq!(rig.state.status, text::OPENING_STREAM);
    assert_eq!(rig.state.toggle_label(), "Stop");
}

#[test]
fn decrypt_follows_the_channel_encryption_flag() {
    let mut rig = Rig::ready();
    rig.intent(Intent::SelectChannel(1));
    let fx = rig.intent(Intent::ToggleStream);
    assert_eq!(
        commands(&fx),
        vec![&Command::StartStream {
            serial: "BB2222222".into(),
            channel: 1,
            decrypt: false
        }]
    );
}

#[test]
fn start_on_offline_camera_only_sets_status() {
    let mut rig = Rig::ready();
    rig.intent(Intent::SelectChannel(2));
    let fx = rig.intent(Intent::ToggleStream);
    assert!(fx.is_empty());
    assert_eq!(rig.state.stream, Stream::Idle);
    assert_eq!(rig.state.status, text::CAMERA_OFFLINE);
}

#[test]
fn start_requires_a_ready_session_and_a_selection() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    assert!(rig.intent(Intent::ToggleStream).is_empty());
    assert!(!rig.state.toggle_enabled());

    let mut rig = Rig::new();
    let fx = rig.intent(Intent::Boot { has_token: true });
    // Channels not loaded yet: nothing selected.
    assert_eq!(requests(&fx).len(), 1);
    assert!(rig.intent(Intent::ToggleStream).is_empty());
    assert_eq!(rig.state.stream, Stream::Idle);
}

#[test]
fn stream_ready_loads_the_url_and_file_loaded_starts_playing() {
    let mut rig = Rig::ready();
    let generation = rig.start_stream();
    let fx = rig.respond(
        generation,
        Event::StreamReady {
            url: "http://127.0.0.1:1/x.ps".into(),
        },
    );
    assert_eq!(
        fx,
        vec![Effect::PlayerLoad {
            generation,
            url: "http://127.0.0.1:1/x.ps".into()
        }]
    );
    assert!(
        matches!(rig.state.stream, Stream::Starting { .. }),
        "still starting until the file loads"
    );
    assert_eq!(rig.state.status, text::CONNECTING);
    rig.player(generation, PlayerEvent::FileLoaded);
    assert_eq!(rig.state.stream, Stream::Playing);
    assert_eq!(rig.state.status, text::PLAYING);
    assert_eq!(rig.state.next_deadline(), Some(rig.now + STALL_LIMIT));
    rig.player(generation, PlayerEvent::PictureShown);
    assert_eq!(rig.state.next_deadline(), None);
}

#[test]
fn buffering_toggles_between_playing_and_buffering() {
    let mut rig = Rig::ready();
    let generation = rig.start_stream();
    rig.respond(generation, Event::StreamReady { url: "u".into() });
    rig.player(generation, PlayerEvent::FileLoaded);
    rig.player(generation, PlayerEvent::Buffering(true));
    assert_eq!(rig.state.stream, Stream::Buffering);
    assert_eq!(rig.state.status, text::BUFFERING);
    rig.player(generation, PlayerEvent::Buffering(false));
    assert_eq!(rig.state.stream, Stream::Playing);
    assert_eq!(rig.state.status, text::PLAYING);
}

#[test]
fn a_frozen_live_stream_starts_again_with_the_same_camera() {
    let mut rig = Rig::ready();
    let frozen = rig.watch();
    rig.intent(Intent::SelectChannel(1));
    rig.player(frozen, PlayerEvent::Buffering(true));
    rig.advance(STALL_LIMIT - Duration::from_millis(1));
    assert!(rig.tick().is_empty());
    rig.advance(Duration::from_millis(1));
    let fx = rig.tick();
    assert_eq!(fx[0], Effect::PlayerStop);
    assert_eq!(
        commands(&fx),
        vec![
            &Command::StopStream,
            &Command::StartStream {
                serial: "AA1111111".into(),
                channel: 1,
                decrypt: true
            }
        ]
    );
    assert!(matches!(rig.state.stream, Stream::Starting { .. }));
    assert_ne!(rig.state.stream_generation(), Some(frozen));
    assert!(rig.tick().is_empty(), "only once");
}

#[test]
fn a_live_stream_that_never_shows_a_picture_starts_again() {
    let mut rig = Rig::ready();
    let generation = rig.start_stream();
    rig.respond(generation, Event::StreamReady { url: "u".into() });
    rig.player(generation, PlayerEvent::FileLoaded);
    rig.advance(STALL_LIMIT);
    let fx = rig.tick();
    assert!(commands(&fx).into_iter().any(is_start));
}

#[test]
fn a_stream_that_recovers_or_was_stopped_is_left_alone() {
    let mut rig = Rig::ready();
    let generation = rig.watch();
    for _ in 0..3 {
        rig.player(generation, PlayerEvent::Buffering(true));
        rig.advance(STALL_LIMIT / 2);
        assert!(rig.tick().is_empty());
        rig.player(generation, PlayerEvent::Buffering(false));
    }
    rig.advance(STALL_LIMIT * 2);
    assert!(rig.tick().is_empty());

    rig.player(generation, PlayerEvent::Buffering(true));
    rig.intent(Intent::ToggleStream);
    rig.advance(STALL_LIMIT * 2);
    assert!(rig.tick().is_empty());
    assert_eq!(rig.state.stream, Stream::Idle);
}

#[test]
fn starting_a_frozen_stream_again_stops_the_camera_motion_and_the_recording() {
    let mut rig = Rig::ready();
    let generation = rig.watch();
    rig.intent(Intent::ToggleRecording);
    rig.intent(Intent::PtzDrive {
        direction: PtzDirection::Left,
        speed: 4,
    });
    rig.player(generation, PlayerEvent::Buffering(true));
    rig.advance(STALL_LIMIT);
    let fx = rig.tick();
    assert!(!rig.state.ptz_held());
    assert!(commands(&fx).iter().any(|c| matches!(
        c,
        Command::Ptz {
            action: PtzAction::Stop,
            ..
        }
    )));
    assert!(fx.contains(&Effect::StopRecording));
}

#[test]
fn buffering_before_the_file_loaded_is_ignored() {
    let mut rig = Rig::ready();
    let generation = rig.start_stream();
    rig.player(generation, PlayerEvent::Buffering(true));
    assert!(matches!(rig.state.stream, Stream::Starting { .. }));
}

#[test]
fn stream_failed_while_starting_cleans_up_once() {
    let mut rig = Rig::ready();
    let generation = rig.start_stream();
    let fx = rig.respond(generation, Event::StreamFailed("boom".into()));
    assert_eq!(rig.state.stream, Stream::Idle);
    assert_eq!(
        rig.state.status, "boom",
        "the backend's text reaches the status"
    );
    assert_eq!(fx.len(), 2);
    assert_eq!(fx[0], Effect::PlayerStop);
    assert_eq!(
        fx[1],
        Effect::Send(Request {
            generation,
            command: Command::StopStream
        })
    );
}

#[test]
fn deadline_expiry_fails_the_start_exactly_at_25_seconds() {
    let mut rig = Rig::ready();
    rig.start_stream();
    rig.advance(Duration::from_millis(24_999));
    assert!(rig.tick().is_empty());
    assert!(matches!(rig.state.stream, Stream::Starting { .. }));
    rig.advance(Duration::from_millis(1));
    let fx = rig.tick();
    assert_eq!(rig.state.stream, Stream::Idle);
    assert_eq!(rig.state.status, text::STREAM_TIMEOUT);
    assert_eq!(commands(&fx), vec![&Command::StopStream]);
    // A further tick does nothing.
    assert!(rig.tick().is_empty());
}

#[test]
fn deadline_does_not_apply_once_playing() {
    let mut rig = Rig::ready();
    rig.watch();
    rig.advance(Duration::from_secs(3600));
    assert!(rig.tick().is_empty());
    assert_eq!(rig.state.stream, Stream::Playing);
}

#[test]
fn end_file_with_error_while_starting_fails_but_clean_end_is_ignored() {
    let mut rig = Rig::ready();
    let generation = rig.start_stream();
    rig.player(generation, PlayerEvent::EndFile { error: None });
    assert!(matches!(rig.state.stream, Stream::Starting { .. }));
    let fx = rig.player(
        generation,
        PlayerEvent::EndFile {
            error: Some("demux".into()),
        },
    );
    assert_eq!(rig.state.stream, Stream::Idle);
    assert_eq!(rig.state.status, text::STREAM_STOPPED);
    assert_eq!(commands(&fx), vec![&Command::StopStream]);
}

#[test]
fn end_file_or_stream_ended_while_playing_fails_the_stream() {
    for buffering in [false, true] {
        for ended_by_backend in [false, true] {
            let mut rig = Rig::ready();
            let generation = rig.start_stream();
            rig.player(generation, PlayerEvent::FileLoaded);
            if buffering {
                rig.player(generation, PlayerEvent::Buffering(true));
            }
            let fx = if ended_by_backend {
                rig.respond(generation, Event::StreamEnded)
            } else {
                rig.player(generation, PlayerEvent::EndFile { error: None })
            };
            assert_eq!(rig.state.stream, Stream::Idle);
            assert_eq!(rig.state.status, text::STREAM_STOPPED);
            assert_eq!(commands(&fx), vec![&Command::StopStream]);
        }
    }
}

#[test]
fn stop_from_every_running_state_emits_one_stop_and_keeps_the_status() {
    for step in 0..4 {
        let mut rig = Rig::ready();
        let generation = rig.start_stream();
        if step >= 1 {
            rig.respond(generation, Event::StreamReady { url: "u".into() });
        }
        if step >= 2 {
            rig.player(generation, PlayerEvent::FileLoaded);
        }
        if step >= 3 {
            rig.player(generation, PlayerEvent::Buffering(true));
        }
        let status = rig.state.status.clone();
        let fx = rig.intent(Intent::ToggleStream);
        assert_eq!(rig.state.stream, Stream::Idle, "step {step}");
        assert_eq!(
            rig.state.status, status,
            "Stop leaves the status line alone"
        );
        assert_eq!(
            fx,
            vec![
                Effect::PlayerStop,
                Effect::Send(Request {
                    generation,
                    command: Command::StopStream
                })
            ]
        );
        assert_eq!(rig.state.toggle_label(), "Start");
    }
}

#[test]
fn late_failure_after_stop_emits_no_second_stop_stream() {
    let mut rig = Rig::ready();
    let generation = rig.start_stream();
    rig.intent(Intent::ToggleStream); // stop
    rig.respond(generation, Event::StreamFailed("late".into()));
    // A failure that arrives after the stop is stale: no second StopStream.
    assert_eq!(rig.count_commands(is_start), 1);
    assert_eq!(rig.count_commands(is_stop), 1);
}

#[test]
fn stale_stream_results_are_ignored_after_stop_and_restart() {
    let mut rig = Rig::ready();
    let first = rig.start_stream();
    rig.intent(Intent::ToggleStream); // stop
    let second = rig.start_stream();
    assert_ne!(first, second);
    assert!(
        rig.respond(first, Event::StreamReady { url: "old".into() })
            .is_empty()
    );
    assert!(
        rig.respond(first, Event::StreamFailed("old".into()))
            .is_empty()
    );
    assert!(rig.respond(first, Event::StreamEnded).is_empty());
    assert!(rig.player(first, PlayerEvent::FileLoaded).is_empty());
    assert!(matches!(rig.state.stream, Stream::Starting { .. }));
    assert_eq!(rig.state.status, text::OPENING_STREAM);
}

#[test]
fn every_start_gets_exactly_one_stop_across_all_endings() {
    // Each scenario ends the stream differently; afterwards starts == stops.
    type Ending = fn(&mut Rig, Generation);
    let endings: [Ending; 8] = [
        |rig, _| drop(rig.intent(Intent::ToggleStream)),
        |rig, g| drop(rig.respond(g, Event::StreamFailed("x".into()))),
        |rig, g| drop(rig.respond(g, Event::StreamEnded)),
        |rig, g| {
            drop(rig.player(
                g,
                PlayerEvent::EndFile {
                    error: Some("x".into()),
                },
            ))
        },
        |rig, _| {
            rig.advance(STARTUP_DEADLINE);
            drop(rig.input(Input::Tick));
        },
        |rig, _| drop(rig.intent(Intent::Relogin)),
        |rig, _| drop(rig.intent(Intent::Close)),
        |rig, g| {
            drop(rig.intent(Intent::ToggleStream));
            drop(rig.respond(g, Event::StreamEnded));
            drop(rig.intent(Intent::Close));
        },
    ];
    for (index, ending) in endings.iter().enumerate() {
        let mut rig = Rig::ready();
        let generation = rig.start_stream();
        ending(&mut rig, generation);
        assert_eq!(rig.state.stream, Stream::Idle, "ending {index}");
        assert_eq!(rig.count_commands(is_start), 1, "ending {index}");
        assert_eq!(rig.count_commands(is_stop), 1, "ending {index}");
    }
}

#[test]
fn at_most_one_session_exists_start_while_running_is_a_stop() {
    let mut rig = Rig::ready();
    rig.start_stream();
    // The toggle while running never starts a second session.
    rig.intent(Intent::ToggleStream);
    assert_eq!(rig.count_commands(is_start), 1);
    assert_eq!(rig.count_commands(is_stop), 1);
}

#[test]
fn close_cancels_login_and_stops_stream() {
    let mut rig = Rig::ready();
    rig.start_stream();
    let fx = rig.intent(Intent::Close);
    assert_eq!(commands(&fx), vec![&Command::StopStream]);

    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    rig.intent(creds("a@b.c", "pw"));
    let fx = rig.intent(Intent::Close);
    assert_eq!(commands(&fx), vec![&Command::CancelLogin]);
}

// -------------------------------------------------------------- selection

#[test]
fn select_channel_ignores_out_of_range_indexes() {
    let mut rig = Rig::ready();
    rig.intent(Intent::SelectChannel(9));
    assert_eq!(rig.state.selected, Some(0));
    rig.intent(Intent::SelectChannel(1));
    assert_eq!(rig.state.selected, Some(1));
}

#[test]
fn speed_is_clamped_to_the_pad_range() {
    let mut rig = Rig::ready();
    assert_eq!(rig.state.speed, 4);
    rig.intent(Intent::SetSpeed(0));
    assert_eq!(rig.state.speed, 1);
    rig.intent(Intent::SetSpeed(99));
    assert_eq!(rig.state.speed, 10);
}

// -------------------------------------------------------------------- PTZ

#[test]
fn ptz_press_and_release_emit_matching_start_and_stop() {
    let mut rig = Rig::ready();
    rig.intent(Intent::SetSpeed(7));
    let fx = rig.intent(Intent::PtzDrive {
        direction: PtzDirection::UpLeft,
        speed: 7,
    });
    assert_eq!(
        commands(&fx),
        vec![&Command::Ptz {
            serial: "AA1111111".into(),
            channel: 1,
            commands: &[PtzCommand::Up, PtzCommand::Left],
            action: PtzAction::Start,
            speed: 7,
        }]
    );
    assert!(rig.state.ptz_held());
    // The speed changes while the button is held: STOP reuses the START speed.
    rig.intent(Intent::SetSpeed(2));
    let fx = rig.intent(Intent::PtzRelease);
    assert_eq!(
        ptz_actions(&fx),
        vec![(PtzAction::Stop, &[PtzCommand::Up, PtzCommand::Left][..])]
    );
    assert!(matches!(commands(&fx)[0], Command::Ptz { speed: 7, .. }));
    assert!(!rig.state.ptz_held());
}

#[test]
fn ptz_release_without_press_and_double_release_emit_nothing() {
    let mut rig = Rig::ready();
    assert!(rig.intent(Intent::PtzRelease).is_empty());
    rig.intent(Intent::PtzDrive {
        direction: PtzDirection::Down,
        speed: 4,
    });
    assert_eq!(rig.intent(Intent::PtzRelease).len(), 1);
    assert!(rig.intent(Intent::PtzRelease).is_empty());
}

#[test]
fn ptz_press_without_session_or_selection_is_ignored() {
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: false });
    assert!(
        rig.intent(Intent::PtzDrive {
            direction: PtzDirection::Up,
            speed: 4,
        })
        .is_empty()
    );
    let mut rig = Rig::new();
    rig.intent(Intent::Boot { has_token: true });
    assert!(
        rig.intent(Intent::PtzDrive {
            direction: PtzDirection::Up,
            speed: 4,
        })
        .is_empty()
    );
    assert!(!rig.state.ptz_enabled());
}

#[test]
fn every_direction_maps_to_the_python_command_order() {
    let table: [(PtzDirection, &[&str]); 8] = [
        (PtzDirection::UpLeft, &["UP", "LEFT"]),
        (PtzDirection::Up, &["UP"]),
        (PtzDirection::UpRight, &["UP", "RIGHT"]),
        (PtzDirection::Left, &["LEFT"]),
        (PtzDirection::Right, &["RIGHT"]),
        (PtzDirection::DownLeft, &["DOWN", "LEFT"]),
        (PtzDirection::Down, &["DOWN"]),
        (PtzDirection::DownRight, &["DOWN", "RIGHT"]),
    ];
    for (direction, wire) in table {
        let names: Vec<&str> = direction.commands().iter().map(|c| c.as_str()).collect();
        assert_eq!(names, wire);
    }
    assert_eq!(PtzDirection::ALL.len(), 8);
    assert_eq!(PtzAction::Start.as_str(), "START");
    assert_eq!(PtzAction::Stop.as_str(), "STOP");
}

/// Presses a direction, triggers `cause`, and asserts that exactly one STOP
/// for that START was emitted and no STOP is owed afterwards.
fn assert_cause_stops_ptz(cause: fn(&mut Rig), name: &str) {
    let mut rig = Rig::ready();
    rig.start_stream();
    rig.intent(Intent::PtzDrive {
        direction: PtzDirection::Right,
        speed: 4,
    });
    let before = rig.log.len();
    cause(&mut rig);
    let stops = ptz_actions(&rig.log[before..])
        .into_iter()
        .filter(|(action, _)| *action == PtzAction::Stop)
        .count();
    assert_eq!(stops, 1, "{name}: exactly one STOP");
    assert!(!rig.state.ptz_held(), "{name}: nothing left held");
}

#[test]
fn ptz_stop_is_emitted_on_every_safety_trigger() {
    assert_cause_stops_ptz(
        |r| drop(r.intent(Intent::SelectChannel(1))),
        "camera change",
    );
    assert_cause_stops_ptz(|r| drop(r.intent(Intent::ToggleStream)), "stream stop");
    assert_cause_stops_ptz(|r| drop(r.intent(Intent::Relogin)), "relogin");
    assert_cause_stops_ptz(|r| drop(r.intent(Intent::FocusLost)), "focus loss");
    assert_cause_stops_ptz(|r| drop(r.intent(Intent::Close)), "close");
    assert_cause_stops_ptz(
        |r| {
            let generation = r.state.stream_gen.unwrap();
            drop(r.respond(generation, Event::StreamEnded));
        },
        "stream failure",
    );
    assert_cause_stops_ptz(
        |r| {
            r.advance(STARTUP_DEADLINE);
            drop(r.input(Input::Tick));
        },
        "stream timeout",
    );
}

#[test]
fn ptz_stop_precedes_stream_stop_when_both_are_owed() {
    let mut rig = Rig::ready();
    rig.start_stream();
    rig.intent(Intent::PtzDrive {
        direction: PtzDirection::Up,
        speed: 4,
    });
    let fx = rig.intent(Intent::ToggleStream);
    let kinds: Vec<&str> = commands(&fx)
        .into_iter()
        .map(|c| match c {
            Command::Ptz { .. } => "ptz",
            Command::StopStream => "stop-stream",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, vec!["ptz", "stop-stream"]);
}

#[test]
fn selecting_the_same_row_is_not_a_camera_change() {
    let mut rig = Rig::ready();
    rig.intent(Intent::PtzDrive {
        direction: PtzDirection::Up,
        speed: 4,
    });
    // Selecting the already selected row is not a camera change.
    assert!(rig.intent(Intent::SelectChannel(0)).is_empty());
    assert!(rig.state.ptz_held());
    // Relogin while a START is owed emits its STOP.
    let fx = rig.intent(Intent::Relogin);
    assert_eq!(ptz_actions(&fx).len(), 1);
}

#[test]
fn a_second_press_without_release_stops_the_first() {
    let mut rig = Rig::ready();
    rig.intent(Intent::PtzDrive {
        direction: PtzDirection::Up,
        speed: 4,
    });
    let fx = rig.intent(Intent::PtzDrive {
        direction: PtzDirection::Left,
        speed: 4,
    });
    let actions = ptz_actions(&fx);
    assert_eq!(actions.len(), 2);
    assert_eq!(actions[0], (PtzAction::Stop, &[PtzCommand::Up][..]));
    assert_eq!(actions[1], (PtzAction::Start, &[PtzCommand::Left][..]));
}

#[test]
fn ptz_failure_sets_status_and_stale_failures_are_ignored() {
    let mut rig = Rig::ready();
    let fx = rig.intent(Intent::PtzDrive {
        direction: PtzDirection::Up,
        speed: 4,
    });
    let generation = requests(&fx)[0].generation;
    rig.respond(generation, Event::PtzFailed("UP START: gagal".into()));
    assert_eq!(rig.state.status, "PTZ gagal: UP START: gagal");

    // After a relogin the PTZ conversation has a new generation.
    rig.intent(Intent::Relogin);
    let login = requests(&rig.intent(creds("a@b.c", "pw")))[0].generation;
    rig.respond(login, Event::LoginOk);
    let before = rig.state.status.clone();
    rig.respond(generation, Event::PtzFailed("old worker".into()));
    assert_eq!(rig.state.status, before);
}

// ---------------------------------------------------------------- secrets

#[test]
fn debug_output_never_contains_secrets() {
    let command = Command::Login {
        email: "me@example.com".into(),
        password: Secret::new("hunter2"),
    };
    let mfa = Command::SubmitMfa {
        code: Secret::new("424242"),
    };
    let intent = creds("me@example.com", "hunter2");
    for text in [
        format!("{command:?}"),
        format!("{mfa:?}"),
        format!("{intent:?}"),
    ] {
        assert!(
            !text.contains("hunter2") && !text.contains("424242"),
            "{text}"
        );
        assert!(text.contains("redacted") || text.contains("SubmitMfa"));
    }
    assert_eq!(Secret::new("x").expose(), "x");
}

#[test]
fn a_failed_start_still_gets_exactly_one_stop_on_release() {
    let mut rig = Rig::ready();
    let fx = rig.intent(Intent::PtzDrive {
        direction: PtzDirection::UpLeft,
        speed: 4,
    });
    let generation = requests(&fx)[0].generation;
    rig.respond(generation, Event::PtzFailed("UP START: gagal".into()));
    assert!(rig.state.ptz_held(), "the camera may still be moving");
    let fx = rig.intent(Intent::PtzRelease);
    assert_eq!(
        ptz_actions(&fx),
        vec![(PtzAction::Stop, &[PtzCommand::Up, PtzCommand::Left][..])],
        "one STOP for both diagonal directions"
    );
    assert!(rig.intent(Intent::PtzRelease).is_empty());
}

#[test]
fn an_empty_stream_failure_message_falls_back_to_the_generic_text() {
    let mut rig = Rig::ready();
    let generation = rig.start_stream();
    rig.respond(generation, Event::StreamFailed(String::new()));
    assert_eq!(rig.state.status, text::STREAM_STOPPED);
}

#[test]
fn stream_ended_keeps_the_generic_text() {
    let mut rig = Rig::ready();
    let generation = rig.start_stream();
    rig.player(generation, PlayerEvent::FileLoaded);
    rig.respond(generation, Event::StreamEnded);
    assert_eq!(rig.state.status, text::STREAM_STOPPED);
}

#[test]
fn without_video_start_is_disabled_and_explains_why() {
    let mut rig = Rig::ready();
    rig.state.set_video_unavailable("libmpv tidak ditemukan");
    assert!(!rig.state.toggle_enabled());
    let fx = rig.intent(Intent::ToggleStream);
    assert!(commands(&fx).is_empty());
    assert_eq!(rig.state.stream, Stream::Idle);
    assert_eq!(rig.state.status, "libmpv tidak ditemukan");
    // PTZ keeps working.
    assert!(rig.state.ptz_enabled());
}

#[test]
fn the_video_reason_stays_in_the_status_after_the_channel_list_loads() {
    let mut rig = Rig::ready();
    rig.state.set_video_unavailable("libmpv tidak ditemukan");
    rig.intent(Intent::Relogin);
    let login = requests(&rig.intent(creds("a@b.c", "pw")))[0].generation;
    let fx = rig.respond(login, Event::LoginOk);
    let generation = requests(&fx)[0].generation;
    rig.respond(generation, Event::Channels(sample_channels()));
    assert_eq!(rig.state.status, "libmpv tidak ditemukan");
}

// ----------------------------------------------------- screenshot, recording

impl Rig {
    /// Plays the first camera until its picture is visible.
    fn watch(&mut self) -> Generation {
        let generation = self.start_stream();
        let url = "http://127.0.0.1:1/x.ps".to_owned();
        self.respond(generation, Event::StreamReady { url });
        self.player(generation, PlayerEvent::FileLoaded);
        self.player(generation, PlayerEvent::PictureShown);
        generation
    }

    fn capture(&mut self, generation: Generation, event: CaptureEvent) -> Vec<Effect> {
        self.input(Input::Capture { generation, event })
    }
}

#[test]
fn capturing_needs_a_visible_picture() {
    let mut rig = Rig::ready();
    let capture = |rig: &mut Rig| {
        let mut fx = rig.intent(Intent::TakeScreenshot);
        fx.extend(rig.intent(Intent::ToggleRecording));
        fx
    };
    assert!(capture(&mut rig).is_empty());
    let generation = rig.start_stream();
    let url = "http://127.0.0.1:1/x.ps".to_owned();
    rig.respond(generation, Event::StreamReady { url });
    rig.player(generation, PlayerEvent::FileLoaded);
    assert!(capture(&mut rig).is_empty(), "no picture yet");

    rig.player(generation, PlayerEvent::PictureShown);
    assert_eq!(
        capture(&mut rig),
        vec![
            Effect::Screenshot { generation },
            Effect::StartRecording { generation }
        ]
    );
    rig.intent(Intent::ToggleStream);
    rig.start_stream();
    assert!(!rig.state.capture_enabled(), "the next stream starts over");
}

#[test]
fn every_way_to_end_the_stream_ends_the_recording_first() {
    let endings: [fn(&mut Rig, Generation) -> Vec<Effect>; 5] = [
        |rig, _| rig.intent(Intent::ToggleStream),
        |rig, _| rig.intent(Intent::Relogin),
        |rig, _| rig.intent(Intent::Close),
        |rig, generation| rig.respond(generation, Event::StreamEnded),
        |rig, generation| rig.player(generation, PlayerEvent::EndFile { error: None }),
    ];
    for end in endings {
        let mut rig = Rig::ready();
        let generation = rig.watch();
        rig.intent(Intent::ToggleRecording);
        let fx = end(&mut rig, generation);
        let players: Vec<_> = fx
            .iter()
            .filter(|e| matches!(e, Effect::StopRecording | Effect::PlayerStop))
            .collect();
        assert_eq!(players, [&Effect::StopRecording, &Effect::PlayerStop]);
        assert_eq!(rig.state.recording, None);
    }
}

#[test]
fn selecting_another_camera_keeps_recording_the_running_one() {
    let mut rig = Rig::ready();
    rig.watch();
    rig.intent(Intent::ToggleRecording);
    assert!(rig.intent(Intent::SelectChannel(1)).is_empty());
    assert!(rig.state.recording.is_some());
    assert_eq!(
        rig.intent(Intent::ToggleRecording),
        vec![Effect::StopRecording]
    );
}

#[test]
fn ticks_count_the_recording_seconds_and_wake_once_per_second() {
    let mut rig = Rig::ready();
    rig.watch();
    let start = rig.now;
    rig.intent(Intent::ToggleRecording);
    assert_eq!(
        rig.state.next_deadline(),
        Some(start + Duration::from_secs(1))
    );
    rig.advance(Duration::from_millis(61_500));
    rig.input(Input::Tick);
    assert_eq!(rig.state.recording.unwrap().seconds, 61);
    assert_eq!(
        rig.state.next_deadline(),
        Some(start + Duration::from_secs(62))
    );
}

#[test]
fn an_aborted_recording_ends_but_a_late_failure_spares_the_next_one() {
    let mut rig = Rig::ready();
    let generation = rig.watch();
    rig.intent(Intent::ToggleRecording);
    rig.capture(generation, CaptureEvent::RecordingAborted);
    assert_eq!(rig.state.recording, None);
    assert!(rig.state.toast.as_ref().unwrap().error);

    rig.intent(Intent::ToggleRecording);
    rig.intent(Intent::ToggleRecording);
    rig.intent(Intent::ToggleRecording);
    rig.capture(generation, CaptureEvent::RecordingFailed);
    assert!(rig.state.recording.is_some());
}

#[test]
fn the_result_is_shown_for_five_seconds_even_after_the_stream_ended() {
    let mut rig = Rig::ready();
    let generation = rig.watch();
    rig.intent(Intent::ToggleStream);
    rig.capture(generation, CaptureEvent::RecordingSaved("/v/a.mkv".into()));
    let toast = rig.state.toast.clone().unwrap();
    assert_eq!(toast.text, "Rekaman disimpan: /v/a.mkv");
    assert!(!toast.error);
    assert_eq!(rig.state.next_deadline(), Some(rig.now + TOAST_TIME));
    rig.advance(TOAST_TIME);
    rig.input(Input::Tick);
    assert_eq!(rig.state.toast, None);
    // Only the next alarm poll is left.
    let poll = rig.state.watch.as_ref().map(AlarmWatch::next_poll);
    assert_eq!(rig.state.next_deadline(), poll);
}

fn alarm(id: &str, minute: u8) -> Alarm {
    Alarm {
        id: id.to_owned(),
        time: format!("2026-01-01 08:{minute:02}:00"),
        picture: Some(Secret::new("https://example.invalid/p")),
    }
}

fn notifications(fx: &[Effect]) -> usize {
    fx.iter()
        .filter(|e| matches!(e, Effect::Notify { .. }))
        .count()
}

/// Ticks and returns the generation of the poll that was sent.
fn poll(rig: &mut Rig) -> Generation {
    let fx = rig.input(Input::Tick);
    let request = requests(&fx)[0];
    assert!(matches!(request.command, Command::LoadAlarms { .. }));
    request.generation
}

#[test]
fn alarms_are_polled_one_at_a_time_after_each_answer() {
    let mut rig = Rig::ready();
    let generation = poll(&mut rig);
    rig.advance(POLL_INTERVAL);
    assert!(rig.input(Input::Tick).is_empty());
    rig.respond(generation, Event::Alarms(Vec::new()));
    assert!(rig.input(Input::Tick).is_empty());
    rig.advance(POLL_INTERVAL);
    assert_eq!(poll(&mut rig), generation);
}

#[test]
fn only_alarms_newer_than_the_first_answer_notify_once() {
    let mut rig = Rig::ready();
    let generation = poll(&mut rig);
    let first = rig.respond(generation, Event::Alarms(vec![alarm("a", 1)]));
    assert_eq!(notifications(&first), 0);
    let both = vec![alarm("c", 3), alarm("b", 2), alarm("a", 1)];
    let second = rig.respond(generation, Event::Alarms(both.clone()));
    assert_eq!(notifications(&second), 1);
    let repeated = rig.respond(generation, Event::Alarms(both));
    assert_eq!(notifications(&repeated), 0);
    // The newest one was deleted: what remains is old.
    let shorter = rig.respond(generation, Event::Alarms(vec![alarm("a", 1)]));
    assert_eq!(notifications(&shorter), 0);
}

#[test]
fn the_first_alarm_of_a_quiet_camera_notifies() {
    let mut rig = Rig::ready();
    let generation = poll(&mut rig);
    rig.respond(generation, Event::Alarms(Vec::new()));
    let fx = rig.respond(generation, Event::Alarms(vec![alarm("a", 1)]));
    assert_eq!(notifications(&fx), 1);
}

#[test]
fn answers_of_the_previous_camera_are_ignored() {
    let mut rig = Rig::ready();
    let old = poll(&mut rig);
    rig.intent(Intent::SelectChannel(1));
    let new = poll(&mut rig);
    assert_ne!(old, new);
    rig.respond(old, Event::Alarms(vec![alarm("a", 1)]));
    assert!(
        rig.state
            .watch
            .as_ref()
            .is_some_and(|w| w.alarms.is_empty())
    );
}

/// Id of the alarm whose picture is requested.
fn wanted_picture(fx: &[Effect]) -> Option<String> {
    match commands(fx).as_slice() {
        [Command::LoadAlarmImage { id, .. }] => Some(id.clone()),
        [] => None,
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn pictures_load_one_by_one_only_while_the_history_is_open() {
    let mut rig = Rig::ready();
    let generation = poll(&mut rig);
    let closed = rig.respond(
        generation,
        Event::Alarms(vec![alarm("b", 2), alarm("a", 1)]),
    );
    assert!(closed.is_empty());
    let opened = rig.intent(Intent::ShowHistory(true));
    assert_eq!(wanted_picture(&opened), Some("b".to_owned()));
    let next = rig.respond(
        generation,
        Event::AlarmImage {
            id: "b".to_owned(),
            picture: None,
        },
    );
    assert_eq!(wanted_picture(&next), Some("a".to_owned()));
    let done = rig.respond(
        generation,
        Event::AlarmImage {
            id: "a".to_owned(),
            picture: None,
        },
    );
    assert_eq!(wanted_picture(&done), None);
}

#[test]
fn a_poll_does_not_request_the_picture_in_flight_again() {
    let mut rig = Rig::ready();
    let generation = poll(&mut rig);
    let alarms = Event::Alarms(vec![alarm("b", 2), alarm("a", 1)]);
    rig.respond(generation, alarms.clone());
    let fx = rig.intent(Intent::ShowHistory(true));
    assert_eq!(wanted_picture(&fx), Some("b".to_owned()));
    rig.advance(POLL_INTERVAL);
    let fx = rig.respond(generation, alarms.clone());
    assert_eq!(wanted_picture(&fx), None);
    // A request that got lost must not stop the others for good.
    rig.advance(Duration::from_secs(60));
    let fx = rig.respond(generation, alarms);
    assert_eq!(wanted_picture(&fx), Some("b".to_owned()));
}

#[test]
fn a_failed_picture_is_tried_three_times_once_per_poll() {
    let mut rig = Rig::ready();
    let generation = poll(&mut rig);
    rig.intent(Intent::ShowHistory(true));
    for attempt in 1..=5 {
        let fx = rig.respond(generation, Event::Alarms(vec![alarm("a", 1)]));
        let wanted = wanted_picture(&fx);
        assert_eq!(wanted.is_some(), attempt <= 3, "attempt {attempt}");
        if let Some(id) = wanted {
            let fx = rig.respond(generation, Event::AlarmImage { id, picture: None });
            assert_eq!(wanted_picture(&fx), None);
        }
    }
}

#[test]
fn a_disarmed_camera_is_not_polled_and_leaves_the_history_tab() {
    let mut rig = Rig::ready();
    poll(&mut rig);
    rig.intent(Intent::ShowHistory(true));
    rig.intent(Intent::SelectChannel(2));
    assert!(rig.input(Input::Tick).is_empty());
    assert!(rig.state.watch.is_none() && !rig.state.history_open);
}

fn clip_file(complete: bool) -> Option<ClipFile> {
    Some(ClipFile {
        path: "/v/a.mpg".into(),
        complete,
    })
}

/// A rig that shows alarm "a".
fn with_alarm() -> Rig {
    let mut rig = Rig::ready();
    let generation = poll(&mut rig);
    rig.respond(generation, Event::Alarms(vec![alarm("a", 1)]));
    rig
}

/// Asks for the recording of alarm "a" and answers with `file`.
fn download(rig: &mut Rig, file: Option<ClipFile>) {
    let fx = rig.intent(Intent::DownloadClip("a".to_owned()));
    let session = requests(&fx)[0].generation;
    let id = "a".to_owned();
    rig.respond(session, Event::Clip { id, file });
}

#[test]
fn an_incomplete_recording_plays_and_a_failed_retry_keeps_it() {
    let mut rig = with_alarm();
    download(&mut rig, clip_file(false));
    let toast = rig.state.toast.clone().unwrap();
    assert!(!toast.error && toast.text.starts_with(text::CLIP_INCOMPLETE));
    assert!(rig.state.download_enabled("a"));
    download(&mut rig, None);
    assert!(rig.state.toast.as_ref().is_some_and(|toast| toast.error));
    let fx = rig.intent(Intent::PlayClip("a".to_owned()));
    assert!(matches!(fx.last(), Some(Effect::PlayerLoad { .. })));
}

#[test]
fn a_recording_is_never_started_again_by_itself() {
    let mut rig = with_alarm();
    download(&mut rig, clip_file(true));
    rig.intent(Intent::PlayClip("a".to_owned()));
    let generation = rig.state.stream_generation().unwrap();
    rig.player(generation, PlayerEvent::FileLoaded);
    rig.player(generation, PlayerEvent::Buffering(true));
    rig.advance(STALL_LIMIT * 2);
    assert!(rig.tick().is_empty());
    assert_eq!(rig.state.stream_generation(), Some(generation));
}

#[test]
fn a_recording_that_cannot_be_opened_can_be_downloaded_again() {
    let mut rig = with_alarm();
    download(&mut rig, clip_file(true));
    assert!(!rig.state.download_enabled("a"));
    rig.intent(Intent::PlayClip("a".to_owned()));
    let generation = rig.state.stream_generation().unwrap();
    let error = Some("loading failed".to_owned());
    rig.player(generation, PlayerEvent::EndFile { error });
    assert_eq!(rig.state.stream, Stream::Idle);
    assert_eq!(rig.state.status, text::CLIP_UNPLAYABLE);
    assert!(rig.state.download_enabled("a"));
}

#[test]
fn a_new_login_does_not_wait_for_an_old_download() {
    let mut rig = with_alarm();
    rig.intent(Intent::DownloadClip("a".to_owned()));
    assert!(!rig.state.download_enabled("a"));
    rig.intent(Intent::Relogin);
    let fx = rig.intent(creds("me@example.com", "pw"));
    let login = requests(&fx)[0].generation;
    rig.respond(login, Event::LoginOk);
    assert!(rig.state.download_enabled("a"));
}

#[test]
fn a_recording_is_played_only_after_it_was_downloaded() {
    let mut rig = Rig::ready();
    let generation = poll(&mut rig);
    rig.respond(
        generation,
        Event::Alarms(vec![alarm("a", 1), alarm("b", 2)]),
    );
    assert!(rig.intent(Intent::PlayClip("a".to_owned())).is_empty());
    let fx = rig.intent(Intent::DownloadClip("a".to_owned()));
    let request = requests(&fx)[0];
    let Command::DownloadClip { camera, time, .. } = &request.command else {
        panic!("{request:?}");
    };
    // The file is named after these, whatever is selected when it is saved.
    assert_eq!(camera, "Cam");
    assert_eq!(time, "2026-01-01 08:01:00");
    let session = request.generation;
    // One at a time.
    assert!(rig.intent(Intent::DownloadClip("b".to_owned())).is_empty());
    let id = "a".to_owned();
    let file = clip_file(true);
    rig.respond(session, Event::Clip { id, file });
    let live = rig.start_stream();
    let fx = rig.intent(Intent::PlayClip("a".to_owned()));
    assert!(fx.contains(&Effect::PlayerStop));
    assert!(matches!(
        fx.last(),
        Some(Effect::PlayerLoad { url, generation }) if url == "/v/a.mpg" && *generation != live
    ));
    assert_eq!(rig.state.toggle_label(), text::BACK_TO_LIVE);
    rig.input(Input::ClipPosition(ClipPosition {
        at: 1000,
        length: 28_000,
    }));
    let fx = rig.intent(Intent::Seek(99_000));
    assert_eq!(fx, vec![Effect::PlayerSeek(28_000)]);
    let fx = rig.intent(Intent::ToggleStream);
    assert!(
        commands(&fx)
            .iter()
            .any(|c| matches!(c, Command::StartStream { .. }))
    );
    assert_eq!(rig.state.playing_clip, None);
    assert!(rig.intent(Intent::Seek(0)).is_empty());
}

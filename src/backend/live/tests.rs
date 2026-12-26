use super::*;
use crate::state::{Channel, PtzAction, Secret};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::{Duration, Instant};

const PUBLIC_KEY: &str = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDcG61CgiiHPzsLp9c/V5qqv9yj9DI0wWK+OCkHu3JCAR76kLVZrKaQZ42eEuZ/qsMLGhV2ke1nDz/c6P4LsxBxzFrzvDxFNgtpfaGLs+P+VvMoLKjRbtLwc+vxNbVxVSuI3T6rfNHCiNwpOl3rbPeUB41pxK8xXuWBIvosNqw6mQIDAQAB";
const PASSWORD: &str = "hunter2-secret";

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    body: String,
}

type Handler = dyn Fn(&Seen) -> Value + Send + Sync;

/// A local HTTP server answering every request through `handler`. `{host}`
/// in a response stands for the server's own address.
struct Fake {
    host: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Fake {
    fn start(handler: impl Fn(&Seen) -> Value + Send + Sync + 'static) -> Self {
        let handler: Arc<Handler> = Arc::new(handler);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = thread::spawn({
            let (host, seen, stop) = (host.clone(), seen.clone(), stop.clone());
            move || {
                while !stop.load(Ordering::Acquire) {
                    let Ok((stream, _)) = listener.accept() else {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    };
                    stream.set_nonblocking(false).unwrap();
                    serve_one(stream, &host, &seen, &*handler);
                }
            }
        });
        Self {
            host,
            seen,
            stop,
            thread: Some(thread),
        }
    }

    fn config(&self) -> LiveConfig {
        LiveConfig {
            api_url: Some(self.host.clone()),
            plain_http: true,
            feature_code: Some("f".repeat(32)),
        }
    }

    fn paths(&self) -> Vec<String> {
        lock(&self.seen).iter().map(|s| s.path.clone()).collect()
    }

    fn bodies(&self, path: &str) -> Vec<String> {
        lock(&self.seen)
            .iter()
            .filter(|s| s.path == path)
            .map(|s| s.body.clone())
            .collect()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

fn serve_one(stream: std::net::TcpStream, host: &str, seen: &Mutex<Vec<Seen>>, handler: &Handler) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        if header == "\r\n" {
            break;
        }
        if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let target = line.split_whitespace().nth(1).unwrap_or_default();
    let request = Seen {
        path: target.split('?').next().unwrap().to_owned(),
        body: String::from_utf8(body).unwrap(),
    };
    lock(seen).push(request.clone());
    let response = handler(&request);
    let status = response["__status"].as_u64().unwrap_or(200);
    let payload = response.to_string().replace("{host}", host);
    // The client may have gone away (cancelled test): ignore write errors.
    let _ = write!(
        reader.get_mut(),
        "HTTP/1.1 {status} X\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",
        payload.len()
    );
}

fn ok() -> Value {
    json!({"meta": {"code": 200}})
}

fn logged_in(session: &str) -> Value {
    json!({
        "meta": {"code": 200},
        "loginSession": {"sessionId": session, "rfSessionId": format!("rf-{session}")},
        "loginUser": {"username": "internal-user"},
        "loginArea": {"apiDomain": "{host}"},
    })
}

fn page() -> Value {
    json!({
        "meta": {"code": 200},
        "VTM": {"r1": {}},
        "STATUS": {"AA1111111": {"isEncrypt": 1}},
        "resourceInfos": [{"resourceId": "r1", "deviceSerial": "AA1111111", "localIndex": 1}],
        "deviceInfos": [{"deviceSerial": "AA1111111", "name": "Garasi", "status": 1}],
    })
}

/// Cloud that accepts any password and serves one camera.
fn cloud(request: &Seen) -> Value {
    match request.path.as_str() {
        "/v3/users/publickey" => json!({"meta": {"code": 200}, "publicKey": PUBLIC_KEY}),
        "/v3/users/login/v6" => logged_in("s1"),
        "/v3/userdevices/v1/resources/pagelist" => page(),
        p if p.ends_with("/ptzControl") => ok(),
        other => panic!("unexpected request {other}"),
    }
}

struct Rig {
    backend: LiveBackend,
    dir: tempfile::TempDir,
}

impl Rig {
    fn new(config: LiveConfig) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self::in_dir(dir, config)
    }

    fn in_dir(dir: tempfile::TempDir, config: LiveConfig) -> Self {
        let backend =
            LiveBackend::with_config(dir.path().join("token.json"), Arc::new(|| {}), config)
                .unwrap();
        Self { backend, dir }
    }

    fn token_path(&self) -> PathBuf {
        self.dir.path().join("token.json")
    }

    fn send(&mut self, n: u64, command: Command) {
        self.backend.send(Request {
            generation: Generation(n),
            command,
        });
    }

    /// Polls until `count` responses arrived; panics after 5 s.
    fn collect(&mut self, count: usize) -> Vec<Response> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut got = Vec::new();
        while got.len() < count {
            assert!(Instant::now() < deadline, "timed out; got {got:?}");
            got.extend(self.backend.poll());
            thread::sleep(Duration::from_millis(2));
        }
        got
    }
}

fn login(password: &str) -> Command {
    Command::Login {
        email: "me@example.com".into(),
        password: Secret::new(password),
    }
}

fn ptz(commands: &'static [PtzCommand], action: PtzAction) -> Command {
    Command::Ptz {
        serial: "AA1111111".into(),
        channel: 1,
        commands,
        action,
        speed: 4,
    }
}

fn reply(generation: u64, event: Event) -> Response {
    Response {
        generation: Generation(generation),
        event,
    }
}

fn camera() -> Channel {
    Channel {
        serial: "AA1111111".into(),
        channel: 1,
        label: "Garasi  (AA1111111 ch1)".into(),
        online: true,
        encrypted: true,
    }
}

#[test]
fn login_ok_saves_the_token_privately_and_keeps_secrets_out_of_events() {
    let fake = Fake::start(cloud);
    let mut rig = Rig::new(fake.config());
    rig.send(3, login(PASSWORD));
    let responses = rig.collect(1);
    assert_eq!(responses, vec![reply(3, Event::LoginOk)]);

    let saved = std::fs::read_to_string(rig.token_path()).unwrap();
    assert!(saved.contains("\"s1\""), "token persisted");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(rig.token_path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let shown = format!("{responses:?}");
    assert!(!shown.contains(PASSWORD) && !shown.contains("s1"));
}

#[test]
fn mfa_flow_prompts_then_accepts_the_code() {
    let fake = Fake::start(|request| match request.path.as_str() {
        "/v3/users/login/v6" if request.body.contains("smsCode=123456") => logged_in("s2"),
        "/v3/users/login/v6" => json!({"meta": {"code": 6002}}),
        "/v3/sms/nologin/checkcode" => ok(),
        _ => cloud(request),
    });
    let mut rig = Rig::new(fake.config());
    rig.send(1, login(PASSWORD));
    let first = rig.collect(1);
    assert!(matches!(&first[0].event, Event::MfaRequired(prompt) if !prompt.is_empty()));
    assert_eq!(first[0].generation, Generation(1));

    rig.send(
        1,
        Command::SubmitMfa {
            code: Secret::new("123456"),
        },
    );
    assert_eq!(rig.collect(1), vec![reply(1, Event::LoginOk)]);
    assert!(rig.token_path().is_file());
}

#[test]
fn a_rejected_mfa_code_fails_the_login() {
    let fake = Fake::start(|request| match request.path.as_str() {
        "/v3/users/login/v6" if request.body.contains("smsCode=") => {
            json!({"meta": {"code": 1013}})
        }
        "/v3/users/login/v6" => json!({"meta": {"code": 6002}}),
        "/v3/sms/nologin/checkcode" => ok(),
        _ => cloud(request),
    });
    let mut rig = Rig::new(fake.config());
    rig.send(1, login(PASSWORD));
    rig.collect(1);
    rig.send(
        1,
        Command::SubmitMfa {
            code: Secret::new("000000"),
        },
    );
    let got = rig.collect(1);
    assert!(matches!(&got[0].event, Event::LoginFailed(_)), "{got:?}");
    assert!(!rig.token_path().exists());
}

#[test]
fn wrong_password_reports_login_failed_without_the_password() {
    let fake = Fake::start(|request| match request.path.as_str() {
        "/v3/users/login/v6" => json!({"meta": {"code": 1013}}),
        _ => cloud(request),
    });
    let mut rig = Rig::new(fake.config());
    rig.send(5, login(PASSWORD));
    let got = rig.collect(1);
    assert_eq!(got[0].generation, Generation(5));
    let Event::LoginFailed(message) = &got[0].event else {
        panic!("{got:?}");
    };
    assert!(!message.is_empty() && !message.contains(PASSWORD));
    assert!(!rig.token_path().exists());
}

#[test]
fn load_channels_after_login_parses_the_pagelist() {
    let fake = Fake::start(cloud);
    let mut rig = Rig::new(fake.config());
    rig.send(1, login(PASSWORD));
    rig.collect(1);
    rig.send(2, Command::LoadChannels);
    assert_eq!(
        rig.collect(1),
        vec![reply(2, Event::Channels(vec![camera()]))]
    );
}

#[test]
fn a_token_file_at_startup_logs_in_without_a_password() {
    let fake = Fake::start(cloud);
    let dir = tempfile::tempdir().unwrap();
    let mut token = fake
        .config()
        .client(None, None, fake.config().template())
        .unwrap()
        .export_token();
    token.session_id = Some("old".into());
    token.rf_session_id = Some("rf-old".into());
    save_token(&dir.path().join("token.json"), &token).unwrap();

    let mut rig = Rig::in_dir(dir, fake.config());
    rig.send(1, Command::LoadChannels);
    assert_eq!(
        rig.collect(1),
        vec![reply(1, Event::Channels(vec![camera()]))]
    );
    assert!(!fake.paths().contains(&"/v3/users/login/v6".to_owned()));
}

#[test]
fn a_rotated_session_is_saved_to_the_token_file() {
    let rejected = Arc::new(AtomicBool::new(false));
    let fake = Fake::start({
        let rejected = rejected.clone();
        move |request| match request.path.as_str() {
            "/v3/userdevices/v1/resources/pagelist" if !rejected.swap(true, Ordering::AcqRel) => {
                json!({"__status": 401})
            }
            "/v3/apigateway/login" => json!({
                "meta": {"code": 200},
                "sessionInfo": {"sessionId": "rotated", "refreshSessionId": "rf-rotated"},
            }),
            _ => cloud(request),
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let mut token = fake.config().template();
    token.session_id = Some("old".into());
    token.rf_session_id = Some("rf-old".into());
    save_token(&dir.path().join("token.json"), &token).unwrap();

    let mut rig = Rig::in_dir(dir, fake.config());
    rig.send(1, Command::LoadChannels);
    assert_eq!(
        rig.collect(1),
        vec![reply(1, Event::Channels(vec![camera()]))]
    );
    // `persist_rotation` runs right after the response is queued.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !std::fs::read_to_string(rig.token_path())
        .unwrap()
        .contains("rotated")
    {
        assert!(Instant::now() < deadline, "rotated token never saved");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn requests_before_login_fail_without_touching_the_network() {
    let fake = Fake::start(cloud);
    let mut rig = Rig::new(fake.config());
    rig.send(1, Command::LoadChannels);
    rig.send(2, ptz(&[PtzCommand::Up], PtzAction::Start));
    assert_eq!(
        rig.collect(2),
        vec![
            reply(1, Event::ChannelsFailed(NOT_LOGGED_IN.into())),
            reply(2, Event::PtzFailed(NOT_LOGGED_IN.into())),
        ]
    );
    assert!(fake.paths().is_empty());
}

#[test]
fn channel_failure_is_reported() {
    let fake = Fake::start(|request| match request.path.as_str() {
        "/v3/userdevices/v1/resources/pagelist" => json!({"__status": 500}),
        _ => cloud(request),
    });
    let mut rig = Rig::new(fake.config());
    rig.send(1, login(PASSWORD));
    rig.collect(1);
    rig.send(2, Command::LoadChannels);
    let got = rig.collect(1);
    assert!(
        matches!(&got[0].event, Event::ChannelsFailed(m) if !m.is_empty()),
        "{got:?}"
    );
}

fn ptz_commands(fake: &Fake) -> Vec<String> {
    fake.bodies("/v3/devices/AA1111111/ptzControl")
        .iter()
        .map(|body| {
            let command = body.split('&').find_map(|p| p.strip_prefix("command="));
            let action = body.split('&').find_map(|p| p.strip_prefix("action="));
            format!("{}:{}", command.unwrap(), action.unwrap())
        })
        .collect()
}

#[test]
fn a_diagonal_sends_its_commands_in_order() {
    let fake = Fake::start(cloud);
    let mut rig = Rig::new(fake.config());
    rig.send(1, login(PASSWORD));
    rig.collect(1);
    rig.send(
        2,
        ptz(&[PtzCommand::Up, PtzCommand::Left], PtzAction::Start),
    );
    rig.send(2, ptz(&[PtzCommand::Up, PtzCommand::Left], PtzAction::Stop));
    // A trailing request proves the worker has finished the PTZ ones.
    rig.send(3, Command::LoadChannels);
    rig.collect(1);
    assert_eq!(
        ptz_commands(&fake),
        ["UP:START", "LEFT:START", "UP:STOP", "LEFT:STOP"]
    );
}

#[test]
fn ptz_stops_at_the_first_error() {
    let fake = Fake::start(|request| {
        if request.path.ends_with("/ptzControl") {
            json!({"meta": {"code": 500}})
        } else {
            cloud(request)
        }
    });
    let mut rig = Rig::new(fake.config());
    rig.send(1, login(PASSWORD));
    rig.collect(1);
    rig.send(
        2,
        ptz(&[PtzCommand::Up, PtzCommand::Left], PtzAction::Start),
    );
    let got = rig.collect(1);
    assert!(
        matches!(&got[0].event, Event::PtzFailed(m) if !m.is_empty()),
        "{got:?}"
    );
    assert_eq!(got[0].generation, Generation(2));
    assert_eq!(ptz_commands(&fake), ["UP:START"], "LEFT never sent");
}

#[test]
fn a_cancelled_login_is_discarded_even_if_the_cloud_answers_later() {
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let fake = Fake::start(move |request| {
        if request.path == "/v3/users/login/v6" {
            let _ = lock(&gate).recv_timeout(Duration::from_secs(5));
        }
        cloud(request)
    });
    let mut rig = Rig::new(fake.config());
    rig.send(1, login(PASSWORD));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !fake.paths().contains(&"/v3/users/login/v6".to_owned()) {
        assert!(Instant::now() < deadline, "login never reached the server");
        thread::sleep(Duration::from_millis(2));
    }
    rig.send(1, Command::CancelLogin);
    // One token per login request (the second login passes the gate too).
    release.send(()).unwrap();
    release.send(()).unwrap();

    // The login worker is now free again: a new login succeeds, and it is
    // the only event.
    rig.send(2, login(PASSWORD));
    assert_eq!(rig.collect(1), vec![reply(2, Event::LoginOk)]);
    thread::sleep(Duration::from_millis(50));
    assert!(rig.backend.poll().is_empty());
}

/// A scripted stream server. `alive` counts running instances so tests can
/// assert that sessions never overlap.
struct FakeServer {
    status: Arc<Mutex<StreamStatus>>,
    alive: Arc<AtomicUsize>,
}

impl StreamHandle for FakeServer {
    fn url(&self) -> &str {
        "http://127.0.0.1:1/fake.ps"
    }

    fn status(&self) -> StreamStatus {
        lock(&self.status).clone()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.alive.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Streams {
    rig: Rig,
    alive: Arc<AtomicUsize>,
    /// Status cell of every server started, so tests can script it without
    /// keeping a server alive.
    started: Arc<Mutex<Vec<Arc<Mutex<StreamStatus>>>>>,
    /// `Err` makes the next start fail with that message.
    fail_with: Arc<Mutex<Option<StartError>>>,
    /// `decrypt` flag of every start request.
    decrypts: Arc<Mutex<Vec<bool>>>,
}

impl Streams {
    fn new() -> Self {
        let alive = Arc::new(AtomicUsize::new(0));
        let started: Arc<Mutex<Vec<Arc<Mutex<StreamStatus>>>>> = Arc::default();
        let fail_with: Arc<Mutex<Option<StartError>>> = Arc::default();
        let decrypts: Arc<Mutex<Vec<bool>>> = Arc::default();
        let starter: Starter = Box::new({
            let (alive, started, fail_with, decrypts) = (
                alive.clone(),
                started.clone(),
                fail_with.clone(),
                decrypts.clone(),
            );
            move |_serial, _channel, decrypt| {
                lock(&decrypts).push(decrypt);
                assert_eq!(alive.load(Ordering::Acquire), 0, "sessions overlap");
                if let Some(error) = lock(&fail_with).take() {
                    return Err(error);
                }
                alive.fetch_add(1, Ordering::AcqRel);
                let status = Arc::new(Mutex::new(StreamStatus::Connecting));
                lock(&started).push(status.clone());
                Ok(Arc::new(FakeServer {
                    status,
                    alive: alive.clone(),
                }))
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let backend = LiveBackend::build(
            dir.path().join("token.json"),
            Arc::new(|| {}),
            LiveConfig::default(),
            Some(starter),
        )
        .unwrap();
        Self {
            rig: Rig { backend, dir },
            alive,
            started,
            fail_with,
            decrypts,
        }
    }

    fn start(&mut self, n: u64) {
        self.rig.send(
            n,
            Command::StartStream {
                serial: "AA1111111".into(),
                channel: 1,
                decrypt: false,
            },
        );
    }

    fn set_status(&self, index: usize, status: StreamStatus) {
        *lock(&lock(&self.started)[index]) = status;
    }
}

fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn ready(n: u64) -> Response {
    reply(
        n,
        Event::StreamReady {
            url: "http://127.0.0.1:1/fake.ps".into(),
        },
    )
}

#[test]
fn stream_ready_carries_the_url_and_generation() {
    let mut s = Streams::new();
    s.start(4);
    assert_eq!(s.rig.collect(1), vec![ready(4)]);
}

#[test]
fn start_failure_is_reported_as_stream_failed() {
    let mut s = Streams::new();
    *lock(&s.fail_with) = Some(StartError::Message("device is not reachable".into()));
    s.start(2);
    assert_eq!(
        s.rig.collect(1),
        vec![reply(
            2,
            Event::StreamFailed("device is not reachable".into())
        )]
    );
    assert_eq!(s.alive.load(Ordering::Acquire), 0);
}

#[test]
fn decrypt_is_forwarded_to_the_starter() {
    let mut s = Streams::new();
    for (n, decrypt) in [(1, true), (2, false)] {
        s.rig.send(
            n,
            Command::StartStream {
                serial: "AA1111111".into(),
                channel: 1,
                decrypt,
            },
        );
        assert_eq!(s.rig.collect(1), vec![ready(n)]);
    }
    assert_eq!(*lock(&s.decrypts), [true, false]);
}

#[test]
fn key_errors_map_to_indonesian_texts_without_secrets() {
    use ezvizapi::Error;
    let api = |message| Error::Api {
        code: Some(0),
        message,
    };
    let cases = [
        (Error::MfaRequired, true, KEY_NEEDS_CODE),
        (Error::DeviceUnreachable, true, DEVICE_UNREACHABLE),
        (api("could not get camera encryption key"), true, KEY_FAILED),
        (api("camera key missing from response"), true, KEY_FAILED),
        // Without decrypt an API error keeps ezvizapi's own text.
        (
            api("could not get the camera encryption key"),
            false,
            "EZVIZ API error: could not get the camera encryption key (code 0)",
        ),
    ];
    for (error, decrypt, expected) in cases {
        let mut s = Streams::new();
        *lock(&s.fail_with) = Some(StartError::Api(error));
        s.rig.send(
            1,
            Command::StartStream {
                serial: "AA1111111".into(),
                channel: 1,
                decrypt,
            },
        );
        assert_eq!(
            s.rig.collect(1),
            vec![reply(1, Event::StreamFailed(expected.into()))]
        );
    }
}

#[test]
fn the_end_of_a_playing_stream_is_reported_once_as_ended() {
    let mut s = Streams::new();
    s.start(1);
    s.rig.collect(1);
    s.set_status(0, StreamStatus::Streaming);
    thread::sleep(Duration::from_millis(250));
    s.set_status(0, StreamStatus::Ended("camera stopped".into()));
    assert_eq!(s.rig.collect(1), vec![reply(1, Event::StreamEnded)]);
    thread::sleep(Duration::from_millis(300));
    assert!(s.rig.backend.poll().is_empty(), "reported only once");
}

#[test]
fn a_stream_that_ends_before_any_media_fails_with_the_reason() {
    let mut s = Streams::new();
    s.start(1);
    s.rig.collect(1);
    s.set_status(0, StreamStatus::Ended("camera unreachable".into()));
    assert_eq!(
        s.rig.collect(1),
        vec![reply(1, Event::StreamFailed("camera unreachable".into()))]
    );
}

#[test]
fn stop_drops_the_server_and_silences_the_session() {
    let mut s = Streams::new();
    s.start(1);
    s.rig.collect(1);
    s.rig.send(1, Command::StopStream);
    eventually("server to stop", || s.alive.load(Ordering::Acquire) == 0);
    // An end status after stop must not produce an event.
    s.set_status(0, StreamStatus::Ended("late".into()));
    thread::sleep(Duration::from_millis(250));
    assert!(s.rig.backend.poll().is_empty());
}

#[test]
fn restart_joins_the_previous_session_before_starting_the_next() {
    let mut s = Streams::new();
    for n in 1..=5 {
        s.start(n);
        // The starter asserts `alive == 0` on every start.
        assert_eq!(s.rig.collect(1), vec![ready(n)]);
        assert_eq!(s.alive.load(Ordering::Acquire), 1);
    }
    assert_eq!(lock(&s.started).len(), 5);
}

#[test]
fn a_start_without_login_fails_with_the_login_message() {
    let mut rig = Rig::new(LiveConfig::default());
    rig.send(
        1,
        Command::StartStream {
            serial: "AA1111111".into(),
            channel: 1,
            decrypt: false,
        },
    );
    assert_eq!(
        rig.collect(1),
        vec![reply(1, Event::StreamFailed(NOT_LOGGED_IN.into()))]
    );
}

#[test]
fn drop_stops_a_running_stream() {
    let mut s = Streams::new();
    s.start(1);
    s.rig.collect(1);
    let alive = s.alive.clone();
    drop(s);
    assert_eq!(alive.load(Ordering::Acquire), 0);
}

#[test]
fn drop_joins_both_workers_even_with_requests_queued() {
    let mut rig = Rig::new(LiveConfig::default());
    for n in 0..20 {
        rig.send(n, Command::LoadChannels);
        rig.send(n, login("x"));
    }
    let start = Instant::now();
    drop(rig);
    assert!(start.elapsed() < Duration::from_secs(5));
}

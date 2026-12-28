//! Scripted backend for tests and UI development. It behaves like the live
//! backend as far as threads and queues are concerned: one request worker
//! (login, channels, PTZ) and one thread per stream session, all owned by
//! [`MockBackend`] and joined on drop.
#![forbid(unsafe_code)]

use std::io;
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::workers::{CancelToken, Emitter, RequestQueue};
use super::{Backend, Wake};
use crate::state::{
    Alarm, Channel, ClipFile, Command, Event, Generation, Picture, Request, Response, Secret,
};

const REQUEST_QUEUE: usize = 64;
const EVENT_QUEUE: usize = 256;
const MFA_PROMPT: &str = "Masukkan kode MFA yang dikirim EZVIZ ke email/HP:";

/// What a stream session does after `StartStream`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamScript {
    /// `StreamReady` after `after`; then `StreamEnded` after `ends_after`, or
    /// never.
    Ready {
        after: Duration,
        ends_after: Option<Duration>,
    },
    /// `StreamFailed` after `after`.
    Fail { after: Duration },
    /// Nothing ever happens (exercises the startup deadline).
    Hang,
}

#[derive(Debug, Clone)]
pub struct MockScript {
    /// Simulated network delay of login, MFA, channel and PTZ requests.
    pub latency: Duration,
    /// `Some(p)`: only password `p` works. `None`: any password works.
    pub accepted_password: Option<String>,
    /// `Some(c)`: login asks for an MFA code and only `c` is accepted.
    pub mfa_code: Option<String>,
    pub channels: Vec<Channel>,
    pub stream: StreamScript,
    /// `Some(m)`: every PTZ START fails with `m`.
    pub ptz_error: Option<String>,
    /// Every camera has these alarms, newest first.
    pub alarms: Vec<Alarm>,
    /// A new motion alarm appears on every n-th `LoadAlarms`.
    pub new_alarm_every: Option<usize>,
}

/// The cameras of the visual reference: one online and encrypted, one online
/// and plain, one offline. Serials are invented.
pub fn demo_channels() -> Vec<Channel> {
    let channel = |name: &str, serial: &str, online: bool, encrypted: bool, armed: bool| Channel {
        serial: serial.to_owned(),
        channel: 1,
        label: format!("{name}  ({serial} ch1)"),
        online,
        encrypted,
        armed,
    };
    vec![
        channel("Garasi", "AA1111111", true, true, true),
        channel("Teras", "BB2222222", true, false, false),
        channel("Halaman", "CC3333333", false, false, false),
    ]
}

fn demo_alarm(minute: usize) -> Alarm {
    Alarm {
        id: format!("demo-{minute}"),
        time: format!("2026-01-01 08:{minute:02}:00"),
        picture: Some(Secret::new("mock://picture")),
    }
}

fn demo_alarms() -> Vec<Alarm> {
    vec![demo_alarm(2), demo_alarm(1)]
}

fn demo_picture() -> Picture {
    let (width, height) = (16, 9);
    let rgba = (0..width * height)
        .flat_map(|i| [(i % width * 16) as u8, 90, 140, 255])
        .collect();
    Picture {
        width,
        height,
        rgba,
        // Not an image file: the preview falls back to the thumbnail.
        file: Vec::new().into(),
    }
}

impl MockScript {
    /// No delays: for tests.
    pub fn instant() -> Self {
        Self {
            latency: Duration::ZERO,
            accepted_password: None,
            mfa_code: None,
            channels: demo_channels(),
            stream: StreamScript::Ready {
                after: Duration::ZERO,
                ends_after: None,
            },
            ptz_error: None,
            alarms: demo_alarms(),
            new_alarm_every: None,
        }
    }

    /// Small delays so that status transitions are visible by eye.
    pub fn demo() -> Self {
        Self {
            latency: Duration::from_millis(150),
            stream: StreamScript::Ready {
                after: Duration::from_millis(400),
                ends_after: None,
            },
            new_alarm_every: Some(2),
            ..Self::instant()
        }
    }
}

/// One running stream; dropping it cancels and joins its thread (R1, R4).
struct StreamSession {
    cancel: Arc<CancelToken>,
    handle: Option<JoinHandle<()>>,
}

impl StreamSession {
    fn spawn(
        generation: Generation,
        url: String,
        script: StreamScript,
        emitter: &Emitter,
    ) -> io::Result<Self> {
        let cancel = CancelToken::new();
        let emitter = emitter.with_cancel(cancel.clone());
        let handle = thread::Builder::new()
            .name("mock-stream".into())
            .spawn(move || run_stream(generation, url, script, &emitter))?;
        Ok(Self {
            cancel,
            handle: Some(handle),
        })
    }
}

impl Drop for StreamSession {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(handle) = self.handle.take()
            && handle.join().is_err()
        {
            tracing::error!("mock stream thread panicked");
        }
    }
}

fn run_stream(generation: Generation, url: String, script: StreamScript, emitter: &Emitter) {
    let cancel = &emitter.cancel;
    match script {
        StreamScript::Ready { after, ends_after } => {
            if cancel.sleep(after) || !emitter.emit(generation, Event::StreamReady { url }) {
                return;
            }
            match ends_after {
                Some(delay) => {
                    if !cancel.sleep(delay) {
                        emitter.emit(generation, Event::StreamEnded);
                    }
                }
                None => cancel.wait(),
            }
        }
        StreamScript::Fail { after } => {
            if !cancel.sleep(after) {
                emitter.emit(
                    generation,
                    Event::StreamFailed("mock stream failure".into()),
                );
            }
        }
        StreamScript::Hang => cancel.wait(),
    }
}

struct Worker {
    script: MockScript,
    queue: Arc<RequestQueue>,
    emitter: Emitter,
    processed: Arc<Mutex<Vec<Command>>>,
    mfa_pending: Option<Generation>,
    stream: Option<StreamSession>,
    alarm_polls: usize,
}

impl Worker {
    fn run(mut self) {
        while let Some(request) = self.queue.pop() {
            self.processed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request.command.clone());
            self.handle(request);
        }
        // `self.stream` is dropped here: the session is cancelled and joined.
    }

    /// True when shutting down during the simulated delay.
    fn delay(&self) -> bool {
        self.emitter.cancel.sleep(self.script.latency)
    }

    fn finish_login(&mut self, generation: Generation) {
        self.mfa_pending = None;
        self.emitter.emit(generation, Event::LoginOk);
    }

    fn handle(
        &mut self,
        Request {
            generation,
            command,
        }: Request,
    ) {
        match command {
            Command::Login { password, .. } => {
                if self.delay() {
                    return;
                }
                let accepted = self
                    .script
                    .accepted_password
                    .as_deref()
                    .is_none_or(|expected| expected == password.expose());
                if !accepted {
                    self.emitter.emit(
                        generation,
                        Event::LoginFailed("Email atau password salah".into()),
                    );
                } else if self.script.mfa_code.is_some() {
                    self.mfa_pending = Some(generation);
                    self.emitter
                        .emit(generation, Event::MfaRequired(MFA_PROMPT.into()));
                } else {
                    self.finish_login(generation);
                }
            }
            Command::SubmitMfa { code } => {
                if self.mfa_pending != Some(generation) || self.delay() {
                    return;
                }
                if self.script.mfa_code.as_deref() == Some(code.expose()) {
                    self.finish_login(generation);
                } else {
                    self.mfa_pending = None;
                    self.emitter.emit(
                        generation,
                        Event::LoginFailed("Kode MFA ditolak: kode salah".into()),
                    );
                }
            }
            Command::CancelLogin => self.mfa_pending = None,
            Command::LoadChannels => {
                if !self.delay() {
                    self.emitter
                        .emit(generation, Event::Channels(self.script.channels.clone()));
                }
            }
            Command::Ptz { action, .. } => {
                if self.delay() {
                    return;
                }
                if let Some(message) = &self.script.ptz_error
                    && action == crate::state::PtzAction::Start
                {
                    self.emitter
                        .emit(generation, Event::PtzFailed(message.clone()));
                }
            }
            Command::StartStream {
                serial, channel, ..
            } => {
                // R4: the previous session is joined before the next starts.
                self.stream = None;
                let url = format!("mock://{serial}_{channel}");
                match StreamSession::spawn(
                    generation,
                    url,
                    self.script.stream.clone(),
                    &self.emitter,
                ) {
                    Ok(session) => self.stream = Some(session),
                    Err(error) => {
                        self.emitter
                            .emit(generation, Event::StreamFailed(error.to_string()));
                    }
                }
            }
            Command::StopStream => self.stream = None,
            Command::LoadAlarms { .. } => {
                if self.delay() {
                    return;
                }
                self.alarm_polls += 1;
                if let Some(every) = self.script.new_alarm_every
                    && self.alarm_polls.is_multiple_of(every)
                {
                    let minute = 2 + self.alarm_polls / every;
                    self.script.alarms.insert(0, demo_alarm(minute % 60));
                    self.script.alarms.truncate(20);
                }
                self.emitter
                    .emit(generation, Event::Alarms(self.script.alarms.clone()));
            }
            Command::DownloadClip { id, .. } => {
                if !self.delay() {
                    // Nothing is saved; it plays like the mock streams.
                    let file = Some(ClipFile {
                        path: "mock://clip".into(),
                        complete: true,
                    });
                    self.emitter.emit(generation, Event::Clip { id, file });
                }
            }
            Command::LoadAlarmImage { id, .. } => {
                if !self.delay() {
                    let picture = Some(demo_picture());
                    self.emitter
                        .emit(generation, Event::AlarmImage { id, picture });
                }
            }
        }
    }
}

pub struct MockBackend {
    queue: Arc<RequestQueue>,
    events: Receiver<Response>,
    cancel: Arc<CancelToken>,
    worker: Option<JoinHandle<()>>,
    processed: Arc<Mutex<Vec<Command>>>,
}

impl MockBackend {
    pub fn new(script: MockScript, wake: Wake) -> io::Result<Self> {
        Self::with_capacity(script, wake, REQUEST_QUEUE, EVENT_QUEUE)
    }

    pub fn with_capacity(
        script: MockScript,
        wake: Wake,
        request_capacity: usize,
        event_capacity: usize,
    ) -> io::Result<Self> {
        let queue = Arc::new(RequestQueue::new(request_capacity));
        let (events_tx, events) = sync_channel(event_capacity);
        let cancel = CancelToken::new();
        let processed = Arc::new(Mutex::new(Vec::new()));
        let worker = Worker {
            script,
            queue: queue.clone(),
            emitter: Emitter {
                events: events_tx,
                cancel: cancel.clone(),
                wake,
            },
            processed: processed.clone(),
            mfa_pending: None,
            stream: None,
            alarm_polls: 0,
        };
        let handle = thread::Builder::new()
            .name("mock-worker".into())
            .spawn(move || worker.run())?;
        Ok(Self {
            queue,
            events,
            cancel,
            worker: Some(handle),
            processed,
        })
    }

    /// Every command the worker has dequeued so far, in order.
    pub fn processed(&self) -> Vec<Command> {
        self.processed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Backend for MockBackend {
    fn send(&mut self, request: Request) {
        if !self.queue.push(request) {
            tracing::warn!("mock backend request queue full or closed; request dropped");
        }
    }

    fn poll(&mut self) -> Vec<Response> {
        self.events.try_iter().collect()
    }
}

impl Drop for MockBackend {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.queue.close();
        if let Some(handle) = self.worker.take()
            && handle.join().is_err()
        {
            tracing::error!("mock worker thread panicked");
        }
    }
}

#[cfg(test)]
mod tests;

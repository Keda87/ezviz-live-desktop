//! The real backend: EZVIZ cloud over `ezvizapi`. Five owned worker threads,
//! joined on drop: login (login, MFA), requests (pagelist, PTZ), stream, alarms
//! (alarm list, pictures) and clips (SD card recordings).
//!
//! The token never leaves this module: it is saved with `save_token` (0600)
//! and held in memory; no event, log line or `Debug` output carries it.
#![forbid(unsafe_code)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ezvizapi::{
    EzvizClient, LoginResult, StreamOptions, StreamServer, StreamStatus, Token, load_token,
    save_token,
};

use super::workers::{CancelToken, Emitter, RequestQueue};
use super::{Backend, Wake};
use crate::channels::parse_channels;
use crate::state::{Command, Event, Generation, PtzAction, PtzCommand, Request, Response};

mod alarms;
mod clips;

use alarms::AlarmWorker;
use clips::ClipWorker;

const LOGIN_QUEUE: usize = 8;
const REQUEST_QUEUE: usize = 64;
const EVENT_QUEUE: usize = 256;
const NOT_LOGGED_IN: &str = "Belum login";
const KEY_NEEDS_CODE: &str = "Kamera butuh kode verifikasi (belum didukung di aplikasi)";
const DEVICE_UNREACHABLE: &str = "Kamera tidak terjangkau";
const KEY_FAILED: &str = "Gagal mengambil kunci enkripsi kamera";
/// How long `Drop` waits for a worker stuck in a blocking call.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
const STREAM_QUEUE: usize = 16;
/// How often a running stream is checked for its end.
const STREAM_POLL: Duration = Duration::from_millis(100);
/// Pause before a failed PTZ STOP is sent again.
const PTZ_STOP_RETRY: Duration = Duration::from_millis(200);
/// One poll and one picture are in flight; the rest absorbs camera switches.
const ALARM_QUEUE: usize = 8;
const MFA_REJECTED: &str = "Kode MFA ditolak";

/// Where the backend connects. The default is the real EZVIZ cloud; tests
/// point it at a local fake server.
#[derive(Debug, Clone, Default)]
pub struct LiveConfig {
    /// API host (`host:port`) for a first login; `None` keeps ezvizapi's
    /// default region.
    pub api_url: Option<String>,
    /// Plain HTTP instead of HTTPS. Tests only.
    pub plain_http: bool,
    /// Fixed device id; `None` derives it from the host MAC address.
    pub feature_code: Option<String>,
}

impl LiveConfig {
    fn template(&self) -> Token {
        let mut token = Token::new_empty();
        if let Some(api_url) = &self.api_url {
            token.api_url.clone_from(api_url);
        }
        token.feature_code.clone_from(&self.feature_code);
        token
    }

    fn client(
        &self,
        account: Option<&str>,
        password: Option<&str>,
        token: Token,
    ) -> ezvizapi::Result<EzvizClient> {
        let mut client = EzvizClient::new(account, password, Some(token))?;
        if self.plain_http {
            client.use_plain_http();
        }
        Ok(client)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The one owner of the token, shared by every worker. `rev` counts changes
/// (new login, refresh rotation); a client built at an older `rev` is stale.
struct Session {
    token: Option<Token>,
    rev: u64,
}

struct LoginWorker {
    config: LiveConfig,
    token_path: PathBuf,
    session: Arc<Mutex<Session>>,
    queue: Arc<RequestQueue>,
    emitter: Emitter,
    /// Generation of the last `CancelLogin`, set by the UI thread so a login
    /// blocked in HTTP is discarded when it returns.
    cancelled: Arc<AtomicU64>,
    /// A client waiting for its MFA code.
    pending: Option<(Generation, EzvizClient)>,
}

impl LoginWorker {
    fn run(mut self) {
        while let Some(request) = self.queue.pop() {
            self.handle(request);
        }
    }

    fn was_cancelled(&self, generation: Generation) -> bool {
        self.cancelled.load(Ordering::Acquire) == generation.0
    }

    fn handle(
        &mut self,
        Request {
            generation,
            command,
        }: Request,
    ) {
        match command {
            Command::Login { email, password } => {
                self.pending = None;
                let result = self
                    .config
                    .client(
                        Some(&email),
                        Some(password.expose()),
                        self.config.template(),
                    )
                    .and_then(|mut client| {
                        let result = client.login(None)?;
                        Ok((client, result))
                    });
                match result {
                    Ok((client, result)) => self.finish(generation, client, result),
                    Err(error) => self.fail(generation, &error.to_string()),
                }
            }
            Command::SubmitMfa { code } => {
                let Some((pending, mut client)) = self.pending.take() else {
                    return;
                };
                if pending != generation {
                    self.pending = Some((pending, client));
                    return;
                }
                match client.login(Some(code.expose())) {
                    Ok(LoginResult::MfaRequired { .. }) => self.fail(generation, MFA_REJECTED),
                    Ok(result) => self.finish(generation, client, result),
                    Err(error) => self.fail(generation, &error.to_string()),
                }
            }
            Command::CancelLogin => {
                if self.pending.as_ref().is_some_and(|(g, _)| *g == generation) {
                    self.pending = None;
                }
            }
            _ => tracing::error!("live login worker got a command it does not handle"),
        }
    }

    fn fail(&self, generation: Generation, message: &str) {
        if !self.was_cancelled(generation) {
            self.emitter
                .emit(generation, Event::LoginFailed(message.to_owned()));
        }
    }

    fn finish(&mut self, generation: Generation, client: EzvizClient, result: LoginResult) {
        if self.was_cancelled(generation) {
            return;
        }
        match result {
            LoginResult::MfaRequired { prompt } => {
                self.pending = Some((generation, client));
                self.emitter.emit(generation, Event::MfaRequired(prompt));
            }
            LoginResult::LoggedIn(token) => {
                {
                    // Saved under the lock, so a stream still refreshing the
                    // previous session cannot overwrite the file.
                    let mut session = lock(&self.session);
                    if let Err(error) = save_token(&self.token_path, &token) {
                        // The session still works in memory; the next start
                        // will ask for a login again.
                        tracing::warn!(%error, "could not save the token");
                    }
                    session.token = Some(token);
                    session.rev += 1;
                }
                self.emitter.emit(generation, Event::LoginOk);
            }
        }
    }
}

/// One worker's cloud client, built from the shared [`Session`] token.
///
/// Each worker has its own slot so a slow call in one (a stream start) never
/// delays another (PTZ). Refreshing rotates the session, so the token has a
/// single owner: a client that rotated it publishes the new token (and saves
/// the file) only if nobody else rotated meanwhile, and a slot whose `rev` is
/// behind rebuilds its client from the session token before the next call.
/// A running stream keeps using the client that started it: when it reconnects
/// it may rotate the token on its own thread, long after the start returned.
/// Limitations: two slots refreshing at the very same moment both use the old
/// refresh id; the loser fails with an expired session and the user logs in
/// again. A stream whose session another slot has rotated cannot refresh it,
/// so its reconnect can fail; a new start works.
struct ClientSlot {
    config: LiveConfig,
    token_path: PathBuf,
    session: Arc<Mutex<Session>>,
    client: Option<EzvizClient>,
    /// `Session::rev` this client was built from or last published at. Shared
    /// with the client's rotation callback; written under the session lock.
    rev: Arc<AtomicU64>,
}

/// Makes a client's token the session token and saves it, unless the session
/// moved on since `rev`. Returns false for such a stale client. `token` is read
/// under the session lock, so an older token cannot overwrite a newer one.
fn publish(
    session: &Mutex<Session>,
    token_path: &Path,
    rev: &AtomicU64,
    token: impl FnOnce() -> Token,
) -> bool {
    let mut session = lock(session);
    if session.rev != rev.load(Ordering::Acquire) {
        return false;
    }
    let token = token();
    if session.token.as_ref() == Some(&token) {
        return true;
    }
    if let Err(error) = save_token(token_path, &token) {
        tracing::warn!(%error, "could not save the refreshed token");
    }
    session.token = Some(token);
    session.rev += 1;
    rev.store(session.rev, Ordering::Release);
    true
}

impl ClientSlot {
    fn new(config: LiveConfig, token_path: PathBuf, session: Arc<Mutex<Session>>) -> Self {
        Self {
            config,
            token_path,
            session,
            client: None,
            rev: Arc::default(),
        }
    }

    /// Rebuilds the client when a login or another slot changed the session.
    fn client(&mut self) -> Result<&mut EzvizClient, String> {
        let (token, rev) = {
            let session = lock(&self.session);
            (session.token.clone(), session.rev)
        };
        if self.client.is_none() || self.rev.load(Ordering::Acquire) != rev {
            let token = token.ok_or_else(|| NOT_LOGGED_IN.to_owned())?;
            let mut client = self
                .config
                .client(None, None, token)
                .map_err(|error| error.to_string())?;
            // A new counter: a stream of the previous client keeps the old one
            // and so stays stale.
            let rev = Arc::new(AtomicU64::new(rev));
            client.on_token_rotated({
                let (session, path, rev) =
                    (self.session.clone(), self.token_path.clone(), rev.clone());
                move |token| {
                    publish(&session, &path, &rev, || token.clone());
                }
            });
            self.client = Some(client);
            self.rev = rev;
        }
        self.client.as_mut().ok_or_else(|| NOT_LOGGED_IN.to_owned())
    }

    /// Publishes what the rotation callback does not report (discovered service
    /// URLs), or drops the client when the session has moved on.
    fn persist_token(&mut self) {
        let Some(client) = &self.client else { return };
        if !publish(&self.session, &self.token_path, &self.rev, || {
            client.export_token()
        }) {
            self.client = None;
        }
    }
}

struct RequestWorker {
    slot: ClientSlot,
    queue: Arc<RequestQueue>,
    emitter: Emitter,
}

impl RequestWorker {
    fn run(mut self) {
        while let Some(request) = self.queue.pop() {
            self.handle(request);
            self.slot.persist_token();
        }
    }

    fn handle(
        &mut self,
        Request {
            generation,
            command,
        }: Request,
    ) {
        // A STOP is sent even during shutdown, or the camera keeps moving.
        let is_stop = matches!(
            command,
            Command::Ptz {
                action: PtzAction::Stop,
                ..
            }
        );
        if self.emitter.cancel.is_cancelled() && !is_stop {
            return;
        }
        match command {
            Command::LoadChannels => {
                let result = self
                    .slot
                    .client()
                    .and_then(|client| client.get_page_list().map_err(|error| error.to_string()));
                let event = match result {
                    Ok(page) => Event::Channels(parse_channels(&page)),
                    Err(message) => Event::ChannelsFailed(message),
                };
                self.emitter.emit(generation, event);
            }
            Command::Ptz {
                serial,
                channel,
                commands,
                action,
                speed,
            } => {
                if let Err(message) = self.ptz(&serial, channel, commands, action, speed) {
                    self.emitter.emit(generation, Event::PtzFailed(message));
                }
            }
            _ => tracing::error!("live request worker got a command it does not handle"),
        }
    }

    /// Sends the commands in order. A START gives up at the first error. A
    /// STOP must end the motion, so every command is sent even when one fails
    /// or the backend is shutting down, and the failed ones are tried once
    /// more.
    fn ptz(
        &mut self,
        serial: &str,
        channel: u8,
        commands: &[PtzCommand],
        action: PtzAction,
        speed: u8,
    ) -> Result<(), String> {
        let client = self.slot.client()?;
        let mut send = |command: PtzCommand| {
            let (command, action) = (command.as_str(), action.as_str());
            client
                .ptz_control(command, serial, action, speed, channel)
                .map(drop)
                .map_err(|error| format!("{command} {action}: {error}"))
        };
        if action == PtzAction::Start {
            for &command in commands {
                if self.emitter.cancel.is_cancelled() {
                    break;
                }
                send(command)?;
            }
            return Ok(());
        }

        let mut failed = Vec::new();
        for &command in commands {
            if let Err(message) = send(command) {
                tracing::warn!(%message, "PTZ STOP failed, retrying");
                failed.push(command);
            }
        }
        if failed.is_empty() {
            return Ok(());
        }
        self.emitter.cancel.sleep(PTZ_STOP_RETRY);
        let mut result = Ok(());
        for command in failed {
            // Sent before `and`, so one failure does not skip the other STOP.
            let sent = send(command);
            result = result.and(sent);
        }
        result
    }
}

/// What the stream worker needs from a running local stream server.
trait StreamHandle: Send + Sync {
    fn url(&self) -> &str;
    fn status(&self) -> StreamStatus;
}

impl StreamHandle for StreamServer {
    fn url(&self) -> &str {
        StreamServer::url(self)
    }

    fn status(&self) -> StreamStatus {
        StreamServer::status(self)
    }
}

/// Starts a stream for `(serial, channel)`; blocking (HTTP).
type Starter = Box<
    dyn FnMut(&mut ClientSlot, &str, u8, bool) -> Result<Arc<dyn StreamHandle>, StartError> + Send,
>;

enum StartError {
    /// Ready-made, secret-free text.
    Message(String),
    Api(ezvizapi::Error),
}

impl StartError {
    /// UI text. Camera key problems get fixed Indonesian texts; other API
    /// errors keep ezvizapi's text, which never carries secrets.
    fn message(&self, decrypt: bool) -> String {
        match self {
            StartError::Message(message) => message.clone(),
            StartError::Api(ezvizapi::Error::MfaRequired) => KEY_NEEDS_CODE.into(),
            StartError::Api(ezvizapi::Error::DeviceUnreachable) => DEVICE_UNREACHABLE.into(),
            StartError::Api(ezvizapi::Error::Api { message, .. })
                if decrypt && message.contains("key") =>
            {
                KEY_FAILED.into()
            }
            StartError::Api(error) => error.to_string(),
        }
    }
}

/// One running stream: the server plus the thread that reports its end.
/// Dropping it cancels and joins the poller, then stops and joins the server
/// (R1, R4).
struct StreamSession {
    cancel: Arc<CancelToken>,
    poller: Option<JoinHandle<()>>,
    /// Held so the server stops only after the poller is joined.
    server: Arc<dyn StreamHandle>,
}

impl StreamSession {
    fn spawn(
        generation: Generation,
        server: Arc<dyn StreamHandle>,
        emitter: &Emitter,
    ) -> io::Result<Self> {
        let cancel = CancelToken::new();
        let emitter = emitter.with_cancel(cancel.clone());
        let polled = server.clone();
        let poller = thread::Builder::new()
            .name("live-stream-poll".into())
            .spawn(move || poll_stream(generation, &*polled, &emitter))?;
        Ok(Self {
            cancel,
            poller: Some(poller),
            server,
        })
    }
}

impl Drop for StreamSession {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(poller) = self.poller.take()
            && poller.join().is_err()
        {
            tracing::error!("live stream poller panicked");
        }
        // Logged here and not by the poller: mpv can notice the end first, and
        // then the poller is cancelled before it sees the reason.
        if let StreamStatus::Ended(reason) = self.server.status() {
            tracing::info!(%reason, "camera session ended");
        }
        // `server` is the last reference now; dropping it stops the server.
    }
}

/// Reports the end of the stream once: `StreamEnded` after media flowed,
/// `StreamFailed` when it ended before any media.
fn poll_stream(generation: Generation, server: &dyn StreamHandle, emitter: &Emitter) {
    let mut streamed = false;
    while !emitter.cancel.sleep(STREAM_POLL) {
        match server.status() {
            StreamStatus::Connecting => {}
            StreamStatus::Streaming => streamed = true,
            StreamStatus::Ended(reason) => {
                let event = if streamed {
                    Event::StreamEnded
                } else {
                    Event::StreamFailed(reason)
                };
                emitter.emit(generation, event);
                return;
            }
        }
    }
}

struct StreamWorker {
    slot: ClientSlot,
    start: Starter,
    queue: Arc<RequestQueue>,
    emitter: Emitter,
    session: Option<StreamSession>,
}

impl StreamWorker {
    fn run(mut self) {
        while let Some(request) = self.queue.pop() {
            self.handle(request);
        }
        // `self.session` is dropped here: cancelled and joined.
    }

    fn handle(
        &mut self,
        Request {
            generation,
            command,
        }: Request,
    ) {
        match command {
            Command::StopStream => self.session = None,
            Command::StartStream {
                serial,
                channel,
                decrypt,
            } => {
                // R4: the previous session is joined before the next starts.
                self.session = None;
                let started = (self.start)(&mut self.slot, &serial, channel, decrypt);
                self.slot.persist_token();
                match started {
                    // A newer Start/Stop is already queued: this one is stale.
                    Ok(_) if !self.queue.is_empty() || self.emitter.cancel.is_cancelled() => {}
                    Ok(server) => {
                        let url = server.url().to_owned();
                        match StreamSession::spawn(generation, server, &self.emitter) {
                            Ok(session) => {
                                tracing::info!(decrypt, "stream opened");
                                self.session = Some(session);
                                self.emitter.emit(generation, Event::StreamReady { url });
                            }
                            Err(error) => {
                                self.emitter
                                    .emit(generation, Event::StreamFailed(error.to_string()));
                            }
                        }
                    }
                    Err(message) => {
                        self.emitter
                            .emit(generation, Event::StreamFailed(message.message(decrypt)));
                    }
                }
            }
            _ => tracing::error!("live stream worker got a command it does not handle"),
        }
    }
}

/// The production starter: `start_stream` on the stream worker's client.
fn real_starter() -> Starter {
    Box::new(|slot, serial, channel, decrypt| {
        let result = slot
            .client()
            .map_err(StartError::Message)
            .and_then(|client| {
                client
                    .start_stream(serial, channel, StreamOptions { decrypt })
                    .map_err(StartError::Api)
            });
        result.map(|server| Arc::new(server) as Arc<dyn StreamHandle>)
    })
}

/// A worker thread that reports its end, so `Drop` can wait with a deadline.
struct Worker {
    name: &'static str,
    handle: JoinHandle<()>,
    /// Disconnects when the thread ends (also by panic).
    ended: Receiver<()>,
}

impl Worker {
    fn spawn(name: &'static str, run: impl FnOnce() + Send + 'static) -> io::Result<Self> {
        let (guard, ended) = sync_channel::<()>(0);
        let handle = thread::Builder::new().name(name.into()).spawn(move || {
            let _guard = guard;
            run();
        })?;
        Ok(Self {
            name,
            handle,
            ended,
        })
    }

    fn join_until(self, deadline: Instant) {
        let wait = deadline.saturating_duration_since(Instant::now());
        match self.ended.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    worker = self.name,
                    "worker still busy at shutdown; abandoned"
                );
            }
            _ => {
                if self.handle.join().is_err() {
                    tracing::error!(worker = self.name, "live worker thread panicked");
                }
            }
        }
    }
}

pub struct LiveBackend {
    login_queue: Arc<RequestQueue>,
    request_queue: Arc<RequestQueue>,
    stream_queue: Arc<RequestQueue>,
    alarm_queue: Arc<RequestQueue>,
    clip_queue: Arc<RequestQueue>,
    events: Receiver<Response>,
    cancel: Arc<CancelToken>,
    cancelled: Arc<AtomicU64>,
    workers: Vec<Worker>,
}

impl LiveBackend {
    /// Loads the token at `token_path` when the file exists. Recordings are
    /// saved in `clips_dir`.
    pub fn new(token_path: PathBuf, clips_dir: PathBuf, wake: Wake) -> io::Result<Self> {
        Self::with_config(token_path, clips_dir, wake, LiveConfig::default())
    }

    pub fn with_config(
        token_path: PathBuf,
        clips_dir: PathBuf,
        wake: Wake,
        config: LiveConfig,
    ) -> io::Result<Self> {
        Self::build(token_path, clips_dir, wake, config, None)
    }

    /// `starter` replaces the real stream start (tests).
    fn build(
        token_path: PathBuf,
        clips_dir: PathBuf,
        wake: Wake,
        config: LiveConfig,
        starter: Option<Starter>,
    ) -> io::Result<Self> {
        let token = match load_token(&token_path) {
            Ok(token) => Some(token),
            Err(ezvizapi::Error::TokenNotFound(_)) => None,
            Err(error) => {
                tracing::warn!(%error, "ignoring the unreadable token file");
                None
            }
        };
        let session = Arc::new(Mutex::new(Session { token, rev: 0 }));
        let login_queue = Arc::new(RequestQueue::new(LOGIN_QUEUE));
        let request_queue = Arc::new(RequestQueue::new(REQUEST_QUEUE));
        let stream_queue = Arc::new(RequestQueue::latest_stream_wins(STREAM_QUEUE));
        let alarm_queue = Arc::new(RequestQueue::new(ALARM_QUEUE));
        let clip_queue = Arc::new(RequestQueue::new(1));
        let (events_tx, events) = sync_channel(EVENT_QUEUE);
        let cancel = CancelToken::new();
        let cancelled = Arc::new(AtomicU64::new(u64::MAX));
        let emitter = Emitter {
            events: events_tx,
            cancel: cancel.clone(),
            wake,
        };

        let login = LoginWorker {
            config: config.clone(),
            token_path: token_path.clone(),
            session: session.clone(),
            queue: login_queue.clone(),
            emitter: emitter.clone(),
            cancelled: cancelled.clone(),
            pending: None,
        };
        let request = RequestWorker {
            slot: ClientSlot::new(config.clone(), token_path.clone(), session.clone()),
            queue: request_queue.clone(),
            emitter: emitter.clone(),
        };
        let alarms = AlarmWorker::new(
            ClientSlot::new(config.clone(), token_path.clone(), session.clone()),
            alarm_queue.clone(),
            emitter.clone(),
            !config.plain_http,
        );
        let clips = ClipWorker {
            slot: ClientSlot::new(config.clone(), token_path.clone(), session.clone()),
            queue: clip_queue.clone(),
            emitter: emitter.clone(),
            dir: clips_dir,
        };
        let stream = StreamWorker {
            slot: ClientSlot::new(config, token_path, session),
            start: starter.unwrap_or_else(real_starter),
            queue: stream_queue.clone(),
            emitter: emitter.clone(),
            session: None,
        };
        let mut backend = Self {
            login_queue,
            request_queue,
            stream_queue,
            alarm_queue,
            clip_queue,
            events,
            cancel,
            cancelled,
            workers: Vec::new(),
        };
        // On a spawn error `backend` drops here and joins what started.
        backend
            .workers
            .push(Worker::spawn("live-login", move || login.run())?);
        backend
            .workers
            .push(Worker::spawn("live-requests", move || request.run())?);
        backend
            .workers
            .push(Worker::spawn("live-stream", move || stream.run())?);
        backend
            .workers
            .push(Worker::spawn("live-alarms", move || alarms.run())?);
        backend
            .workers
            .push(Worker::spawn("live-clips", move || clips.run())?);
        Ok(backend)
    }
}

impl Backend for LiveBackend {
    fn send(&mut self, request: Request) {
        let generation = request.generation;
        let queue = match &request.command {
            Command::Login { .. } | Command::SubmitMfa { .. } => &self.login_queue,
            Command::CancelLogin => {
                self.cancelled.store(generation.0, Ordering::Release);
                &self.login_queue
            }
            Command::LoadChannels | Command::Ptz { .. } => &self.request_queue,
            Command::LoadAlarms { .. } | Command::LoadAlarmImage { .. } => &self.alarm_queue,
            Command::DownloadClip { .. } => &self.clip_queue,
            Command::StartStream { .. } | Command::StopStream => &self.stream_queue,
        };
        if !queue.push(request) {
            tracing::warn!("live backend queue full or closed; request dropped");
        }
    }

    fn poll(&mut self) -> Vec<Response> {
        self.events.try_iter().collect()
    }
}

impl Drop for LiveBackend {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.login_queue.close();
        self.request_queue.close();
        self.stream_queue.close();
        self.alarm_queue.close();
        self.clip_queue.close();
        // R1: blocking HTTP cannot be interrupted, so a worker that has not
        // finished after SHUTDOWN_GRACE is abandoned instead of freezing the
        // window close. It ends on its own once its call returns.
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        for worker in self.workers.drain(..) {
            worker.join_until(deadline);
        }
    }
}

#[cfg(test)]
mod tests;

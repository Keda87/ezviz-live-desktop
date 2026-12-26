//! The real backend: EZVIZ cloud over `ezvizapi`. Two owned worker threads,
//! both joined on drop: a login worker (login, MFA) and a request worker
//! (pagelist, PTZ). Streams arrive with M2; until then `StartStream` fails
//! right away.
//!
//! The token never leaves this module: it is saved with `save_token` (0600)
//! and held in memory; no event, log line or `Debug` output carries it.
#![forbid(unsafe_code)]

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use ezvizapi::{EzvizClient, LoginResult, Token, load_token, save_token};

use super::workers::{CancelToken, Emitter, RequestQueue};
use super::{Backend, Wake};
use crate::channels::parse_channels;
use crate::state::{Command, Event, Generation, PtzCommand, Request, Response};

const LOGIN_QUEUE: usize = 8;
const REQUEST_QUEUE: usize = 64;
const EVENT_QUEUE: usize = 256;
const NOT_LOGGED_IN: &str = "Belum login";
const STREAM_UNSUPPORTED: &str = "Stream belum didukung";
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

/// The session shared by both workers. `epoch` changes on every new login so
/// the request worker rebuilds its client.
struct Session {
    token: Option<Token>,
    epoch: u64,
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
                if let Err(error) = save_token(&self.token_path, &token) {
                    // The session still works in memory; the next start
                    // will ask for a login again.
                    tracing::warn!(%error, "could not save the token");
                }
                {
                    let mut session = lock(&self.session);
                    session.token = Some(token);
                    session.epoch += 1;
                }
                self.emitter.emit(generation, Event::LoginOk);
            }
        }
    }
}

struct RequestWorker {
    config: LiveConfig,
    token_path: PathBuf,
    session: Arc<Mutex<Session>>,
    queue: Arc<RequestQueue>,
    emitter: Emitter,
    client: Option<EzvizClient>,
    epoch: u64,
    /// The token as last saved, to detect refresh rotations.
    saved: Option<Token>,
}

impl RequestWorker {
    fn run(mut self) {
        while let Some(request) = self.queue.pop() {
            self.handle(request);
            self.persist_rotation();
        }
    }

    /// Rebuilds the client when a new login replaced the session.
    fn client(&mut self) -> Result<&mut EzvizClient, String> {
        let (token, epoch) = {
            let session = lock(&self.session);
            (session.token.clone(), session.epoch)
        };
        if self.client.is_none() || self.epoch != epoch {
            let token = token.ok_or_else(|| NOT_LOGGED_IN.to_owned())?;
            self.client = Some(
                self.config
                    .client(None, None, token.clone())
                    .map_err(|error| error.to_string())?,
            );
            self.saved = Some(token);
            self.epoch = epoch;
        }
        self.client.as_mut().ok_or_else(|| NOT_LOGGED_IN.to_owned())
    }

    /// ezvizapi rotates the session on refresh or re-login; keep the file
    /// and the shared copy current.
    fn persist_rotation(&mut self) {
        let Some(client) = &self.client else { return };
        let token = client.export_token();
        if self.saved.as_ref() == Some(&token) {
            return;
        }
        if let Err(error) = save_token(&self.token_path, &token) {
            tracing::warn!(%error, "could not save the refreshed token");
        }
        {
            let mut session = lock(&self.session);
            if session.epoch == self.epoch {
                session.token = Some(token.clone());
            }
        }
        self.saved = Some(token);
    }

    fn handle(
        &mut self,
        Request {
            generation,
            command,
        }: Request,
    ) {
        if self.emitter.cancel.is_cancelled() {
            return;
        }
        match command {
            Command::LoadChannels => {
                let event = match self
                    .client()
                    .and_then(|client| client.get_page_list().map_err(|error| error.to_string()))
                {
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
                if let Err(message) = self.ptz(&serial, channel, commands, action.as_str(), speed) {
                    self.emitter.emit(generation, Event::PtzFailed(message));
                }
            }
            _ => tracing::error!("live request worker got a command it does not handle"),
        }
    }

    /// Sends the commands in order and stops at the first error.
    fn ptz(
        &mut self,
        serial: &str,
        channel: u8,
        commands: &[PtzCommand],
        action: &str,
        speed: u8,
    ) -> Result<(), String> {
        let cancel = self.emitter.cancel.clone();
        let client = self.client()?;
        for command in commands {
            if cancel.is_cancelled() {
                break;
            }
            client
                .ptz_control(command.as_str(), serial, action, speed, channel)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

pub struct LiveBackend {
    login_queue: Arc<RequestQueue>,
    request_queue: Arc<RequestQueue>,
    events: Receiver<Response>,
    emitter: Emitter,
    cancel: Arc<CancelToken>,
    cancelled: Arc<AtomicU64>,
    workers: Vec<JoinHandle<()>>,
}

impl LiveBackend {
    /// Loads the token at `token_path` when the file exists.
    pub fn new(token_path: PathBuf, wake: Wake) -> io::Result<Self> {
        Self::with_config(token_path, wake, LiveConfig::default())
    }

    pub fn with_config(token_path: PathBuf, wake: Wake, config: LiveConfig) -> io::Result<Self> {
        let token = match load_token(&token_path) {
            Ok(token) => Some(token),
            Err(ezvizapi::Error::TokenNotFound(_)) => None,
            Err(error) => {
                tracing::warn!(%error, "ignoring the unreadable token file");
                None
            }
        };
        let session = Arc::new(Mutex::new(Session { token, epoch: 0 }));
        let login_queue = Arc::new(RequestQueue::new(LOGIN_QUEUE));
        let request_queue = Arc::new(RequestQueue::new(REQUEST_QUEUE));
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
            config,
            token_path,
            session,
            queue: request_queue.clone(),
            emitter: emitter.clone(),
            client: None,
            epoch: 0,
            saved: None,
        };
        let mut backend = Self {
            login_queue,
            request_queue,
            events,
            emitter,
            cancel,
            cancelled,
            workers: Vec::new(),
        };
        // On a spawn error `backend` drops here and joins what started.
        backend.workers.push(
            thread::Builder::new()
                .name("live-login".into())
                .spawn(move || login.run())?,
        );
        backend.workers.push(
            thread::Builder::new()
                .name("live-requests".into())
                .spawn(move || request.run())?,
        );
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
            Command::StartStream { .. } => {
                // M2: no fake success.
                self.emitter
                    .try_emit(generation, Event::StreamFailed(STREAM_UNSUPPORTED.into()));
                return;
            }
            Command::StopStream => return,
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
        for handle in self.workers.drain(..) {
            if handle.join().is_err() {
                tracing::error!("live worker thread panicked");
            }
        }
    }
}

#[cfg(test)]
mod tests;

//! Alarms of the selected camera, while motion detection is armed: polling, new
//! alarms, pictures and recordings.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{
    Alarm, AppState, ClipFile, ClipStatus, Command, Download, Effect, Generation, Picture, Request,
    STARTUP_DEADLINE, Session, Stream, TOAST_TIME, Toast, text,
};

/// Time between an answer and the next `LoadAlarms`.
pub const POLL_INTERVAL: Duration = Duration::from_secs(10);
/// A request without an answer for this long counts as lost (dropped or stuck)
/// and is repeated.
const LOST_AFTER: Duration = Duration::from_secs(60);
/// How often a picture is tried, once per poll.
const PICTURE_ATTEMPTS: u8 = 3;

/// The alarms of one camera. A new selection starts a new watch, so answers of
/// the previous one are stale (R6).
#[derive(Debug, Clone)]
pub struct AlarmWatch {
    serial: String,
    channel: u8,
    generation: Generation,
    next_poll: Instant,
    /// Time of the newest alarm seen; `None` until the first answer.
    newest: Option<String>,
    /// Newest first.
    pub alarms: Vec<Alarm>,
    /// By alarm id; `None` when the picture is not available.
    pub pictures: HashMap<String, Option<Picture>>,
    /// Failed attempts to load a picture, by alarm id.
    failures: HashMap<String, u8>,
    /// The picture request in flight, and when it counts as lost.
    loading: Option<(String, Instant)>,
    /// The first answer has not arrived yet.
    pub waiting: bool,
    /// The last poll failed.
    pub failed: bool,
}

impl AlarmWatch {
    pub(super) fn next_poll(&self) -> Instant {
        self.next_poll
    }
}

impl AppState {
    /// Keeps the watch on the selected camera and polls when it is due.
    pub(super) fn tick_alarms(&mut self, now: Instant, fx: &mut Vec<Effect>) {
        let target = match self.selected_channel() {
            Some(channel) if self.session == Session::Ready && channel.armed => {
                Some((channel.serial.clone(), channel.channel))
            }
            _ => None,
        };
        let Some((serial, channel)) = target else {
            self.watch = None;
            self.history_open = false;
            return;
        };
        if self
            .watch
            .as_ref()
            .is_none_or(|w| w.serial != serial || w.channel != channel)
        {
            let generation = self.issue();
            self.watch = Some(AlarmWatch {
                serial,
                channel,
                generation,
                next_poll: now,
                newest: None,
                alarms: Vec::new(),
                pictures: HashMap::new(),
                failures: HashMap::new(),
                loading: None,
                waiting: true,
                failed: false,
            });
        }
        if let Some(watch) = &mut self.watch
            && now >= watch.next_poll
        {
            watch.next_poll = now + LOST_AFTER;
            fx.push(Effect::Send(Request {
                generation: watch.generation,
                command: Command::LoadAlarms {
                    serial: watch.serial.clone(),
                    channel: watch.channel,
                },
            }));
        }
    }

    fn current_watch(&mut self, generation: Generation) -> Option<&mut AlarmWatch> {
        self.watch.as_mut().filter(|w| w.generation == generation)
    }

    /// The first answer is the baseline; later unseen alarms are announced,
    /// once per answer.
    pub(super) fn on_alarms(
        &mut self,
        generation: Generation,
        alarms: Vec<Alarm>,
        now: Instant,
        fx: &mut Vec<Effect>,
    ) {
        let camera = self.selected_channel().map(|c| c.label.clone());
        let Some(watch) = self.current_watch(generation) else {
            return;
        };
        watch.next_poll = now + POLL_INTERVAL;
        watch.failed = false;
        watch.waiting = false;
        let fresh = watch.newest.as_ref().and_then(|newest| {
            alarms
                .iter()
                .find(|a| a.time >= *newest && watch.alarms.iter().all(|old| old.id != a.id))
                .map(|a| a.time.clone())
        });
        let latest = alarms.iter().map(|a| a.time.as_str()).max().unwrap_or("");
        if watch.newest.as_deref().is_none_or(|newest| latest > newest) {
            watch.newest = Some(latest.to_owned());
        }
        let listed = |id: &String| alarms.iter().any(|a| a.id == *id);
        watch.failures.retain(|id, _| listed(id));
        // Forgetting a failure requests the picture again, up to a limit.
        watch.pictures.retain(|id, picture| {
            let failures = watch.failures.get(id).copied().unwrap_or(0);
            listed(id) && (picture.is_some() || failures >= PICTURE_ATTEMPTS)
        });
        watch.alarms = alarms;
        // A lost picture request must not stop the others for good.
        watch.loading.take_if(|(_, lost)| now >= *lost);
        if let Some(time) = fresh {
            let message = format!("{}: {time}", text::MOTION_DETECTED);
            fx.push(Effect::Notify {
                title: text::MOTION_DETECTED.to_owned(),
                body: match camera {
                    Some(camera) => format!("{camera}\n{time}"),
                    None => time,
                },
            });
            self.toast = Some(Toast {
                text: message,
                error: false,
                until: now + TOAST_TIME,
            });
        }
        self.next_picture(now, fx);
    }

    pub(super) fn on_alarms_failed(&mut self, generation: Generation, now: Instant) {
        if let Some(watch) = self.current_watch(generation) {
            watch.next_poll = now + POLL_INTERVAL;
            watch.failed = true;
            watch.waiting = false;
        }
    }

    pub(super) fn on_alarm_image(
        &mut self,
        generation: Generation,
        id: String,
        picture: Option<Picture>,
        now: Instant,
        fx: &mut Vec<Effect>,
    ) {
        let Some(watch) = self.current_watch(generation) else {
            return;
        };
        watch.loading.take_if(|(loading, _)| *loading == id);
        if watch.alarms.iter().any(|a| a.id == id) {
            if picture.is_none() {
                *watch.failures.entry(id.clone()).or_default() += 1;
            }
            watch.pictures.insert(id, picture);
        }
        self.next_picture(now, fx);
    }

    /// Pictures are loaded one at a time, and only while the history is shown.
    pub(super) fn next_picture(&mut self, now: Instant, fx: &mut Vec<Effect>) {
        if !self.history_open {
            return;
        }
        let Some(watch) = &mut self.watch else {
            return;
        };
        if watch.loading.is_some() {
            return;
        }
        let Some((id, url)) = watch.alarms.iter().find_map(|a| {
            let url = a.picture.as_ref()?;
            (!watch.pictures.contains_key(&a.id)).then(|| (a.id.clone(), url.clone()))
        }) else {
            return;
        };
        watch.loading = Some((id.clone(), now + LOST_AFTER));
        fx.push(Effect::Send(Request {
            generation: watch.generation,
            command: Command::LoadAlarmImage {
                serial: watch.serial.clone(),
                id,
                url,
            },
        }));
    }

    /// One download at a time, as it takes as long as the footage, and none for
    /// a recording that is already whole.
    pub fn download_enabled(&self, id: &str) -> bool {
        self.download.is_none()
            && !matches!(self.clips.get(id), Some(ClipStatus::Ready(file)) if file.complete)
    }

    /// The command carries the camera name and the alarm time: the selection
    /// and the alarm list can change before the file is saved.
    pub(super) fn download_clip(&mut self, id: String, now: Instant, fx: &mut Vec<Effect>) {
        if !self.download_enabled(&id) {
            return;
        }
        let mut alarms = self.watch.iter().flat_map(|watch| &watch.alarms);
        let (Some(alarm), Some(channel)) = (alarms.find(|a| a.id == id), self.selected_channel())
        else {
            return;
        };
        let command = Command::DownloadClip {
            serial: channel.serial.clone(),
            channel: channel.channel,
            camera: channel.label_parts().0.to_owned(),
            id: id.clone(),
            time: alarm.time.clone(),
            encrypted: channel.encrypted,
        };
        self.download = Some(Download { id, since: now });
        fx.push(Effect::Send(Request {
            generation: self.ptz_gen,
            command,
        }));
    }

    pub(super) fn on_clip(&mut self, id: String, file: Option<ClipFile>, now: Instant) {
        self.download = None;
        let error = file.is_none();
        let text = match file {
            Some(file) => {
                let result = if file.complete {
                    text::CLIP_SAVED
                } else {
                    text::CLIP_INCOMPLETE
                };
                let text = format!("{result} {}", file.path.display());
                self.clips.insert(id, ClipStatus::Ready(file));
                text
            }
            None => {
                // An incomplete file from before can still be played.
                self.clips.entry(id).or_insert(ClipStatus::Failed);
                text::DOWNLOAD_FAILED.to_owned()
            }
        };
        self.toast = Some(Toast {
            text,
            error,
            until: now + TOAST_TIME,
        });
    }

    /// Plays in place of the live view.
    pub(super) fn play_clip(&mut self, id: String, now: Instant, fx: &mut Vec<Effect>) {
        let Some(ClipStatus::Ready(file)) = self.clips.get(&id) else {
            return;
        };
        let url = file.path.to_string_lossy().into_owned();
        if self.video_error.is_some() {
            return;
        }
        self.end_stream(None, fx);
        let generation = self.issue();
        self.stream_gen = Some(generation);
        self.stream = Stream::Starting {
            deadline: now + STARTUP_DEADLINE,
        };
        self.playing_clip = Some(id);
        self.set_status(text::PLAYING_CLIP);
        fx.push(Effect::PlayerLoad { generation, url });
    }
}

//! The clip worker: saves the SD card footage of an alarm. A download takes as
//! long as the footage, so it has its own thread and client, and the file is
//! written here instead of on the UI thread.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, io};

use chrono::{NaiveDateTime, TimeDelta};
use ezvizapi::{CameraTime, Coverage, MediaKey};

use super::ClientSlot;
use crate::backend::workers::{Emitter, RequestQueue};
use crate::capture;
use crate::state::{CLIP_SECONDS, ClipFile, Command, Event, Request};

/// Cameras cut footage at key frames, up to 4 s apart, so a clip can be this
/// much shorter than requested although nothing is missing.
const KEY_FRAME_GAP: f64 = 4.0;
const TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

pub(super) struct ClipWorker {
    pub(super) slot: ClientSlot,
    pub(super) queue: Arc<RequestQueue>,
    pub(super) emitter: Emitter,
    /// Where the recordings are saved.
    pub(super) dir: PathBuf,
}

impl ClipWorker {
    pub(super) fn run(mut self) {
        while let Some(Request {
            generation,
            command,
        }) = self.queue.pop()
        {
            if self.emitter.cancel.is_cancelled() {
                continue;
            }
            let Command::DownloadClip {
                serial,
                channel,
                camera,
                id,
                time,
                encrypted,
            } = command
            else {
                tracing::error!("live clip worker got a command it does not handle");
                continue;
            };
            let file = self
                .download(&serial, channel, &camera, &time, encrypted)
                .inspect_err(|error| tracing::warn!(%error, "recording unavailable"))
                .ok();
            self.slot.persist_token();
            self.emitter.emit(generation, Event::Clip { id, file });
        }
    }

    /// Saves [`CLIP_SECONDS`] of footage from the camera time `time`.
    fn download(
        &mut self,
        serial: &str,
        channel: u8,
        camera: &str,
        time: &str,
        encrypted: bool,
    ) -> Result<ClipFile, String> {
        let (begin, end) = clip_range(time)?;
        let client = self.slot.client()?;
        // Asked for each time: the user can change the key, and a clip does not
        // tell that it was decrypted with the wrong one.
        let key = if encrypted {
            let key = client
                .get_cam_key(serial, None)
                .map_err(|error| error.to_string())?;
            Some(MediaKey::from_camera_key(&key))
        } else {
            None
        };
        let playback = client
            .prepare_playback(serial, channel, begin, end)
            .map_err(|error| error.to_string())?;
        self.slot.persist_token();
        let clip = playback
            .download(key.as_ref())
            .map_err(|error| error.to_string())?;
        let complete = is_complete(clip.coverage, clip.seconds);
        tracing::info!(
            coverage = ?clip.coverage,
            seconds = clip.seconds,
            complete,
            "recording downloaded"
        );
        let path = save(&self.dir, camera, time, &clip.data)
            .map_err(|error| format!("cannot save the recording: {error}"))?;
        Ok(ClipFile { path, complete })
    }
}

fn clip_range(time: &str) -> Result<(CameraTime, CameraTime), String> {
    let begin = NaiveDateTime::parse_from_str(time, TIME_FORMAT).map_err(|e| e.to_string())?;
    let end = begin + TimeDelta::seconds(CLIP_SECONDS.into());
    Ok((
        time.parse::<CameraTime>().map_err(str::to_owned)?,
        end.format(TIME_FORMAT)
            .to_string()
            .parse::<CameraTime>()
            .map_err(str::to_owned)?,
    ))
}

fn is_complete(coverage: Coverage, seconds: f64) -> bool {
    match coverage {
        Coverage::Full => true,
        Coverage::Gaps => seconds >= f64::from(CLIP_SECONDS) - KEY_FRAME_GAP,
        Coverage::Uncertain => false,
    }
}

fn save(dir: &Path, camera: &str, time: &str, data: &[u8]) -> io::Result<PathBuf> {
    // Windows does not allow colons in file names.
    let path = capture::reserve(dir, camera, &time.replace(':', "."), "mpg")?;
    if let Err(error) = fs::write(&path, data) {
        // Best effort: half a file is of no use.
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_range_crosses_midnight() {
        let (begin, end) = clip_range("2026-12-31 23:59:50").unwrap();
        assert_eq!(begin.to_string(), "2026-12-31T23:59:50");
        assert_eq!(end.to_string(), "2027-01-01T00:00:20");
        assert!(clip_range("soon").is_err());
    }

    #[test]
    fn a_clip_cut_at_a_key_frame_is_complete_but_a_short_or_damaged_one_is_not() {
        assert!(is_complete(Coverage::Full, 32.0));
        // What a real camera with a key frame every 4 s sends for 30 s.
        assert!(is_complete(Coverage::Gaps, 28.0));
        assert!(!is_complete(Coverage::Gaps, 12.0));
        assert!(!is_complete(Coverage::Uncertain, 30.0));
    }

    #[test]
    fn a_clip_is_saved_under_the_camera_name_and_alarm_time() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("new");
        let path = save(&target, "Garasi", "2026-01-01 08:02:00", b"video").unwrap();
        assert_eq!(path, target.join("Garasi 2026-01-01 08.02.00.mpg"));
        assert_eq!(fs::read(path).unwrap(), b"video");
    }
}

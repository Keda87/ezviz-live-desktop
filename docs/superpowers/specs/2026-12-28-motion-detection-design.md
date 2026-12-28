# Motion alarms and their recordings

Status: implemented.

This replaces the "MQTT/alarms" non-goal of `2026-12-26-ezviz-desktop-rust-design.md` for cloud polling. MQTT push stays out of scope.

## Goal

For a camera: show new alarms while motion detection is armed, list the recent ones with their pictures, raise a desktop notification, and play the footage of an alarm from the camera's SD card.

The camera does the detection. The app only reads the result, by polling through `ezvizapi` 0.2.2.

## Decisions (change in review)

| Topic | Choice | Alternative |
|---|---|---|
| Which cameras are polled | the selected one | all cameras: N requests per interval |
| Poll interval | 10 s | |
| History | latest 20 from the cloud, nothing stored locally | local cache |
| Notification | `notify-rust`, plus an in-app toast and `RequestUserAttention` | in-app only, no new dependency |
| Recording | 30 s from the alarm time, downloaded on request, one at a time | download every recording |
| Sound | none (`audio=no`) | `ao=null` would add the sound to recordings of the live view, where the stream server leaves it encrypted |

## Observed on a real account

- `alarms[]` has `alarmId`, `alarmStartTimeStr`, `sampleName`, `picUrl`, `channelNo`.
- The armed state is `STATUS.<serial>.globalStatus` in the pagelist.
- Pictures are `hikencodepicture` encrypted with the camera key, behind one HTTPS redirect.
- A download takes as long as the footage. For 30 s the camera sends 28 or 32 s, because it cuts at key frames 4 s apart; `ezvizapi` reports the short ones as `Coverage::Gaps`.
- Opening PulseAudio under WSL can hang the mpv core, and with it the window.

## Data flow

- `state.rs` owns the timer. `next_deadline` includes the next poll, and `Tick` sends `LoadAlarms`. At most one `LoadAlarms` is in flight.
- Commands: `LoadAlarms`, `LoadAlarmImage`, `DownloadClip`. Events: `Alarms`, `AlarmsFailed`, `AlarmImage`, `Clip`.
- Effects: `Notify`, `PlayerSeek`.
- Each carries a `Generation` (R6). Selecting another camera starts a new one.
- The first response after a selection is the baseline: no notification. Later unseen `alarmId`s notify, one notification per response.
- `LiveBackend` has a worker for alarms and one for recordings, each with its own `ClientSlot` and bounded queue (R1, R3). A slow picture never delays a PTZ STOP, and a download never delays a poll. They add two clients that can collide on token refresh (see the `ClientSlot` limitation).

## Pictures

- Download over HTTPS only, with a size limit of 5 MB and a timeout, without session headers.
- If the data starts with `hikencodepicture`: AES-128-CBC with the camera key from `get_cam_key`, checked against the hash in the header (same scheme as pyEzvizApi `image_crypto.py`). The `mutichhikpic` multi-image envelope was not observed and is not supported.
- The header names the key a picture needs. Keys are cached by that name, so pictures open after the user changed the verification code, and so do older ones whose key was seen before.
- `get_cam_key` can require an MFA code (`Error::MfaRequired`). The row then shows a placeholder.
- A picture that fails is tried three times, once per poll.
- The key stays in the backend inside `Secret` (R7). Picture URLs are not logged.
- Only the pictures of the 20 listed alarms are held in memory.
- `ureq`, `aes` and `md-5` are already in `Cargo.lock`.

## Recordings

- `DownloadClip` carries the camera name and the alarm time, so the file is named after its own alarm even when the camera is switched meanwhile.
- The worker writes the file to the captures directory, not the UI thread. It asks for the camera key each time: a clip does not tell that it was decrypted with the wrong one.
- A clip is complete when at most one key frame interval is missing. An incomplete one can be played and downloaded again, for example when the camera was still recording.
- The player treats a clip as a stream with its own `Generation`. When it cannot be opened (moved, deleted), the download is offered again.
- mpv reports the position by itself. Asking the core from the render thread can deadlock it.

## UI

- Armed camera: the sidebar has the tabs "Kamera" and "Riwayat" (picture, time, state of the recording). Disarmed: camera list only, no polling.
- A click on an alarm opens its picture with "Unduh" and "Putar". The progress bar follows the time, as the cloud reports no progress.
- The app does not arm or disarm; the armed state is read with the camera list.
- Failures show a short status text.

## Risks

- WSL has no notification service by default, so desktop notifications may not appear there. The toast still does.
- A minimized window may run `logic` less often, which delays polling. Test on the real desktop; if so, move the timer into the alarm worker.
- Notification delay is the camera upload time plus up to 10 s.

## Tests

- Reducer: poll timing, baseline, deduplication, stale generation, one request in flight.
- Live backend: fake server in `src/backend/live/tests.rs` for the calls.
- Decryption: fixture encrypted in the test; wrong key and truncated data are errors.
- `MockBackend` scripts alarms so `--mock` shows the whole feature.
- UI: `egui_kittest` with the Indonesian labels.

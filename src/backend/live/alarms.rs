//! The alarm worker: polls alarms and fetches their pictures, on its own
//! client so a slow download never delays PTZ.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aes::Aes128;
use aes::cipher::{Array, BlockCipherDecrypt, KeyInit};
use ezvizapi::Error;
use md5::{Digest, Md5};
use serde_json::Value;

use super::ClientSlot;
use crate::backend::workers::{Emitter, RequestQueue};
use crate::state::{Alarm, Command, Event, Picture, Request, Secret};

const ALARM_LIMIT: u32 = 20;
const PICTURE_LIMIT: u64 = 5 * 1024 * 1024;
const PICTURE_TIMEOUT: Duration = Duration::from_secs(15);
const THUMBNAIL: (u32, u32) = (320, 180);
/// Marks an encrypted picture, followed by the [`key_id`] of its key.
const ENCRYPTED: &[u8] = b"hikencodepicture";
const KEY_ID_LENGTH: usize = 32;
const IV: [u8; 16] = *b"01234567\0\0\0\0\0\0\0\0";
/// Pause before the cloud is asked again for a key it did not have.
const KEY_RETRY: Duration = Duration::from_secs(15);

pub(super) struct AlarmWorker {
    slot: ClientSlot,
    queue: Arc<RequestQueue>,
    emitter: Emitter,
    agent: ureq::Agent,
    /// Camera keys by [`key_id`]. The user can change the key of a camera, and
    /// pictures from before keep the old one.
    keys: HashMap<Vec<u8>, Secret>,
    /// Keys the cloud did not have: why, and when it was asked.
    missing_keys: HashMap<Vec<u8>, (&'static str, Instant)>,
}

impl AlarmWorker {
    pub(super) fn new(
        slot: ClientSlot,
        queue: Arc<RequestQueue>,
        emitter: Emitter,
        https_only: bool,
    ) -> Self {
        let agent = ureq::Agent::config_builder()
            .https_only(https_only)
            .timeout_global(Some(PICTURE_TIMEOUT))
            .build()
            .into();
        Self {
            slot,
            queue,
            emitter,
            agent,
            keys: HashMap::new(),
            missing_keys: HashMap::new(),
        }
    }

    pub(super) fn run(mut self) {
        while let Some(Request {
            generation,
            command,
        }) = self.queue.pop()
        {
            if self.emitter.cancel.is_cancelled() {
                continue;
            }
            let event = match command {
                Command::LoadAlarms { serial, channel } => {
                    let result = self.slot.client().and_then(|client| {
                        client
                            .get_alarm_info(&serial, ALARM_LIMIT)
                            .map_err(|error| error.to_string())
                    });
                    match result {
                        Ok(info) => Event::Alarms(parse_alarms(&info, channel)),
                        Err(message) => Event::AlarmsFailed(message),
                    }
                }
                Command::LoadAlarmImage { serial, id, url } => {
                    let picture = self
                        .picture(&serial, &url)
                        .inspect_err(|error| tracing::warn!(%error, "alarm picture unavailable"))
                        .ok();
                    Event::AlarmImage { id, picture }
                }
                _ => {
                    tracing::error!("live alarm worker got a command it does not handle");
                    continue;
                }
            };
            self.slot.persist_token();
            self.emitter.emit(generation, event);
        }
    }

    /// Errors never carry the URL: it is a signed link (R7).
    fn picture(&mut self, serial: &str, url: &Secret) -> Result<Picture, String> {
        let data = self
            .agent
            .get(url.expose())
            .call()
            .and_then(|mut response| {
                response
                    .body_mut()
                    .with_config()
                    .limit(PICTURE_LIMIT)
                    .read_to_vec()
            })
            .map_err(|error| match error {
                ureq::Error::StatusCode(code) => format!("download failed: HTTP {code}"),
                ureq::Error::Timeout(_) => "download timed out".to_owned(),
                _ => "download failed".to_owned(),
            })?;
        let data = match encrypted_parts(&data) {
            Some((key_id, body)) => decrypt(body, self.key(serial, key_id)?.expose())?,
            None => data,
        };
        let image = image::load_from_memory(&data)
            .map_err(|error| error.to_string())?
            .thumbnail(THUMBNAIL.0, THUMBNAIL.1)
            .into_rgba8();
        Ok(Picture {
            width: image.width() as usize,
            height: image.height() as usize,
            rgba: image.into_raw().into(),
            file: data.into(),
        })
    }

    /// The key with this [`key_id`]. The cloud only has the current key of the
    /// camera, so an earlier one is known only when it was seen before.
    fn key(&mut self, serial: &str, wanted: &[u8]) -> Result<Secret, String> {
        if let Some(key) = self.keys.get(wanted) {
            return Ok(key.clone());
        }
        if let Some((reason, asked)) = self.missing_keys.get(wanted)
            && asked.elapsed() < KEY_RETRY
        {
            return Err((*reason).to_owned());
        }
        let reason = match self.slot.client()?.get_cam_key(serial, None) {
            Ok(key) => {
                let id = key_id(&key);
                let key = Secret::new(key);
                self.keys.insert(id.clone(), key.clone());
                if id == wanted {
                    return Ok(key);
                }
                "the picture needs another camera key than the current one"
            }
            Err(Error::MfaRequired) => "the camera key needs an SMS code",
            Err(error) => return Err(error.to_string()),
        };
        self.missing_keys
            .insert(wanted.to_vec(), (reason, Instant::now()));
        Err(reason.to_owned())
    }
}

/// Newest first; alarms of other channels and without id or time are skipped.
fn parse_alarms(info: &Value, channel: u8) -> Vec<Alarm> {
    let text = |alarm: &Value, key: &str| {
        alarm
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let mut alarms: Vec<Alarm> = info
        .get("alarms")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|a| {
            a.get("channelNo")
                .and_then(Value::as_u64)
                .is_none_or(|n| n == u64::from(channel))
        })
        .filter_map(|a| {
            Some(Alarm {
                id: text(a, "alarmId")?,
                time: text(a, "alarmStartTimeStr")?,
                picture: text(a, "picUrl").map(Secret::new),
            })
        })
        .collect();
    alarms.sort_by(|a, b| b.time.cmp(&a.time));
    alarms
}

/// Tells which key a picture needs without giving it away: `md5(md5(key))`,
/// each in hex.
fn key_id(key: &str) -> Vec<u8> {
    hex_md5(hex_md5(key.as_bytes()).as_bytes()).into_bytes()
}

fn hex_md5(data: &[u8]) -> String {
    Md5::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Key id and body of an encrypted picture, `None` for a plain one.
fn encrypted_parts(data: &[u8]) -> Option<(&[u8], &[u8])> {
    data.strip_prefix(ENCRYPTED)?
        .split_at_checked(KEY_ID_LENGTH)
}

/// AES-128-CBC with the camera key, zero padded to 16 bytes, and PKCS#7.
fn decrypt(body: &[u8], key: &str) -> Result<Vec<u8>, String> {
    let mut block_key = [0u8; 16];
    let used = key.len().min(16);
    block_key[..used].copy_from_slice(&key.as_bytes()[..used]);
    let cipher = Aes128::new(&Array::from(block_key));

    let (blocks, rest) = body.as_chunks::<16>();
    if blocks.is_empty() || !rest.is_empty() {
        return Err("encrypted picture is truncated".into());
    }
    let mut plain = Vec::with_capacity(body.len());
    let mut previous = IV;
    for &block in blocks {
        let mut out = Array::from(block);
        cipher.decrypt_block(&mut out);
        plain.extend(out.iter().zip(previous).map(|(a, b)| a ^ b));
        previous = block;
    }
    let padding = plain.last().copied().map_or(0, usize::from);
    if !(1..=16).contains(&padding)
        || !plain[plain.len() - padding..]
            .iter()
            .all(|&b| usize::from(b) == padding)
    {
        return Err("encrypted picture has bad padding".into());
    }
    plain.truncate(plain.len() - padding);
    Ok(plain)
}

#[cfg(test)]
pub(super) mod tests {
    use aes::cipher::BlockCipherEncrypt;
    use serde_json::json;

    use super::*;

    /// A picture file as an encrypted camera uploads it.
    pub(in crate::backend::live) fn encrypt(plain: &[u8], key: &str) -> Vec<u8> {
        let mut block_key = [0u8; 16];
        block_key[..key.len()].copy_from_slice(key.as_bytes());
        let cipher = Aes128::new(&Array::from(block_key));
        let mut data = [ENCRYPTED, &key_id(key)].concat();
        let padding = 16 - plain.len() % 16;
        let mut padded = plain.to_vec();
        padded.resize(plain.len() + padding, padding as u8);
        let mut previous = IV;
        for chunk in padded.as_chunks::<16>().0 {
            let mut block = Array::from(std::array::from_fn(|i| chunk[i] ^ previous[i]));
            cipher.encrypt_block(&mut block);
            previous = block.into();
            data.extend(previous);
        }
        data
    }

    #[test]
    fn encrypted_pictures_name_their_key_and_decrypt_in_whole_blocks() {
        for plain in [&b"short"[..], &[7; 16], &[9; 100]] {
            let data = encrypt(plain, "ABCDEF");
            let (id, body) = encrypted_parts(&data).unwrap();
            assert_eq!(id, key_id("ABCDEF"));
            assert_ne!(id, key_id("WRONG"));
            assert_eq!(decrypt(body, "ABCDEF").unwrap(), plain);
            assert!(decrypt(&body[..body.len() - 1], "ABCDEF").is_err());
            assert!(decrypt(&[], "ABCDEF").is_err());
        }
        assert!(encrypted_parts(b"\xff\xd8 a plain picture").is_none());
        assert!(encrypted_parts(&encrypt(b"x", "ABCDEF")[..20]).is_none());
    }

    #[test]
    fn alarms_are_newest_first_and_limited_to_the_channel() {
        let alarm = |id: &str, time: &str, channel: u8| {
            json!({"alarmId": id, "alarmStartTimeStr": time, "channelNo": channel,
                   "sampleName": "Motion", "picUrl": ""})
        };
        let info = json!({"alarms": [
            alarm("a", "2026-01-01 08:00:00", 1),
            alarm("other", "2026-01-01 10:00:00", 2),
            alarm("b", "2026-01-01 09:00:00", 1),
            {"alarmId": "no-time"},
        ]});
        let alarms = parse_alarms(&info, 1);
        let ids: Vec<&str> = alarms.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["b", "a"]);
        assert_eq!(alarms[0].picture, None);
    }
}

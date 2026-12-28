//! Port of `parse_channels` from the Python app: pagelist JSON to channels,
//! plus the row text and tooltip the camera list shows.
#![forbid(unsafe_code)]

use std::collections::HashMap;

use serde_json::Value;

use crate::state::Channel;

/// Suffix appended to the label of an offline camera.
pub const OFFLINE_SUFFIX: &str = " — offline";
pub const TOOLTIP_ENCRYPTED: &str = "terenkripsi";
pub const TOOLTIP_PLAIN: &str = "tanpa enkripsi";

/// Text of a camera row: the label, plus ` — offline` when offline.
pub fn row_text(channel: &Channel) -> String {
    if channel.online {
        channel.label.clone()
    } else {
        format!("{}{OFFLINE_SUFFIX}", channel.label)
    }
}

/// Tooltip of a camera row.
pub fn row_tooltip(channel: &Channel) -> &'static str {
    if channel.encrypted {
        TOOLTIP_ENCRYPTED
    } else {
        TOOLTIP_PLAIN
    }
}

/// Python truthiness for the JSON strings the pagelist uses: `None` and `""`
/// are falsy.
fn non_empty(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// `int(res.get("localIndex") or 1)`, accepting numbers and numeric strings.
/// A missing, zero, negative, non-numeric or out-of-range index becomes 1.
fn channel_number(value: Option<&Value>) -> u8 {
    let parsed = match value {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    parsed
        .and_then(|n| u8::try_from(n).ok())
        .filter(|&n| n > 0)
        .unwrap_or(1)
}

/// `str(status[serial]["isEncrypt"]) == "1"`.
fn is_encrypted(status: &Value, serial: &str) -> bool {
    match status.get(serial).and_then(|s| s.get("isEncrypt")) {
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::String(s)) => s == "1",
        _ => false,
    }
}

/// Keeps only resources that have a VTM entry, in pagelist order.
pub fn parse_channels(page: &Value) -> Vec<Channel> {
    let empty = Value::Null;
    let vtms = page.get("VTM").unwrap_or(&empty);
    let status = page.get("STATUS").unwrap_or(&empty);
    let devices: HashMap<&str, &Value> = page
        .get("deviceInfos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|device| Some((non_empty(device.get("deviceSerial"))?, device)))
        .collect();

    let mut channels = Vec::new();
    for resource in page
        .get("resourceInfos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(resource_id) = resource.get("resourceId").and_then(Value::as_str) else {
            continue;
        };
        if vtms.get(resource_id).is_none() {
            continue;
        }
        let Some(serial) = non_empty(resource.get("deviceSerial")) else {
            continue;
        };
        let channel = channel_number(resource.get("localIndex"));
        let device = devices.get(serial).copied().unwrap_or(&empty);
        let name = non_empty(device.get("name"))
            .or_else(|| non_empty(resource.get("resourceName")))
            .unwrap_or(serial);
        channels.push(Channel {
            serial: serial.to_owned(),
            channel,
            label: format!("{name}  ({serial} ch{channel})"),
            online: device.get("status").and_then(Value::as_i64) == Some(1),
            encrypted: is_encrypted(status, serial),
            armed: status
                .get(serial)
                .and_then(|s| s.get("globalStatus"))
                .and_then(Value::as_i64)
                == Some(1),
        });
    }
    channels
}

#[cfg(test)]
mod tests;

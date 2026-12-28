use super::*;
use serde_json::json;

/// Serials are invented: AA1111111 (online, encrypted), BB2222222 (online),
/// CC3333333 (offline), DD4444444 (no VTM entry).
fn page() -> Value {
    json!({
        "VTM": { "res-a": {"domain": "vtm.example"}, "res-b": {}, "res-c": {} },
        "STATUS": {
            "AA1111111": { "isEncrypt": 1 },
            "BB2222222": { "isEncrypt": 0 },
            "CC3333333": { "isEncrypt": "1" }
        },
        "deviceInfos": [
            { "deviceSerial": "AA1111111", "name": "Garasi", "status": 1 },
            { "deviceSerial": "BB2222222", "name": "Teras", "status": 1 },
            { "deviceSerial": "CC3333333", "name": "Halaman", "status": 2 },
            { "deviceSerial": "DD4444444", "name": "Gudang", "status": 1 }
        ],
        "resourceInfos": [
            { "resourceId": "res-a", "deviceSerial": "AA1111111", "localIndex": 1, "resourceName": "ignored" },
            { "resourceId": "res-b", "deviceSerial": "BB2222222", "localIndex": "2" },
            { "resourceId": "res-c", "deviceSerial": "CC3333333", "localIndex": 1 },
            { "resourceId": "res-d", "deviceSerial": "DD4444444", "localIndex": 1 }
        ]
    })
}

#[test]
fn keeps_only_resources_with_a_vtm_entry_in_page_order() {
    let channels = parse_channels(&page());
    let serials: Vec<&str> = channels.iter().map(|c| c.serial.as_str()).collect();
    assert_eq!(serials, ["AA1111111", "BB2222222", "CC3333333"]);
}

#[test]
fn builds_the_label_channel_online_and_encrypted_fields() {
    let channels = parse_channels(&page());
    assert_eq!(
        channels[0],
        Channel {
            serial: "AA1111111".into(),
            channel: 1,
            label: "Garasi  (AA1111111 ch1)".into(),
            online: true,
            encrypted: true,
            armed: false,
        }
    );
    // Numeric string index, plain device.
    assert_eq!(channels[1].channel, 2);
    assert_eq!(channels[1].label, "Teras  (BB2222222 ch2)");
    assert!(!channels[1].encrypted);
    // Status other than 1 is offline; the string "1" counts as encrypted.
    assert!(!channels[2].online);
    assert!(channels[2].encrypted);
}

#[test]
fn name_falls_back_to_resource_name_then_serial() {
    let page = json!({
        "VTM": { "r1": {}, "r2": {}, "r3": {} },
        "deviceInfos": [
            { "deviceSerial": "AA1111111", "name": "", "status": 1 }
        ],
        "resourceInfos": [
            { "resourceId": "r1", "deviceSerial": "AA1111111", "resourceName": "Dari resource" },
            { "resourceId": "r2", "deviceSerial": "BB2222222" },
            { "resourceId": "r3", "deviceSerial": "CC3333333", "resourceName": "Tanpa device" }
        ]
    });
    let channels = parse_channels(&page);
    assert_eq!(channels[0].label, "Dari resource  (AA1111111 ch1)");
    assert_eq!(channels[1].label, "BB2222222  (BB2222222 ch1)");
    assert_eq!(channels[2].label, "Tanpa device  (CC3333333 ch1)");
    // No deviceInfos entry means offline; no STATUS entry means not encrypted.
    assert!(channels[0].online);
    assert!(!channels[1].online && !channels[2].online);
    assert!(channels.iter().all(|c| !c.encrypted));
}

#[test]
fn local_index_defaults_to_one() {
    for index in [
        json!(null),
        json!(0),
        json!(""),
        json!("abc"),
        json!(-3),
        json!(300),
    ] {
        let page = json!({
            "VTM": { "r": {} },
            "resourceInfos": [{ "resourceId": "r", "deviceSerial": "AA1111111", "localIndex": index }]
        });
        assert_eq!(parse_channels(&page)[0].channel, 1, "index {index}");
    }
}

#[test]
fn resources_without_serial_or_resource_id_are_skipped() {
    let page = json!({
        "VTM": { "r1": {}, "r2": {} },
        "resourceInfos": [
            { "resourceId": "r1", "deviceSerial": "" },
            { "resourceId": "r2" },
            { "deviceSerial": "AA1111111" },
            { "resourceId": 7, "deviceSerial": "AA1111111" }
        ]
    });
    assert!(parse_channels(&page).is_empty());
}

#[test]
fn missing_or_null_sections_yield_an_empty_list() {
    assert!(parse_channels(&json!({})).is_empty());
    assert!(parse_channels(&json!(null)).is_empty());
    assert!(
        parse_channels(&json!({ "VTM": null, "resourceInfos": null, "deviceInfos": null }))
            .is_empty()
    );
    // VTM present but empty: nothing has a VTM entry.
    let page =
        json!({ "VTM": {}, "resourceInfos": [{ "resourceId": "r", "deviceSerial": "AA1111111" }] });
    assert!(parse_channels(&page).is_empty());
}

fn camera(online: bool, encrypted: bool) -> Channel {
    Channel {
        serial: "AA1111111".into(),
        channel: 1,
        label: "Garasi  (AA1111111 ch1)".into(),
        online,
        encrypted,
        armed: false,
    }
}

#[test]
fn row_text_adds_the_offline_suffix_only_when_offline() {
    assert_eq!(row_text(&camera(true, false)), "Garasi  (AA1111111 ch1)");
    assert_eq!(
        row_text(&camera(false, false)),
        "Garasi  (AA1111111 ch1) — offline"
    );
}

#[test]
fn row_tooltip_reports_encryption() {
    assert_eq!(row_tooltip(&camera(true, true)), "terenkripsi");
    assert_eq!(row_tooltip(&camera(true, false)), "tanpa enkripsi");
}

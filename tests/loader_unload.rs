//! A rejected library must stay mapped. This test inspects `/proc/self/maps`,
//! so it lives alone in its own binary: another test loading libmpv in the same
//! process would map the probe libraries behind its back.
#![cfg(target_os = "linux")]

use std::path::Path;

use ezviz_live::player::loader::load_from;

fn mapped(name: &str) -> bool {
    std::fs::read_to_string("/proc/self/maps")
        .map(|maps| maps.lines().any(|line| line.contains(name)))
        .unwrap_or(false)
}

#[test]
fn a_rejected_library_is_never_unloaded() {
    // A system library nothing else in this process has loaded. It is not
    // opened beforehand, so a mapping afterwards can only come from the loader.
    let Some(name) = ["libz.so.1", "libresolv.so.2", "libanl.so.1", "libutil.so.1"]
        .into_iter()
        .find(|name| !mapped(name))
    else {
        eprintln!("SKIPPED a_rejected_library_is_never_unloaded: no probe library");
        return;
    };
    let reason = load_from(Path::new(name)).unwrap_err();
    if !reason.contains("mpv_client_api_version") {
        eprintln!("SKIPPED a_rejected_library_is_never_unloaded: {name}: {reason}");
        return;
    }
    assert!(mapped(name), "{name} was dlclosed after a failed load");
}

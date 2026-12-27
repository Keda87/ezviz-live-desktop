//! Embeds the icon and version information in the Windows executable.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/windows/ezviz-live.ico");
    // The target, not the host: this must also work when cross-compiling.
    if std::env::var_os("CARGO_CFG_TARGET_OS").is_some_and(|os| os == "windows") {
        winresource::WindowsResource::new()
            .set_icon("packaging/windows/ezviz-live.ico")
            .set("ProductName", "EZVIZ Live")
            .set("FileDescription", "EZVIZ Live")
            .compile()
            .expect("cannot embed the Windows resources");
    }
}

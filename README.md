<p align="center">
  <img src="packaging/linux/ezviz-live.svg" alt="Ezviz Live logo" width="128">
</p>

# Ezviz Live

Unofficial desktop live viewer for EZVIZ cameras, for Windows, macOS and Linux.

![Ezviz Live showing a camera feed, with private details blurred](assets/screenshot.png)

## Features

- Log in with your EZVIZ account, including the MFA code step.
- Camera list with offline and encrypted markers.
- Live H.264 and H.265 video that reconnects when the connection drops.
- Virtual joystick to pan and tilt the camera (PTZ).
- Motion alarms: when motion detection is on for the selected camera (set in
  the EZVIZ phone app), a **Riwayat** tab lists the latest 20 alarms with
  pictures (click one to enlarge it, then **Unduh** and **Putar** to
  download and play 30 seconds from the camera's SD card, with a slider to rewind and
  skip forward) and new motion raises a notification. The camera is checked every
  10 seconds while the app is open.
- Screenshots (PNG) and recordings (MKV, original quality, no sound), saved in
  your Downloads folder.

There is no audio yet, and cameras that need a separate verification code are
not supported. The interface is in Indonesian.

Written in Rust with:

- [egui](https://github.com/emilk/egui) for the interface
- [libmpv](https://mpv.io) for video playback
- [ezvizapi](https://crates.io/crates/ezvizapi) for the EZVIZ cloud

## Download

Get the latest version from the
[**Releases page**](https://github.com/Keda87/ezviz-live-desktop/releases/latest).

| System | File | Notes |
|---|---|---|
| Windows 10 or newer, 64-bit | `.exe` | Not signed. If SmartScreen warns, choose **More info > Run anyway**. |
| macOS, **Apple Silicon (ARM) only** | `.dmg` | Intel Macs are not supported. Not notarized: allow the first launch in **System Settings > Privacy & Security > Open Anyway**. |
| Debian 12, Ubuntu 24.04 or newer | `.deb` | `sudo apt install ./ezviz-live_*.deb` |
| Fedora | `.rpm` | `sudo dnf install ./ezviz-live-*.rpm` |

## Build from source

You need a recent stable [Rust](https://rustup.rs), a C compiler and CMake.
Video also needs libmpv 2.x (mpv 0.35 or newer) at runtime:

```sh
sudo apt install libmpv2          # Debian/Ubuntu
sudo dnf install mpv-libs         # Fedora (RPM Fusion)
brew install mpv                  # macOS
```

On Windows, put `libmpv-2.dll` next to `ezviz-live.exe`.

Then run the app:

```sh
git clone https://github.com/Keda87/ezviz-live-desktop.git
cd ezviz-live-desktop
cargo run --release
```

To try it without an account, use `cargo run --release -- --mock`.

To build a package, run the command on the system it is for:

| Package | Command | Needs |
|---|---|---|
| Windows installer | `powershell -ExecutionPolicy Bypass -File packaging\windows\build-installer.ps1` | MSVC build tools, 7-Zip, Inno Setup 6 |
| macOS `.dmg` | `packaging/macos/build-dmg.sh` | Apple Silicon Mac, Homebrew |
| `.deb` | `cargo deb` | `cargo install cargo-deb` |
| `.rpm` | `cargo build --release && cargo generate-rpm` | `cargo install cargo-generate-rpm` |

The bundled Roboto font is licensed under the
[SIL Open Font License 1.1](assets/fonts/OFL.txt).

## Disclaimer

This is an **unofficial** app. It is not made, endorsed or supported by EZVIZ
or Hikvision, and "EZVIZ" is a trademark of its owner. The app relies on the
EZVIZ cloud service, so a change on their side can break it at any time. Use it
at your own risk.

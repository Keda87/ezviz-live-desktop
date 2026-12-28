<p align="center">
  <img src="packaging/linux/ezviz-live.svg" alt="Ezviz Live logo" width="128">
</p>

# Ezviz Live

Unofficial desktop live viewer for EZVIZ cameras, for Windows, macOS and Linux.

![Ezviz Live showing a camera feed, with private details blurred](assets/screenshot.png)

## Features

- Log in with your EZVIZ account, including the MFA code step.
- Camera list that shows which cameras are offline.
- Live H.264 and H.265 video, also from encrypted cameras. It reconnects when the
  connection drops, and starts again by itself when the picture stays frozen for a
  minute.
- Virtual joystick to pan and tilt the camera (PTZ), with adjustable speed.
- Motion history: the **Riwayat** tab lists the latest 20 alarms of the selected
  camera, grouped by day. Click one to enlarge its picture.
- Playback of alarms: **Unduh** downloads 30 seconds of video from the camera's
  SD card to your Downloads folder, and **Putar** plays it, with a slider to
  rewind and skip forward.
- Notifications for new motion on the selected camera, which is checked every 10
  seconds while the app is open. On Windows, clicking one opens the **Riwayat** tab.
- Screenshots (PNG) and recordings (MKV, original quality, no sound), saved in
  your Downloads folder.

The motion features need motion detection to be on for that camera; set it in the
EZVIZ phone app, then restart Ezviz Live.

The app plays no sound yet, though downloaded SD card videos do contain it.
Cameras that need a separate verification code are not supported. The interface is
in Indonesian.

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

### Log file

Include it when you report a problem:

| System | Location |
|---|---|
| Windows | `%APPDATA%\ezviz-live\data\logs\ezviz-live.log` |
| macOS | `~/Library/Application Support/ezviz-live/logs/ezviz-live.log` |
| Linux | `~/.local/share/ezviz-live/logs/ezviz-live.log` |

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

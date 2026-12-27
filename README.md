# EZVIZ Live

Desktop live viewer for EZVIZ cameras, written in Rust. It talks to the EZVIZ
cloud (VTM/VTDU) through the [`ezvizapi`](https://crates.io/crates/ezvizapi)
crate, so no local camera password and no Open Platform key are needed. Video
is decoded and shown by libmpv inside an [egui](https://github.com/emilk/egui)
window; there is no Python, no ffmpeg and no subprocess at runtime.

![EZVIZ Live showing a camera feed, with private details blurred](assets/screenshot.png)

## Features

- Login with email and password, including the MFA code step.
- Camera list from your account, with offline and encrypted markers.
- Live view for H.264 and H.265 cameras, encrypted or not. A dropped camera
  connection is retried for about 30 seconds before the stream stops.
- Virtual analog joystick for PTZ: the knob direction moves the camera (8
  directions), its distance sets the speed, releasing it stops.
- Video-first layout: the sidebar can be hidden and the floating controls fade
  while you watch.
- The token is stored per user with owner-only permissions.

Limitations: no audio yet, and cameras whose encryption key needs a separate
verification code are not supported in the app. The UI text is Indonesian.

## Requirements

- A recent stable Rust toolchain (edition 2024).
- libmpv 2.x at runtime (mpv 0.35 or newer), loaded dynamically. You do not need
  the development headers to build.
- OpenGL. The video is drawn through libmpv's OpenGL render API.

Install libmpv, for example:

```sh
sudo apt install libmpv2          # Debian/Ubuntu
sudo dnf install mpv-libs         # Fedora (RPM Fusion)
brew install mpv                  # macOS
```

The Windows installer and the macOS app bundle libmpv. For a Windows build of
your own, put `libmpv-2.dll` next to `ezviz-live.exe`.

If libmpv is missing the app still starts: login, camera list and PTZ work,
and Start is disabled with a message.

## Build and run

```sh
cargo run --release
```

Options:

| Flag | Meaning |
|---|---|
| `--mock` | Use a scripted fake backend and a test-pattern video instead of the cloud |
| `--portable` | Keep all data in `ezviz-live-data/` next to the executable |
| `--token-file PATH` | Read and write the token at `PATH` |
| `--screenshot PATH` | Render a few frames, save a PNG and exit |

Environment variables:

- `EZVIZ_LIBMPV`: absolute path of the libmpv to load (tried first).
- `EZVIZ_LOG`: log filter, for example `EZVIZ_LOG=debug` (default `info`).
- `EZVIZ_WAYLAND=1`: under WSL the app uses X11 (XWayland) by default to avoid a
  WSLg compositor crash; this keeps native Wayland.

Without `--portable`, the token and logs live in the per-user data directory
(`~/.local/share/ezviz-live` on Linux, `%APPDATA%\ezviz-live\data` on Windows).
Tokens, passwords and keys are never written to the log.

## Usage

1. Start the app and log in. Enter the MFA code if EZVIZ asks for one.
2. Pick a camera and press **Start** (or double-click it). **Stop** ends the
   stream.
3. Drag the joystick to move the camera and release it to stop. **Kecepatan
   maks** limits the speed at the rim.
4. **Login ulang** switches to another account.

## Fedora package

```sh
cargo install cargo-generate-rpm   # once
cargo build --release
cargo generate-rpm
sudo dnf install ./target/generate-rpm/ezviz-live-*.rpm
```

The package installs `ezviz-live`, a menu entry and an icon, and pulls in
libmpv. It targets the Fedora release it was built on or newer.

## Debian/Ubuntu package

```sh
cargo install cargo-deb            # once
cargo deb
sudo apt install ./target/debian/ezviz-live_*.deb
```

It needs `libmpv2`, so Debian 12 or Ubuntu 24.04 and newer.

## macOS app (Apple Silicon)

On the Mac, with Rust and [Homebrew](https://brew.sh) installed:

```sh
packaging/macos/build-dmg.sh
```

It builds `target/macos/EZVIZ-Live-<version>-arm64.dmg` with libmpv bundled.
The app is signed ad hoc and not notarized, so macOS blocks the first launch:
allow it in **System Settings > Privacy & Security > Open Anyway**. This script
has not been verified on a Mac yet.

## Windows installer (64-bit, Windows 10 or newer)

On Windows, with [Rust](https://rustup.rs) and its MSVC build tools,
[7-Zip](https://7-zip.org) and [Inno Setup 6](https://jrsoftware.org/isinfo.php)
installed:

```powershell
powershell -ExecutionPolicy Bypass -File packaging\windows\build-installer.ps1
```

It builds `target\windows\EZVIZ-Live-<version>-x64-setup.exe` with libmpv
bundled; the script downloads the newest LGPL build. The installer needs no
administrator rights. It is not signed, so SmartScreen warns at the first
launch: choose **More info > Run anyway**. Uninstalling keeps the token and logs.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests that need libmpv skip themselves when it is not installed. Design notes
and the spike findings are in `docs/superpowers/`.

### CI and releases

`.github/workflows/build.yml` runs the checks and builds the `.rpm`, `.deb`,
`.dmg` and Windows installer for every push to `main` and every pull request;
the packages are attached to the run as artifacts. To publish a GitHub release, set `version` in
`Cargo.toml`, commit it with `Cargo.lock`, then push the matching tag:

```sh
git tag v0.1.0
git push origin v0.1.0
```

The bundled Roboto font is licensed under the SIL Open Font License 1.1
(`assets/fonts/OFL.txt`).

The app is unofficial and not affiliated with EZVIZ or Hikvision.

# EZVIZ Live

Desktop live viewer for EZVIZ cameras, written in Rust. It talks to the EZVIZ
cloud (VTM/VTDU) through the [`ezvizapi`](https://crates.io/crates/ezvizapi)
crate, so no local camera password and no Open Platform key are needed. Video
is decoded and shown by libmpv inside an [egui](https://github.com/emilk/egui)
window; there is no Python, no ffmpeg and no subprocess at runtime.

![EZVIZ Live UI (mock mode, test pattern)](assets/screenshot.png)

## Features

- Login with email and password, including the MFA code step.
- Camera list from your account, with offline and encrypted markers.
- Live view for H.264 and H.265 cameras, encrypted or not.
- PTZ pad (8 directions, speed 1 to 10): hold to move, release to stop.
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

Without `--portable`, the token and logs live in the per-user data directory
(`~/.local/share/ezviz-live` on Linux). Tokens, passwords and keys are never
written to the log.

## Usage

1. Start the app and log in. Enter the MFA code if EZVIZ asks for one.
2. Pick a camera and press **Start** (or double-click it). **Stop** ends the
   stream.
3. Hold a PTZ arrow to move the camera and release to stop. The speed selector
   sets the PTZ speed.
4. **Login ulang** switches to another account.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests that need libmpv skip themselves when it is not installed. Design notes
and the spike findings are in `docs/superpowers/`.

The app is unofficial and not affiliated with EZVIZ or Hikvision.

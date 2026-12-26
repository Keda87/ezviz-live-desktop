# EZVIZ Desktop (Rust) Design

Date: 2026-12-26
Status: design approved in chat; this written spec awaits review

## Goal

Rewrite the EZVIZ desktop live viewer (today: Python, PySide6, python-mpv and a
`pyezvizapi` subprocess) as a native Rust application that:

- runs on Windows, macOS and Linux (X11 and Wayland, including WSLg);
- ships as one self-contained artifact per OS: a literal single `.exe` on
  Windows (libmpv embedded), an AppImage on Linux, a `.app` bundle on macOS;
- needs no Python, no `ffmpeg` and no separately installed mpv at runtime;
- keeps feature parity with the Python app, with no new features in the first
  release;
- removes the lifecycle and leak classes found in the Python review by
  construction: owned threads, cooperative cancellation, bounded queues.

The rewrite happens in this repository (`ezviz-desktop`) on branch
`rust-rewrite`. The Python app stays at the repository root, runnable, until
the Rust app reaches parity (end of phase D2). It is then deleted in a single
commit; git history keeps it.

## Locked decisions

| Area | Decision | Reason |
|---|---|---|
| UI toolkit | `eframe`/`egui` 0.38.x with the Glow renderer only (`default-features = false`; features `glow`, `x11`, `wayland`, `default_fonts`) | libmpv's render API is OpenGL. `eframe::CreationContext` exposes `gl` (Glow only) and `get_proc_address` (checked against eframe 0.38.1 docs). |
| Video output | libmpv render API (OpenGL) into an offscreen texture, shown as an `egui::Image` | No native-window embedding (`--wid`), so no X11 lock-in and widgets can overlay the video. |
| libmpv linkage | Runtime loading with `libloading` through a minimal hand-written FFI. The `libmpv2` crate is not used. | Packaging option B needs the executable to start without libmpv on disk so it can extract an embedded copy. `libmpv2` links at build time. |
| Packaging | Windows: one `.exe` with zstd-compressed libmpv embedded. Linux: AppImage. macOS: `.app` inside a `.dmg`. | User choice "B". |
| Backend | `ezvizapi` (Rust library, git dependency) in-process; no subprocess | Removes proxy process management. |
| Stream ingest | In-process loopback HTTP server owned by `ezvizapi` serving MPEG-PS to mpv, no ffmpeg. Gated by spike S1. | Debuggable with `curl` and any player (S1 captures its PS dump with `curl`), same engine as the `ezvizapi stream proxy` CLI, and mpv's network layer owns buffering and timeouts. |
| Scope | Feature parity only | User request: rewrite, not redesign. |
| Repository | In place, branch `rust-rewrite`, Python app untouched at the root until parity | User choice "in-place". |
| Names | Cargo package and binary `ezviz-live`; app-data directory `ezviz-live` | Matches the window title "EZVIZ Live". |

## Non-goals

- New features: fullscreen, recording, snapshots, multi-camera grid, audio
  controls, settings screen, window-state persistence.
- Captcha flows, MQTT/alarms, cloud playback.
- Windows code signing and macOS notarization (v1: Windows unsigned, macOS
  ad-hoc signed).
- Windows ARM, 32-bit targets, macOS x86_64 in v1.
- The `wgpu` renderer.
- Bundling `ffmpeg`. Under option B it is not acceptable, except as a
  developer-only fallback.
- Choosing the application's own license (the repository has none today).

## Parity inventory (behavior of the Python app that must be preserved)

- Startup: load the token file. If present, go straight to `Ready` and load
  channels. If absent, open the login dialog.
- Login dialog: email and password, MFA code prompt when EZVIZ asks for it,
  error dialog on failure. Success saves the token (mode `0600` on Unix) and
  loads channels. Cancel leaves everything unchanged.
- Channel list from the pagelist: only resources that have a VTM entry. Label
  `"{name}  ({serial} ch{channel})"`, with the suffix ` — offline` when
  offline and a tooltip `terenkripsi` or `tanpa enkripsi`. The first row is
  selected automatically. Status `Siap. Pilih kamera lalu klik Start.`, or
  `Tidak ada kamera dengan VTM di akun ini.` when the list is empty.
- Start/Stop button toggles; it is disabled when nothing is selected and no
  stream is running. Double-clicking a row toggles as well.
- Start on an offline camera only sets the status `Kamera offline.`
- Stream startup has a 25 second deadline. Status sequence: `Membuka stream...`,
  `Menghubungkan ke kamera...`, `Video tampil.`, and `Buffering...` while mpv
  reports `paused-for-cache`. Failure statuses: `Stream berhenti. Lihat log.`
  and `Stream timeout. Lihat log.`
- PTZ pad with eight directions. Diagonals send their two commands in order and
  stop at the first error. START on press, STOP on release. Speed 1 to 10,
  default 4. Errors surface as `PTZ gagal: ...`.
- `Login ulang`: stop the stream, open the login dialog, save the new token,
  restart the PTZ worker, reload channels.
- Window titled `EZVIZ Live`, 1360x820, fixed 340 px sidebar, dark theme. All
  UI text stays Indonesian.
- Closing the window stops the stream and all workers cleanly.

## Architecture

### Source layout

```text
Cargo.toml                 package ezviz-live: library plus thin binary
src/
  lib.rs                   module declarations (tests and examples reuse the modules)
  main.rs                  eframe::run_native, logging, CLI flags
  app.rs                   eframe::App: logic() drains events and runs the reducer, ui() draws
  state.rs                 pure state machine (reducer) and Command/Event types
  channels.rs              parse_channels port (pagelist JSON -> Vec<Channel>)
  paths.rs                 data/token/log locations, --portable handling
  backend/
    mod.rs                 Backend trait: send(Command), poll() -> Vec<Event>
    live.rs                real implementation on top of ezvizapi
    mock.rs                scripted fake for tests and UI development
  player/
    mod.rs                 Player facade: load(url), stop(), poll() -> PlayerEvent
    loader.rs              locate, extract, verify and dlopen libmpv
    sys.rs                 hand-written #[repr(C)] types and fn-pointer table
    mpv.rs                 safe handle, options, event thread
    gl.rs                  render context, offscreen FBO, egui texture
  ui/
    mod.rs  theme.rs  sidebar.rs  login.rs  video.rs  ptz.rs
packaging/                 libmpv.lock, per-OS packaging scripts
examples/                  s0_player.rs (spike S0; removed or promoted after S0)
tests/                     integration tests
```

Existing Python files (`ezviz`, `bin/`, `pyproject.toml`, `uv.lock`) are not
moved. `.gitignore` gains `/target/`, `/packaging/out/` and
`/.cargo/config.toml`.

Outside `player/`, every module declares `#![forbid(unsafe_code)]`. Inside
`player/`, `unsafe_op_in_unsafe_fn` is denied and every `unsafe` block carries
a `SAFETY:` comment.

### Threads

| Thread | Owns | Talks to the UI via |
|---|---|---|
| UI thread (eframe) | egui, the GL context, the mpv render context | direct calls |
| mpv event thread | the `mpv_wait_event` loop | channel of `PlayerEvent`, then `Context::request_repaint()` |
| Backend workers | login worker, request worker (pagelist and PTZ), stream session | channel of `Event`, then `Context::request_repaint()` |

All workers are created and owned by `LiveBackend`. The mpv event thread is
owned by `Mpv`.

### State machine (`state.rs`, no GUI, unit tested)

Session:

- `LoggedOut` plus intent Login becomes `LoggingIn`.
- `LoggingIn` plus `MfaRequired(prompt)` becomes `MfaPending`.
- `MfaPending` plus SubmitMfa becomes `LoggingIn`; plus Cancel becomes
  `LoggedOut`.
- `LoggingIn` plus `LoginOk` becomes `Ready` (the live backend has already
  persisted the token; channel load started); plus `LoginFailed(msg)` becomes
  `LoggedOut` with an error shown.
- `Ready` plus Relogin stops the stream first, then becomes `LoggedOut` with
  the dialog open.

Stream:

- `Idle` plus Start, only when `Ready` and the selected channel is online,
  becomes `Starting { deadline: now + 25 s }` and emits `StartStream`.
- `Starting` plus `StreamReady(url)` makes the player load the URL and stays in
  `Starting`. `Starting` plus `FileLoaded` becomes `Playing`.
- `Starting` plus `StreamFailed`, deadline expiry, or `EndFile` with an error
  becomes `Failed(msg)`, which emits `StopStream` and returns to `Idle` with
  the message kept in the status line.
- `Playing` plus `Buffering(true)` becomes `Buffering`; `Buffering(false)`
  returns to `Playing`.
- `Playing` or `Buffering` plus `EndFile` or `StreamEnded` becomes `Failed`
  with `Stream berhenti. Lihat log.`, then cleanup, then `Idle`.
- Any state plus Stop emits `StopStream` and becomes `Idle`.

Invariants: exactly one `StopStream` per `StartStream`; at most one stream
session exists at a time.

### Backend contract (`backend/mod.rs`)

```text
Command: Login{email,password} | SubmitMfa{code} | CancelLogin | LoadChannels
       | Ptz{serial,channel,commands,action,speed} | StartStream{serial,channel,decrypt}
       | StopStream
Event:   LoginOk | MfaRequired(prompt) | LoginFailed(msg)
       | Channels(Vec<Channel>) | ChannelsFailed(msg) | PtzFailed(msg)
       | StreamReady{url} | StreamFailed(msg) | StreamEnded
```

The token never leaves the backend: `LiveBackend` keeps the `Token` and
persists it, so no secret is held in UI state (R7). Every request carries a
generation id. A result whose id is not the current one is discarded. This
replaces the Python code's `sender()` identity checks.

## Video pipeline

### Rendering

- `eframe` runs with `Renderer::Glow`. The player is created in the
  `AppCreator` using `CreationContext::get_proc_address` for
  `mpv_render_context_create` (API type `opengl`).
- mpv renders into an offscreen FBO and texture sized to the video rectangle in
  physical pixels. The texture is registered with
  `Frame::register_native_glow_texture` and drawn as an `egui::Image` inside a
  rounded video card, so widgets can overlay it.
- The FBO is recreated only when the rectangle size changes.
- `mpv_render_context_set_update_callback` only calls
  `Context::request_repaint()`. No libmpv call is made from that callback. With
  no stream running there is no continuous repaint.
- The exact call site of `mpv_render_context_render` (inside an
  `egui::PaintCallback` or in the frame loop) is fixed by spike S0. The
  requirement is that the GL context is current.
- On Unix the player calls `setlocale(LC_NUMERIC, "C")` before `mpv_create`,
  as the Python app does.
- eframe calls `App::logic` before every `ui`, and also while the window is
  hidden (then `ui` is skipped). Backend and player events are drained and the
  reducer runs in `logic`; drawing and `mpv_render_context_render` happen in
  `ui`. S0 verifies that mpv neither stalls nor grows memory while the window
  is minimized.

### Ingest

Baseline: `EzvizClient::start_stream` returns a `StreamServer` that binds
`127.0.0.1` on an ephemeral port and serves the camera's MPEG-PS bytes
(decrypted when the channel is encrypted) under a path containing a random
128-bit token. mpv opens `http://127.0.0.1:<port>/<token>.ps`. The token stops
other local processes from reading the stream.

Initial mpv options, to be validated in S1: `profile=low-latency`,
`demuxer-lavf-analyzeduration=0.5` and `demuxer-lavf-probesize=150000` (the
values used by `bin/ffmpeg-fast`), `hwdec=auto-safe`.

Fallback ladder if S1 shows mpv cannot play the raw program stream
acceptably:

1. a native in-process MPEG-PS to MPEG-TS remuxer inside `ezvizapi`;
2. external `ffmpeg` for developer builds only.

A bundled `ffmpeg` sidecar is rejected because it breaks option B.

mpv's custom stream protocol (`mpv_stream_cb_add_ro`, including `cancel_fn`) is
reachable through the hand-written FFI and stays an alternative if the loopback
socket causes problems on some OS. It is not part of v1.

### libmpv loading

`player::loader::load()` returns a table of function pointers for exactly these
functions:

- client API: `mpv_client_api_version`, `mpv_create`, `mpv_initialize`,
  `mpv_terminate_destroy`, `mpv_set_option_string`, `mpv_set_property_string`,
  `mpv_command`, `mpv_observe_property`, `mpv_wait_event`, `mpv_wakeup`,
  `mpv_free`, `mpv_error_string`;
- render API: `mpv_render_context_create`, `mpv_render_context_render`,
  `mpv_render_context_set_update_callback`, `mpv_render_context_update`,
  `mpv_render_context_free`.

After loading, `mpv_client_api_version() >> 16` must equal 2 (mpv 0.35 or
newer), otherwise the loader reports an unsupported version. `#[repr(C)]`
struct layouts have compile-time size and alignment assertions.

Search order (first success wins, every attempted path is recorded):

1. `EZVIZ_LIBMPV` environment variable (absolute path).
2. Embedded copy (Windows release builds with feature `embedded-libmpv`):
   decompressed to `<data_dir>/runtime/libmpv-<sha256-prefix>/libmpv-2.dll`,
   SHA-256 verified before every load, loaded by absolute path with a
   restricted DLL search path.
3. Bundled copy next to the executable: `$APPDIR/usr/lib/libmpv.so.2` in the
   AppImage, `Contents/Frameworks/libmpv.2.dylib` in the macOS bundle,
   `libmpv-2.dll` beside the exe for developer builds.
4. System names: `libmpv.so.2`, `libmpv.so`, `libmpv.2.dylib`,
   `libmpv.dylib`, `libmpv-2.dll`, `mpv-2.dll`.

If nothing loads, the application still starts. A banner lists the attempted
paths, login, channel list and PTZ keep working, and Start is disabled.

### Packaging

| OS | Artifact | Notes |
|---|---|---|
| Windows x86_64 | single `ezviz-live.exe` | Static CRT (`+crt-static`). libmpv pinned in `packaging/libmpv.lock` (source URL, version, SHA-256), compressed to `.zst`, embedded with `include_bytes!` behind feature `embedded-libmpv`, decoded with the pure-Rust `ruzstd` crate. Unsigned in v1. |
| Linux x86_64 | AppImage | Built on the oldest supported Ubuntu runner for the glibc baseline, libmpv and its dependencies bundled with `linuxdeploy`. A raw binary needs system libmpv. |
| macOS arm64 | `.app` in `.dmg` | libmpv and dependencies relinked with `dylibbundler`, ad-hoc `codesign -s -`, not notarized in v1. |

libmpv builds must be LGPL builds so that bundling does not impose GPL terms
on the application. Availability of an LGPL Windows build is verified in D3. A
`NOTICE` file lists libmpv and its bundled libraries.

## UI behavior

- Layout: left `SidePanel` with exact width 340 and inner margin 16; central
  video card. Sidebar order: title `EZVIZ Live`, subtitle
  `Live view kamera cloud`, section `KAMERA`, camera list, section
  `KONTROL PTZ`, pad, speed selector (1 to 10, default 4), Start/Stop button,
  `Login ulang`, status label.
- Theme (port of the Python stylesheet) through `egui::Visuals` and `Style`:
  window `#0d1117`, panel `#151b24`, border `#273142`, text `#dbe4ee`, muted
  `#8290a3`, accent `#2563eb` (hover `#1d4ed8`, selection `#1d4ed8`), button
  fill `#202938` with border `#334155`, status fill `#101722` with border
  `#243043`. Corner radius 14 for panels and 8 for controls. The video card is
  black with a 1 px `#273142` border.
- PTZ buttons use `Sense::drag()`. A drag-only widget reports `dragged()` as
  soon as the pointer presses it and keeps reporting it until release, also
  when the pointer leaves the button. START is sent on the rising edge of
  `dragged()`, STOP on the falling edge. STOP is also sent when the camera
  changes, the stream stops, a relogin starts, the window loses focus, and the
  window closes, so no START is left unmatched. Arrows are drawn with the
  painter, not font glyphs. D0 verifies the press, move-outside, release
  sequence with `egui_kittest` raw pointer events.
- Login is a modal `egui::Window` with the email and password fields and an MFA
  step. The password field is cleared after submit. Closing the window cancels
  the login worker through its cancel flag.

## Lifecycle rules (leak prevention)

- R1. Every thread is owned by a handle whose `Drop` sets the cancel flag,
  closes its channels and joins the thread. No detached threads. The only
  exception: at process exit, a worker that has not finished after 2 seconds
  is abandoned.
- R2. Cancellation is cooperative (flags and channel closure). Nothing is
  forcibly terminated.
- R3. All queues are bounded. The PTZ queue coalesces repeated START commands;
  STOP is never dropped.
- R4. Starting a stream first drops the previous `StreamHandle` (joined), so
  sessions never overlap.
- R5. mpv teardown order: stop playback; free the render context in
  `App::on_exit` (it receives `Option<&glow::Context>`; S0 confirms the GL
  context is current there; `render.h` requires the render context to be freed
  before the core is destroyed and calls anything else undefined behavior);
  signal the event thread (flag plus `mpv_wakeup`) and join it so nothing uses
  the handle any more; `mpv_terminate_destroy`. The library is never unloaded:
  S0 observed a SIGSEGV (exit 139) when the `dlclose` of libmpv ran, so the
  library handle stays mapped until the process exits.
- R6. Stale results are discarded by generation id.
- R7. Secrets: the password is cleared after submit; tokens and passwords are
  never logged; `Debug` implementations of secret-bearing types are redacted.
- R8. Soak test: 100 start/stop cycles against a mock stream return the thread
  count (`/proc/self/task`) and the fd count (`/proc/self/fd`) to their
  baseline on Linux.

## Configuration and paths

- Data directory from `directories::ProjectDirs::from("", "", "ezviz-live")`.
  It holds `ezviz_token.json`, `runtime/` (extracted libmpv) and `logs/`.
- `--portable`, or a file named `ezviz-live.portable` next to the executable,
  moves everything into `ezviz-live-data/` beside the executable.
- `--token-file PATH` overrides the token location. The token JSON format is
  the `ezvizapi` `Token` format, compatible with the Python app's
  `ezviz_token.json`.
- Logging with `tracing`; filter from `EZVIZ_LOG` (default `info`); output to
  stderr and `logs/ezviz-live.log`, truncated when it exceeds 5 MB at startup.

## Dependencies

Runtime: `eframe` and `egui` 0.38.x (features listed under Locked decisions),
`libloading`, `ezvizapi` (git, pinned by `rev`), `serde_json`, `directories`,
`tracing`, `tracing-subscriber`, `libc` (Unix only, for `setlocale`) and
`ruzstd` (only with feature `embedded-libmpv`). Development: `egui_kittest`,
`tempfile`.

## Contract with `ezvizapi-rs`

Required from `ezvizapi`:

- M1: `EzvizClient::{new, from_token, login(sms_code) -> LoginResult,
  export_token, get_page_list, ptz_control}`, a typed error enum that
  distinguishes `MfaRequired` and token expiry, and request timeouts that bound
  worker join time.
- M2: library streaming API

  ```rust
  pub struct StreamOptions { pub decrypt: bool }
  impl EzvizClient {
      pub fn start_stream(&mut self, serial: &str, channel: u8, opts: StreamOptions)
          -> Result<StreamServer>;
  }
  impl StreamServer {
      pub fn url(&self) -> &str;
      pub fn status(&self) -> StreamStatus; // Connecting | Streaming | Ended(reason)
  }                                         // Drop stops and joins everything
  ```

  The server binds `127.0.0.1:0`, uses a random path token, serves raw MPEG-PS
  and needs no external process. The `ezvizapi` design spec currently keeps
  FFmpeg remux for CLI parity; it stays only for the CLI `--ffmpeg-path` mode,
  and the M2 plan must add `StreamServer`.
- M3: decryption behind `StreamOptions::decrypt`.

The desktop depends on `ezvizapi` from crates.io (`ezvizapi = "0.1.1"`, M1 to
M3 and RTP are in that release). To try unreleased library changes, override it
locally with an untracked `.cargo/config.toml` `[patch.crates-io]` that points
at `../ezvizapi-rs`.

## Testing

- Unit: state-machine reducer (login, MFA, stream deadline, failure paths),
  PTZ edge logic (press, release outside the button, camera change, focus
  loss), `parse_channels` against fixtures without real serial numbers, path
  resolution including `--portable`.
- FFI: layout assertions for every `#[repr(C)]` type; loader error lists every
  attempted path; when a real libmpv is installed, load it and check the API
  major version (skipped otherwise); tampered embedded copy is refused.
- UI: `egui_kittest` with `MockBackend`, no GPU needed, including a PTZ pad
  press, move-outside, release sequence. Pixel snapshots are optional.
- Lifecycle: the soak test of R8, plus a test that dropping the backend with
  in-flight requests returns within the request timeout.
- CI on Linux, Windows and macOS: `cargo fmt --check`, `cargo clippy -D
  warnings`, `cargo test`.
- Manual smoke (gated, real account and cameras): checklist per OS covering the
  whole parity inventory.

## Phases

```mermaid
flowchart LR
  S0[S0 spike: libmpv in egui] --> D0[D0 skeleton and mock backend]
  D0 --> D1[D1 login, channels, PTZ]
  M1[ezvizapi M1: auth, pagelist, PTZ] --> D1
  M2[ezvizapi M2: StreamServer] --> S1[S1 spike: raw PS in mpv]
  S1 --> D2[D2 live stream]
  M3[ezvizapi M3: decrypt] --> D2
  D1 --> D2
  D2 --> D3[D3 packaging and release]
```

| Phase | Deliverable | Done when |
|---|---|---|
| S0 | Throwaway window that plays a local file through libmpv loaded at runtime | Works on WSLg under Wayland and under X11; no crash on resize or close; `ldd` of the binary shows no libmpv; findings recorded (call site of `render`, GL-current requirement at shutdown, whether `LC_NUMERIC` handling is needed). |
| S1 | Raw MPEG-PS dump from a real camera played with the S0 example player | First frame within 3 seconds, no audio/video desync, decision recorded: direct PS, native remux, or developer-only ffmpeg. |
| D0 | Application skeleton, theme, layout, `MockBackend`, state machine | Visual parity screenshot, unit and UI tests pass, soak test of R8 passes against the mock. |
| D1 | Real login with MFA, channel list, PTZ | Manual smoke on a real account. |
| D2 | Live stream, encrypted and unencrypted | Whole parity inventory verified by the user on real cameras; Python files deleted. |
| D3 | Release pipeline | Artifacts for the three OS from CI; clean-machine checks per Acceptance below; `NOTICE`; README rewritten. |

Development machine (Fedora 42 on WSL2): the libmpv 2.5 runtime is installed.
The `mpv` CLI and `mpv-devel` are not, and neither is needed because libmpv is
loaded at runtime; S0 and S1 therefore use the example player instead of the
CLI. The `ffmpeg` CLI is present, which is enough to generate test clips for
S0.

## Risks

1. libmpv's OpenGL render API on WSLg (llvmpipe, Wayland/EGL). Addressed by S0.
2. mpv may not demux the camera's program stream cleanly. Addressed by S1 and
   the fallback ladder.
3. Hand-written FFI can drift from libmpv. Mitigations: API major version gate,
   pinned bundled versions, layout assertions, a small function surface.
4. Windows: executable size, antivirus heuristics for a self-extracting binary
   that loads a DLL, extraction into a read-only profile (fall back to the
   system temp directory and report in the banner), a possible firewall prompt
   for a loopback listener (expected none, checked in D3).
5. macOS: OpenGL deprecation, Gatekeeper with an ad-hoc signed app, no local
   hardware. Covered by CI builds and user smoke tests only.
6. `eframe` API churn. The minor version is pinned. Verified against 0.38.1:
   `App::ui(&mut self, &mut Ui, &mut Frame)` is the required method (there is
   no `update`), `App::logic(&mut self, &Context, &mut Frame)` runs before
   every `ui` and also while the window is hidden, and
   `App::on_exit(&mut self, Option<&glow::Context>)` is the shutdown hook.
7. Licensing: GPL builds of libmpv cannot be bundled without GPL obligations.
   LGPL builds are required and checked in D3.

## Acceptance criteria

- Every item of the parity inventory works on Linux (WSLg) with a real account
  and cameras, encrypted and unencrypted.
- RSS growth after a 10 minute warm-up stays under 50 MB across a 4 hour
  playback (manual check, result recorded).
- The Windows `.exe` starts on a clean Windows machine with no mpv, VC++
  runtime or ffmpeg installed (user-verified).
- The AppImage starts on a Linux system without libmpv installed.
- The macOS `.app` starts on Apple Silicon (best effort, user-verified).
- No Python and no ffmpeg at runtime.
- No secrets in logs; no detached threads (R1), enforced by tests.

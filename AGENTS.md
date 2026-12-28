# Repository Guidelines

## Project Overview

`ezviz-live` is an unofficial desktop live viewer for EZVIZ cameras: login with MFA, camera list, live H.264/H.265 video and PTZ. It is Rust only: an eframe/egui window, libmpv loaded at runtime, and the EZVIZ cloud through the `ezvizapi` crate. No Python, ffmpeg or subprocess is used at runtime. There is no audio yet.

## Architecture & Data Flow

The crate is a library (`ezviz_live`) plus a thin binary. The UI follows a reducer pattern:

```text
widgets -> Intent ─┐
backend Response ──┼─> reduce(state, input, now) -> Vec<Effect> -> App::dispatch
player events ─────┤                                                 ├─ Backend::send
Tick ──────────────┘                                                 └─ VideoPlayer load/stop
```

- `src/state.rs` is pure: no GUI, threads, I/O or clock reads. Time is passed in as `now`.
- `src/app.rs` drains the backend and mpv in `logic`, draws in `ui`, and executes effects in order. Widgets return intents; they never change state directly.
- `src/backend/`: `LiveBackend` owns five workers (login, requests, stream, alarms, clips). All but the login worker have their own API client, so a slow stream start or download never delays PTZ.
- Video: `ezvizapi::StreamServer` serves the camera on a loopback URL. mpv plays it into an OpenGL texture that egui draws.

### Lifecycle rules

Comments cite these tags. The full text is in `docs/superpowers/specs/2026-12-26-ezviz-desktop-rust-design.md`, section "Lifecycle rules".

| Rule | Requirement |
|---|---|
| R1 | Every thread has an owner whose `Drop` cancels and joins it. Only exception: a worker still busy 2 s into shutdown is abandoned. |
| R2 | Cancellation is cooperative (`CancelToken`, closed queues). |
| R3 | Every queue is bounded. A PTZ STOP is never dropped unless an equivalent STOP stays queued. |
| R4 | The previous stream session is joined before the next one starts. |
| R5 | mpv teardown: free the render context with GL current, join the event thread, then destroy the core. |
| R6 | Every request, response and player event carries a `Generation`; stale ones are ignored. |
| R7 | Passwords and tokens never reach logs, events or `Debug` output. |
| R8 | Soak tests must return thread and fd counts to baseline. |

Every PTZ START also needs its STOP. Paths that end motion go through `flush_ptz` in `src/state.rs`.

## Key Directories

| Path | Purpose |
|---|---|
| `src/backend/` | `Backend` trait, live and mock implementations, queue and cancel primitives |
| `src/player/` | libmpv loader, FFI mirrors, core handle, GL rendering; the only place for `unsafe` |
| `src/ui/` | Widgets, dialogs and theme tokens |
| `tests/` | Integration, soak and UI tests |
|`packaging/`|Linux desktop files, the macOS dmg script and the Windows installer|
| `docs/superpowers/` | Design spec and spike findings |

The spec is partly out of date. It still describes the Python app, an AppImage, a Windows build with embedded libmpv and an arrow PTZ pad. When it disagrees with the code or `README.md`, trust the code.

## Development Commands

```sh
cargo run --release              # real cloud account
cargo run -- --mock              # fake backend and test pattern, no login
cargo run -- --mock --screenshot /tmp/shot.png   # visual check, then exits

cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

cargo build --release && cargo generate-rpm      # Fedora RPM (needs cargo-generate-rpm)
packaging/macos/build-dmg.sh                     # Apple Silicon only, not verified on a Mac
packaging\windows\build-installer.ps1            # on Windows: MSVC, 7-Zip, Inno Setup 6
```

`.github/workflows/build.yml` runs fmt, clippy and tests, builds the rpm, deb, dmg and Windows installer, and publishes a release for `v*` tags. Run fmt, clippy and tests locally before pushing. To release, set `version` in `Cargo.toml`, commit it with `Cargo.lock`, then push the matching tag.

Use `--mock` for UI work. Without it, the app uses the saved token and real cameras.

## Code Conventions & Common Patterns

- **Unsafe:** modules outside `src/player/` declare `#![forbid(unsafe_code)]`; add it to new ones. Inside `src/player/`, every `unsafe` block needs a `// SAFETY:` comment, enforced by clippy.
- **Concurrency:** plain threads, no async runtime. Use `RequestQueue`, `CancelToken` and `Emitter` from `src/backend/workers.rs`, and bounded `sync_channel`s. Never block the UI thread. Workers call `Wake` after queueing an event so the UI repaints. Do not call synchronous libmpv functions each frame, as they can deadlock the core with the render thread: observe properties and use `command_async`.
- **Dependency injection:** `Backend` trait, `Wake`, `LiveConfig` (API host, plain HTTP) and `now: Instant`. Extend these rather than adding globals.
- **Errors:** hand-written enums with `Display` (`MpvError`, `LoadError`), no `anyhow` or `thiserror`. Log with `tracing`; show the user a short status text.
- **Secrets:** wrap them in `Secret` and call `expose()` only in the backend. Types that hold secrets get a manual, redacted `Debug`. The token stays inside `src/backend/live.rs`.
- **Language:** UI text is Indonesian; code, comments and logs are English. Status texts live in `state::text`, widget labels in constants of their module.
- **Styling:** use the colors, sizes and helpers in `src/ui/theme.rs`, not raw colors in widgets.
- **Comments:** explain why, or state an invariant.
- **Commits:** Conventional Commits, for example `fix(player): cap the mpv demuxer cache`. Usual scopes: `ui`, `player`, `backend`, `ptz`, `state`.

Do not "fix" these; they are deliberate:

- libmpv is never unloaded (`ManuallyDrop` in `src/player/loader.rs`), because `dlclose` can segfault.
- Without a GL context at exit, the render context and mpv core are leaked. Freeing them would be undefined behavior or block.
- `init_numeric_locale()` runs in `main` before any thread exists.
- `APP_OPTIONS` in `src/player/video.rs` sets `scale=bilinear` (avoids black frames on software GL), caps the demuxer cache (saves about 200 MB) and disables audio (opening it can hang the core under WSL).

## Important Files

- `src/main.rs`: startup wiring and the X11 restart under WSL.
- `src/app.rs`: `App::dispatch`, `logic`, `draw`, `on_exit`.
- `src/state.rs`: `Intent`, `Command`, `Event`, `Effect`, `reduce`.
- `src/backend/live.rs`: cloud workers, token rotation, stream sessions.
- `src/state/alarms.rs`, `src/backend/live/alarms.rs`, `clips.rs`, `src/ui/history.rs`: motion alarms, their pictures and SD card recordings. The spec is `docs/superpowers/specs/2026-12-28-motion-detection-design.md`.
- `src/player/video.rs`, `mpv.rs`, `gl.rs`: player facade, core handle, render target.
- `src/capture.rs`: names and files of screenshots and recordings; `Mpv::screenshot` and `Mpv::start_recording` write them.
- `src/cli.rs`, `src/paths.rs`: flags and data locations. A flag change also needs `USAGE`.
- `Cargo.toml`: dependencies, RPM and deb metadata. A new library loaded with `dlopen` must be added to the RPM `requires` and the deb `depends`.

## Runtime/Tooling Preferences

- Recent stable Rust, edition 2024. No pinned toolchain and no rustfmt or clippy config; use the defaults. Keep `Cargo.lock` committed.
- libmpv client API 2.x (mpv 0.35+) is needed at runtime, not at build time. Without it the app starts with **Start** disabled.
- eframe uses the Glow renderer with default features off. Do not switch to wgpu: libmpv renders through OpenGL.
- Keep dependencies few; the CLI parser is hand-written for that reason.
- On Linux, data lives in `~/.local/share/ezviz-live`: `ezviz_token.json` and `logs/ezviz-live.log`. Never print or commit the token file.

| Variable | Effect |
|---|---|
| `EZVIZ_LIBMPV` | Absolute path of the libmpv to try first |
| `EZVIZ_LOG` | Log filter, default `info` |
| `EZVIZ_WAYLAND=1` | Stay on Wayland under WSL instead of restarting on X11 |

## Testing & QA

Tests use the standard harness, `egui_kittest` for UI and `tempfile`. There are no pixel snapshots, no coverage tooling and no coverage target.

```sh
cargo test --lib state::tests                    # one module
cargo test --test ui_app                         # one integration file
cargo test --test mpv_play -- --nocapture        # shows SKIPPED lines
```

- Unit tests go in `src/foo/tests.rs`, declared by `#[cfg(test)] mod tests;` in `src/foo.rs`. Some small modules keep them inline; follow the file you edit.
- Name tests as behavior sentences without a `test_` prefix: `short_underruns_are_never_reported`.
- Tests without libmpv or a suitable `ffmpeg` print `SKIPPED` and pass. Check the output before claiming playback was tested.
- Reducer tests pass explicit instants and never sleep. Threaded tests poll with a deadline.
- Never contact the real cloud. Use `MockBackend` with `MockScript`, or the local fake server in `src/backend/live/tests.rs`.
- `tests/lifecycle.rs`, `live_lifecycle.rs`, `mpv_threads.rs` and `loader_unload.rs` inspect process-wide state. Keep one test per file and put new tests elsewhere.
- UI tests match exact Indonesian labels, so update them when text changes.
- Changes to `src/player/sys.rs` need matching checks in `tests/ffi_layout.rs`.

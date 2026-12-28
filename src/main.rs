//! EZVIZ Live: thin binary around the `ezviz_live` library.
#![forbid(unsafe_code)]
// No console window next to the app; debug builds keep it for the logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::time::Instant;

use ezviz_live::app::App;
use ezviz_live::backend::live::LiveBackend;
use ezviz_live::backend::mock::{MockBackend, MockScript};
use ezviz_live::backend::{Backend, Wake};
use ezviz_live::cli::{self, CliError};
use ezviz_live::logging;
use ezviz_live::notify::Notifier;
use ezviz_live::paths::Paths;
use ezviz_live::player::video::VideoPlayer;
use ezviz_live::ui::theme;

/// Test pattern played in place of the mock backend's `mock://` streams.
const MOCK_SOURCE: &str = "av://lavfi:smptebars=size=640x360:rate=30";

/// Under WSLg, restarts the app on XWayland. winit draws its own window frame
/// on Wayland from a shared-memory pool it keeps growing, which segfaults
/// WSLg's Weston (microsoft/wslg#1386) and takes the connection down with it.
/// Set `EZVIZ_WAYLAND=1` to stay on Wayland.
#[cfg(target_os = "linux")]
fn prefer_x11_under_wsl() {
    use std::os::unix::process::CommandExt;

    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if !(set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET"))
        || !set("DISPLAY")
        || set("EZVIZ_WAYLAND")
        || !std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|release| release.to_ascii_lowercase().contains("microsoft"))
    {
        return;
    }
    // winit picks X11 when no Wayland variable is set. Changing our own
    // environment is `unsafe`, so replace the process instead.
    let error = match std::env::current_exe() {
        Ok(exe) => std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .exec(),
        Err(error) => error,
    };
    eprintln!("cannot restart on X11, staying on Wayland: {error}");
}

fn main() -> eframe::Result {
    #[cfg(target_os = "linux")]
    prefer_x11_under_wsl();
    // Before any thread exists: setlocale is not thread-safe.
    ezviz_live::player::mpv::init_numeric_locale();
    let cli = match cli::parse(std::env::args().skip(1)) {
        Ok(cli) => cli,
        Err(CliError::Help) => {
            println!("{}", cli::USAGE);
            return Ok(());
        }
        Err(error) => {
            eprintln!("{error}\n\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let paths = Paths::resolve(
        cli.portable,
        cli.token_file.clone(),
        &exe_dir,
        Paths::platform_data_dir(),
    );
    if let Err(error) = paths.ensure_dirs() {
        eprintln!("cannot create {}: {error}", paths.data_dir.display());
    }
    logging::init(&paths);
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        portable = paths.portable,
        "starting"
    );

    // A screenshot run boots as if a token existed, to show the camera list.
    let has_token = paths.has_token() || cli.screenshot.is_some();
    let screenshot = cli.screenshot.clone();
    let mock = cli.mock;
    let token_file = paths.token_file.clone();
    let captures_dir = paths.captures_dir(Paths::downloads_dir());

    let viewport = egui::ViewportBuilder::default()
        .with_title("EZVIZ Live")
        .with_app_id("ezviz-live")
        .with_inner_size([1360.0, 820.0])
        .with_min_inner_size([900.0, 560.0]);
    // eframe would otherwise replace the icon of the executable with its own.
    #[cfg(windows)]
    let viewport = viewport.with_icon(
        eframe::icon_data::from_png_bytes(include_bytes!("../packaging/windows/icon.png"))
            .expect("the bundled icon is a valid PNG"),
    );
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "EZVIZ Live",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            let ctx = cc.egui_ctx.clone();
            let wake: Wake = Arc::new(move || ctx.request_repaint());
            let backend: Box<dyn Backend> = if mock {
                Box::new(MockBackend::new(MockScript::demo(), wake)?)
            } else {
                Box::new(LiveBackend::new(token_file, captures_dir.clone(), wake)?)
            };
            let mut app = App::new(backend, has_token, Instant::now());
            app.set_captures_dir(captures_dir);
            // One waiting click is enough, they all do the same.
            let (clicked, clicks) = std::sync::mpsc::sync_channel(1);
            let ctx = cc.egui_ctx.clone();
            let on_click = Arc::new(move || {
                let _ = clicked.try_send(());
                ctx.request_repaint();
            });
            match Notifier::new(on_click) {
                Ok(notifier) => {
                    app.set_notification_clicks(clicks);
                    let ctx = cc.egui_ctx.clone();
                    app.set_notifier(Box::new(move |title, body| {
                        // Flashes the taskbar entry where there is no
                        // notification service.
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                            egui::UserAttentionType::Informational,
                        ));
                        notifier.show(title, body);
                    }));
                }
                Err(error) => tracing::warn!(%error, "notifications disabled"),
            }
            match ezviz_live::player::loader::load()
                .map_err(|error| error.to_string())
                .and_then(|lib| VideoPlayer::new(lib, cc).map_err(|error| error.to_string()))
            {
                Ok(player) => app.set_player(player, mock.then(|| MOCK_SOURCE.to_owned())),
                Err(error) => {
                    tracing::warn!(%error, "video disabled");
                    app.set_video_unavailable(&error);
                }
            }
            if let Some(path) = screenshot {
                app.screenshot_to(path);
            }
            Ok(Box::new(app))
        }),
    )
}

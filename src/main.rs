//! EZVIZ Live: thin binary around the `ezviz_live` library.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Instant;

use ezviz_live::app::App;
use ezviz_live::backend::live::LiveBackend;
use ezviz_live::backend::mock::{MockBackend, MockScript};
use ezviz_live::backend::{Backend, Wake};
use ezviz_live::cli::{self, CliError};
use ezviz_live::logging;
use ezviz_live::paths::Paths;
use ezviz_live::player::video::VideoPlayer;
use ezviz_live::ui::theme;

/// Test pattern played in place of the mock backend's `mock://` streams.
const MOCK_SOURCE: &str = "av://lavfi:smptebars=size=640x360:rate=30";

fn main() -> eframe::Result {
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

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_title("EZVIZ Live")
            .with_app_id("ezviz-live")
            .with_inner_size([1360.0, 820.0])
            .with_min_inner_size([900.0, 560.0]),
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
                Box::new(LiveBackend::new(token_file, wake)?)
            };
            let mut app = App::new(backend, has_token, Instant::now());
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

//! Spike S0: libmpv (loaded at runtime) rendered into an egui texture.
//!
//! Usage: cargo run --example s0_player -- [URL_OR_PATH] [--self-test] [--opt name=value]...
//!
//! `--self-test` waits for the first frame, checks the picture in an egui
//! screenshot (not uniform, colour bars on top), resizes the window and checks
//! again, prints GL facts and exits with code 0 (pass) or 1 (fail).

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use eframe::egui::{self, ColorImage};
use eframe::glow::{self, HasContext};
use ezviz_live::player::gl::VideoRenderer;
use ezviz_live::player::loader;
use ezviz_live::player::mpv::{Mpv, PlayerEvent, numeric_locale};

const DEFAULT_SOURCE: &str = "av://lavfi:smptebars=size=640x360:rate=30";
const WARMUP_FRAMES: u32 = 60;
const STAGE_TIMEOUT: Duration = Duration::from_secs(20);

static SELF_TEST_FAILED: AtomicBool = AtomicBool::new(false);

struct Args {
    source: String,
    self_test: bool,
    options: Vec<(String, String)>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        source: DEFAULT_SOURCE.to_owned(),
        self_test: false,
        options: Vec::new(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--self-test" => args.self_test = true,
            "--opt" => {
                let pair = it.next().ok_or("--opt needs name=value")?;
                let (name, value) = pair.split_once('=').ok_or("--opt needs name=value")?;
                args.options.push((name.to_owned(), value.to_owned()));
            }
            flag if flag.starts_with("--") => return Err(format!("unknown flag {flag}")),
            _ => args.source = arg,
        }
    }
    Ok(args)
}

/// Facts about a screenshot of the video rectangle.
#[derive(Debug)]
struct Picture {
    distinct_top: usize,
    left_top_luma: u32,
    left_bottom_luma: u32,
}

impl Picture {
    /// SMPTE bars: seven bars on the top two thirds (grey on the left), a dark
    /// blue and white block row at the bottom.
    fn analyze(image: &ColorImage) -> Picture {
        let [w, h] = image.resolution();
        let at = |fx: f32, fy: f32| {
            image[(
                ((w as f32 * fx) as usize).min(w - 1),
                ((h as f32 * fy) as usize).min(h - 1),
            )]
        };
        let luma = |c: egui::Color32| {
            (299 * c.r() as u32 + 587 * c.g() as u32 + 114 * c.b() as u32) / 1000
        };
        let mut colors: Vec<[u8; 3]> = (0..7)
            .map(|i| {
                let c = at((i as f32 + 0.5) / 7.0, 0.3);
                [c.r() >> 4, c.g() >> 4, c.b() >> 4]
            })
            .collect();
        colors.sort_unstable();
        colors.dedup();
        Picture {
            distinct_top: colors.len(),
            left_top_luma: luma(at(0.5 / 7.0, 0.3)),
            left_bottom_luma: luma(at(0.5 / 7.0, 0.92)),
        }
    }

    fn check(&self) -> Result<(), String> {
        if self.distinct_top < 6 {
            return Err(format!(
                "expected seven colour bars on top (picture uniform, missing or upside down): {self:?}"
            ));
        }
        if !(self.left_top_luma > 120 && self.left_bottom_luma < 90) {
            return Err(format!("picture has the wrong orientation: {self:?}"));
        }
        Ok(())
    }
}

enum Stage {
    WaitLoaded,
    Warmup(u32),
    Capture {
        rx: mpsc::Receiver<Arc<ColorImage>>,
        rect: egui::Rect,
    },
    Resize {
        before: egui::Vec2,
        settle: u32,
    },
    Capture2 {
        rx: mpsc::Receiver<Arc<ColorImage>>,
        rect: egui::Rect,
    },
    Done,
}

struct SelfTest {
    stage: Stage,
    stage_start: Instant,
}

impl SelfTest {
    fn enter(&mut self, stage: Stage) {
        self.stage = stage;
        self.stage_start = Instant::now();
    }
}

struct App {
    // Field order is drop order (R5): renderer before the core.
    renderer: Option<VideoRenderer>,
    mpv: Option<Mpv>,
    test: Option<SelfTest>,
    status: String,
    loaded: bool,
    frames: u32,
    rect: egui::Rect,
    gl_current_in_ui: Option<bool>,
    gl_current_in_exit: Option<bool>,
}

impl App {
    fn fail(&mut self, message: &str) {
        eprintln!("SELF-TEST FAIL: {message}");
        SELF_TEST_FAILED.store(true, Ordering::SeqCst);
        if let Some(test) = &mut self.test {
            test.stage = Stage::Done;
        }
    }

    fn drain_events(&mut self) {
        while let Some(event) = self.mpv.as_ref().and_then(Mpv::poll) {
            match event {
                PlayerEvent::FileLoaded => {
                    self.loaded = true;
                    self.status = "playing".into();
                }
                PlayerEvent::Buffering(on) => {
                    self.status = if on {
                        "buffering".into()
                    } else {
                        "playing".into()
                    };
                }
                PlayerEvent::EndFile { error: Some(e) } => {
                    self.status = format!("error: {e}");
                    self.fail(&format!("playback error: {e}"));
                }
                PlayerEvent::EndFile { error: None } => self.status = "ended".into(),
                PlayerEvent::Shutdown => self.status = "mpv shut down".into(),
                PlayerEvent::PlaybackRestart
                | PlayerEvent::CommandDone { .. }
                | PlayerEvent::RecorderError => {}
            }
        }
    }

    fn advance_self_test(&mut self, ctx: &egui::Context) {
        let Some(test) = &mut self.test else { return };
        ctx.request_repaint();
        if !matches!(test.stage, Stage::Done) && test.stage_start.elapsed() > STAGE_TIMEOUT {
            self.fail("stage timeout");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let ppp = ctx.pixels_per_point();
        let take = |rx: &mpsc::Receiver<Arc<ColorImage>>, rect: egui::Rect| {
            rx.try_recv().ok().map(|image| {
                let [iw, ih] = image.resolution();

                let x = ((rect.min.x * ppp).round() as usize).min(iw.saturating_sub(1));
                let y = ((rect.min.y * ppp).round() as usize).min(ih.saturating_sub(1));
                let w = ((rect.width() * ppp).round() as usize).min(iw - x);
                let h = ((rect.height() * ppp).round() as usize).min(ih - y);
                image.region_by_pixels([x, y], [w, h])
            })
        };
        let rect = self.rect;
        let (loaded, frames) = (self.loaded, self.frames);
        let mut verdict: Option<Result<(), String>> = None;
        match &mut test.stage {
            Stage::WaitLoaded => {
                if loaded {
                    test.enter(Stage::Warmup(frames + WARMUP_FRAMES));
                }
            }
            Stage::Warmup(until) => {
                if frames >= *until {
                    let (tx, rx) = mpsc::channel();
                    let repaint = ctx.clone();
                    ctx.request_screenshot(move |image| {
                        let _ = tx.send(image);
                        repaint.request_repaint();
                    });
                    test.enter(Stage::Capture { rx, rect });
                }
            }
            Stage::Capture {
                rx,
                rect: shot_rect,
            } => {
                if let Some(video) = take(rx, *shot_rect) {
                    let picture = Picture::analyze(&video);
                    println!(
                        "stage 1: video {}x{} px, {picture:?}",
                        video.resolution()[0],
                        video.resolution()[1]
                    );
                    verdict = Some(picture.check());
                    if verdict.as_ref().is_some_and(Result::is_ok) {
                        let before = shot_rect.size();
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                            960.0, 540.0,
                        )));
                        test.enter(Stage::Resize { before, settle: 0 });
                    }
                }
            }
            Stage::Resize { before, settle } => {
                if rect.size() != *before {
                    *settle += 1;
                }
                if *settle >= WARMUP_FRAMES / 2 {
                    let (tx, rx) = mpsc::channel();
                    let repaint = ctx.clone();
                    ctx.request_screenshot(move |image| {
                        let _ = tx.send(image);
                        repaint.request_repaint();
                    });
                    test.enter(Stage::Capture2 { rx, rect });
                }
            }
            Stage::Capture2 {
                rx,
                rect: shot_rect,
            } => {
                if let Some(video) = take(rx, *shot_rect) {
                    let picture = Picture::analyze(&video);
                    println!(
                        "stage 2 (after resize): video {}x{} px, {picture:?}",
                        video.resolution()[0],
                        video.resolution()[1]
                    );
                    verdict = Some(picture.check());
                    if verdict.as_ref().is_some_and(Result::is_ok) {
                        test.enter(Stage::Done);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
            Stage::Done => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
        if let Some(Err(message)) = verdict {
            self.fail(&message);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.gl_current_in_ui.is_none() {
            // eframe's Glow backend guarantees the context is current here.
            self.gl_current_in_ui = Some(frame.gl().is_some());
        }
        self.frames += 1;
        self.drain_events();

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.label(format!("{}  (frame {})", self.status, self.frames));
        });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(egui::Color32::BLACK))
            .show(ui, |ui| {
                let avail = ui.available_size();
                let aspect = 16.0 / 9.0;
                let size = if avail.x / avail.y > aspect {
                    egui::vec2(avail.y * aspect, avail.y)
                } else {
                    egui::vec2(avail.x, avail.x / aspect)
                };
                let rect = egui::Rect::from_center_size(ui.max_rect().center(), size);
                self.rect = rect;
                let ppp = ui.ctx().pixels_per_point();
                let (w, h) = ((size.x * ppp).round() as u32, (size.y * ppp).round() as u32);
                if let Some(renderer) = &mut self.renderer {
                    match renderer.render(frame, w, h) {
                        Ok(id) => {
                            ui.put(
                                rect,
                                egui::Image::new(egui::load::SizedTexture::new(id, size)),
                            );
                        }
                        Err(err) => {
                            eprintln!("render error: {err}");
                            self.status = format!("render error: {err}");
                        }
                    }
                }
            });
        self.advance_self_test(&ctx);
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        // eframe passes Some(gl) with the context current, or None.
        self.gl_current_in_exit = Some(gl.is_some());
        match (self.renderer.take(), gl) {
            (Some(mut renderer), Some(gl)) => {
                renderer.free(gl);
                drop(self.mpv.take());
            }
            (Some(renderer), None) => {
                // No GL context: freeing the render context would be undefined.
                // Leak the renderer's mpv context and the core on purpose.
                eprintln!("on_exit without a GL context; leaking render context and core");
                drop(renderer); // its Drop leaks the context, clears the callback
                std::mem::forget(self.mpv.take());
            }
            (None, _) => drop(self.mpv.take()),
        }
        println!("GL current in ui(): {:?}", self.gl_current_in_ui);
        println!("GL current in on_exit(): {:?}", self.gl_current_in_exit);
        if self.test.is_some() {
            let current =
                self.gl_current_in_ui == Some(true) && self.gl_current_in_exit == Some(true);
            if !current {
                eprintln!("SELF-TEST FAIL: GL context was not current");
                SELF_TEST_FAILED.store(true, Ordering::SeqCst);
            }
        }
    }
}

fn main() -> ExitCode {
    ezviz_live::player::mpv::init_numeric_locale();
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!(
                "{message}\nusage: s0_player [URL_OR_PATH] [--self-test] [--opt name=value]..."
            );
            return ExitCode::from(2);
        }
    };
    let lib = match loader::load() {
        Ok(lib) => lib,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };
    println!("libmpv: {lib:?}");
    let self_test = args.self_test;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 720.0])
            .with_title("EZVIZ S0 player"),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let result = eframe::run_native(
        "s0_player",
        options,
        Box::new(move |cc| {
            if let Some(gl) = &cc.gl {
                // SAFETY: eframe makes the GL context current while creating the app.
                let info = unsafe {
                    (
                        gl.get_parameter_string(glow::VENDOR),
                        gl.get_parameter_string(glow::RENDERER),
                        gl.get_parameter_string(glow::VERSION),
                    )
                };
                println!(
                    "GL vendor={} renderer={} version={}",
                    info.0, info.1, info.2
                );
            }
            println!("LC_NUMERIC before Mpv::new: {:?}", numeric_locale());
            let ctx = cc.egui_ctx.clone();
            let mut options: Vec<(&str, &str)> =
                vec![("hwdec", "auto-safe"), ("scale", "bilinear")];
            options.extend(args.options.iter().map(|(n, v)| (n.as_str(), v.as_str())));
            let mpv = Mpv::new(lib, &options, move || ctx.request_repaint())?;
            println!("LC_NUMERIC after Mpv::new: {:?}", numeric_locale());
            let renderer = VideoRenderer::new(&mpv, cc)?;
            mpv.load(&args.source)?;
            Ok(Box::new(App {
                mpv: Some(mpv),
                renderer: Some(renderer),
                test: self_test.then(|| SelfTest {
                    stage: Stage::WaitLoaded,
                    stage_start: Instant::now(),
                }),
                status: "loading".into(),
                loaded: false,
                frames: 0,
                rect: egui::Rect::NOTHING,
                gl_current_in_ui: None,
                gl_current_in_exit: None,
            }))
        }),
    );
    if let Err(err) = result {
        eprintln!("eframe error: {err}");
        return ExitCode::from(2);
    }
    if self_test {
        if SELF_TEST_FAILED.load(Ordering::SeqCst) {
            println!("SELF-TEST FAIL");
            return ExitCode::from(1);
        }
        println!("SELF-TEST PASS");
    }
    ExitCode::SUCCESS
}

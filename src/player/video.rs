//! What the application uses: one libmpv core plus its render target.
//!
//! Contains no `unsafe` code. Teardown follows spec R5: [`VideoPlayer::free`]
//! runs from `App::on_exit` with the GL context current, then the value drops.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use super::gl::VideoRenderer;
use super::loader::Libmpv;
use super::mpv::{Mpv, MpvError, PlayerEvent};

/// Options the app always passes on top of [`super::mpv::DEFAULT_OPTIONS`].
/// `scale=bilinear` avoids black frames on software GL (llvmpipe), see the S0
/// findings. The demuxer limits cap memory: by default mpv keeps about 200 MiB
/// of already played video for seeking back. A live view never does that; the
/// few seconds kept here let a recording start at a key frame.
const APP_OPTIONS: [(&str, &str); 6] = [
    ("hwdec", "auto-safe"),
    ("scale", "bilinear"),
    ("demuxer-max-bytes", "16MiB"),
    ("demuxer-max-back-bytes", "8MiB"),
    // The app has no sound, but footage from the SD card carries it: opening an
    // audio output can hang the core (PulseAudio under WSL), and then the whole
    // window. `ao=null` would also put the sound into recordings of the live
    // view, where the stream server leaves it encrypted.
    ("audio", "no"),
    // Recordings have no index, so a seek can land between key frames and
    // show grey garbage. Start decoding this many seconds early; cameras send a
    // key frame every 4 s or less.
    ("hr-seek-demuxer-offset", "6"),
];

pub struct VideoPlayer {
    // Field order is drop order: the renderer must go before the core.
    renderer: Option<VideoRenderer>,
    mpv: Option<Mpv>,
}

impl VideoPlayer {
    /// Creates the core and its render context. Call from the eframe app
    /// creator, where the GL context is current.
    pub fn new(
        lib: Arc<Libmpv>,
        cc: &eframe::CreationContext<'_>,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let ctx = cc.egui_ctx.clone();
        let mpv = Mpv::new(lib, &APP_OPTIONS, move || ctx.request_repaint())?;
        let renderer = VideoRenderer::new(&mpv, cc)?;
        Ok(Self {
            renderer: Some(renderer),
            mpv: Some(mpv),
        })
    }

    pub fn load(&self, url: &str) -> Result<(), MpvError> {
        // `keep-open` leaves the player paused at the end of a file.
        self.core()?.resume()?;
        self.core()?.load_url(url)
    }

    /// See [`Mpv::position`].
    pub fn position(&self) -> Option<(f64, f64)> {
        self.mpv.as_ref().and_then(Mpv::position)
    }

    /// See [`Mpv::seek`].
    pub fn seek(&self, seconds: f64) {
        if let Err(error) = self.core().and_then(|mpv| mpv.seek(seconds)) {
            tracing::warn!(%error, "cannot seek");
        }
    }

    /// See [`Mpv::screenshot`].
    pub fn screenshot(&self, id: u64, path: &Path) -> Result<(), MpvError> {
        self.core()?.screenshot(id, path)
    }

    /// See [`Mpv::start_recording`].
    pub fn start_recording(&self, id: u64, path: &Path) -> Result<(), MpvError> {
        self.core()?.start_recording(id, path)
    }

    pub fn stop_recording(&self) {
        if let Err(error) = self.core().and_then(Mpv::stop_recording) {
            tracing::warn!(%error, "cannot end the recording");
        }
    }

    fn core(&self) -> Result<&Mpv, MpvError> {
        self.mpv.as_ref().ok_or_else(|| MpvError::Api {
            call: "player".into(),
            code: -1,
            message: "already shut down".into(),
        })
    }

    pub fn stop(&self) {
        if let Some(Err(error)) = self.mpv.as_ref().map(Mpv::stop) {
            tracing::warn!(%error, "mpv stop failed");
        }
    }

    pub fn poll(&self) -> Option<PlayerEvent> {
        self.mpv.as_ref().and_then(Mpv::poll)
    }

    /// Renders the newest frame at the given pixel size and returns the texture.
    pub fn texture(
        &mut self,
        frame: &mut eframe::Frame,
        width: u32,
        height: u32,
    ) -> Option<egui::TextureId> {
        let renderer = self.renderer.as_mut()?;
        match renderer.render(frame, width, height) {
            Ok(id) => Some(id),
            Err(error) => {
                tracing::error!(%error, "video render failed");
                None
            }
        }
    }

    /// True while the render context is still alive (`free` not yet called).
    fn render_context_alive(&self) -> bool {
        self.renderer.is_some()
    }

    /// Frees GL resources, then the core. GL context must be current.
    pub fn free(&mut self, gl: &eframe::glow::Context) {
        if let Some(mut renderer) = self.renderer.take() {
            renderer.free(gl);
        }
        drop(self.mpv.take());
    }
}

impl Drop for VideoPlayer {
    /// Reached with the renderer still present when `free` never ran (no GL
    /// context at exit). The render context is then leaked by the renderer's
    /// own `Drop`; destroying the core with a live render context would block,
    /// so the core is leaked too. The process is exiting anyway.
    fn drop(&mut self) {
        if self.render_context_alive() {
            tracing::error!("VideoPlayer dropped without free(); leaking the mpv core");
            std::mem::forget(self.mpv.take());
        }
    }
}

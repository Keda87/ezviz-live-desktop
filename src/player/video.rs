//! What the application uses: one libmpv core plus its render target.
//!
//! Contains no `unsafe` code. Teardown follows spec R5: [`VideoPlayer::free`]
//! runs from `App::on_exit` with the GL context current, then the value drops.

use std::error::Error;
use std::sync::Arc;

use super::gl::VideoRenderer;
use super::loader::Libmpv;
use super::mpv::{Mpv, MpvError, PlayerEvent};

/// Options the app always passes on top of [`super::mpv::DEFAULT_OPTIONS`].
/// `scale=bilinear` avoids black frames on software GL (llvmpipe), see the S0
/// findings.
const APP_OPTIONS: [(&str, &str); 2] = [("hwdec", "auto-safe"), ("scale", "bilinear")];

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
        match &self.mpv {
            Some(mpv) => mpv.load_url(url),
            None => Err(MpvError::Api {
                call: "loadfile".into(),
                code: -1,
                message: "player already shut down".into(),
            }),
        }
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

    /// Frees GL resources, then the core. GL context must be current.
    pub fn free(&mut self, gl: &eframe::glow::Context) {
        if let Some(mut renderer) = self.renderer.take() {
            renderer.free(gl);
        }
        drop(self.mpv.take());
    }
}

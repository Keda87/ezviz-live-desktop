//! libmpv OpenGL render context and the offscreen texture egui displays.
//!
//! Everything here runs on the UI thread with eframe's GL context current:
//! `VideoRenderer::new` in the app creator, `render` in `App::ui`, `free` in
//! `App::on_exit`. libmpv draws into a framebuffer object backed by an RGBA8
//! texture; that texture is registered with eframe once and then drawn as an
//! ordinary `egui::Image`.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::fmt;
use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::sync::Arc;

use eframe::egui;
use eframe::glow::{self, HasContext};

use super::loader::Libmpv;
use super::mpv::{Mpv, error_message};
use super::sys::{
    MPV_RENDER_API_TYPE_OPENGL, MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_PARAM_FLIP_Y,
    MPV_RENDER_PARAM_OPENGL_FBO, MPV_RENDER_PARAM_OPENGL_INIT_PARAMS, MPV_RENDER_UPDATE_FRAME,
    MpvOpenglFbo, MpvOpenglInitParams, MpvRenderContext, MpvRenderParam,
};

/// Value of `MPV_RENDER_PARAM_FLIP_Y`. Measured in S0 (llvmpipe, Mesa 25.1.9,
/// libmpv 2.5): with 1 the picture appears upside down in egui, with 0 it is
/// upright. The "FLIP_Y is ignored" remark in `render_gl.h` is outdated.
const FLIP_Y: c_int = 0;

type GetProcAddress = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

/// A failure while creating or using the render context.
#[derive(Debug)]
pub struct RenderError(String);

impl RenderError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RenderError {}

/// The offscreen render target.
struct Target {
    fbo: glow::Framebuffer,
    texture: glow::Texture,
    texture_id: egui::TextureId,
    size: (u32, u32),
}

/// An mpv render context plus the texture it renders into.
///
/// Teardown (spec R5): call [`VideoRenderer::free`] from `App::on_exit` while
/// the GL context is current, then drop the [`Mpv`].
pub struct VideoRenderer {
    lib: Arc<Libmpv>,
    context: Option<NonNull<MpvRenderContext>>,
    gl: Arc<glow::Context>,
    target: Option<Target>,
    // Both boxes hand libmpv a pointer that must stay valid until the render
    // context is freed; they are only dropped after that.
    _get_proc_address: Box<GetProcAddress>,
    _repaint: Box<egui::Context>,
}

impl VideoRenderer {
    /// Creates the render context for `mpv`. Call it before the first `load`.
    pub fn new(mpv: &Mpv, cc: &eframe::CreationContext<'_>) -> Result<Self, RenderError> {
        let gl = cc
            .gl
            .clone()
            .ok_or_else(|| RenderError::new("no GL context: run eframe with Renderer::Glow"))?;
        let get_proc_address = cc
            .get_proc_address
            .clone()
            .ok_or_else(|| RenderError::new("eframe provided no get_proc_address"))?;
        let get_proc_address = Box::new(get_proc_address);
        let repaint = Box::new(cc.egui_ctx.clone());
        let lib = Arc::clone(mpv.lib());
        let api = *lib.api();

        let mut init = MpvOpenglInitParams {
            get_proc_address: Some(get_proc_address_trampoline),
            get_proc_address_ctx: (&*get_proc_address as *const GetProcAddress)
                .cast_mut()
                .cast(),
        };
        let mut params = [
            MpvRenderParam {
                type_: MPV_RENDER_PARAM_API_TYPE,
                data: MPV_RENDER_API_TYPE_OPENGL.as_ptr().cast_mut().cast(),
            },
            MpvRenderParam {
                type_: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&mut init as *mut MpvOpenglInitParams).cast(),
            },
            MpvRenderParam::END,
        ];
        let mut raw: *mut MpvRenderContext = std::ptr::null_mut();
        // SAFETY: valid core handle; `params` is an END-terminated array whose
        // pointers (API type string, `init`, and the boxed get_proc_address
        // behind it) are valid for the call; the GL context is current (app
        // creator). libmpv keeps calling `get_proc_address` later, which is why
        // the box is stored in `Self`.
        let code =
            unsafe { (api.render_context_create)(&mut raw, mpv.raw_handle(), params.as_mut_ptr()) };
        if code < 0 {
            return Err(RenderError::new(format!(
                "mpv_render_context_create failed: {} ({code})",
                error_message(&lib, code)
            )));
        }
        let context = NonNull::new(raw)
            .ok_or_else(|| RenderError::new("mpv_render_context_create returned NULL"))?;
        // SAFETY: valid render context; the callback only calls
        // `Context::request_repaint` on the boxed context, which `Self` keeps
        // alive until after the callback is cleared in `free`.
        unsafe {
            (api.render_context_set_update_callback)(
                context.as_ptr(),
                Some(update_trampoline),
                (&*repaint as *const egui::Context).cast_mut().cast(),
            );
        }
        Ok(Self {
            lib,
            context: Some(context),
            gl,
            target: None,
            _get_proc_address: get_proc_address,
            _repaint: repaint,
        })
    }

    /// Draws the newest video frame into the offscreen texture (resizing it
    /// first if `width`/`height` changed) and returns the texture to show.
    /// A frame is only rendered when libmpv has a new one or the size changed.
    pub fn render(
        &mut self,
        frame: &mut eframe::Frame,
        width: u32,
        height: u32,
    ) -> Result<egui::TextureId, RenderError> {
        let context = self
            .context
            .ok_or_else(|| RenderError::new("render context already freed"))?;
        let size = clamp_size(width, height);
        let gl = Arc::clone(&self.gl);
        let saved = SavedState::capture(&gl);
        let result = self.render_inner(&gl, frame, context, size);
        saved.restore(&gl);
        result
    }

    fn render_inner(
        &mut self,
        gl: &glow::Context,
        frame: &mut eframe::Frame,
        context: NonNull<MpvRenderContext>,
        size: (u32, u32),
    ) -> Result<egui::TextureId, RenderError> {
        let resized = self.ensure_target(gl, frame, size)?;
        let Some(target) = &self.target else {
            return Err(RenderError::new("offscreen target missing"));
        };
        let api = self.lib.api();
        // SAFETY: valid render context, used on the thread that owns the GL context.
        let flags = unsafe { (api.render_context_update)(context.as_ptr()) };
        if !resized && flags & MPV_RENDER_UPDATE_FRAME == 0 {
            return Ok(target.texture_id);
        }

        reset_for_mpv(gl);
        let mut fbo = MpvOpenglFbo {
            fbo: target.fbo.0.get() as c_int,
            w: size.0 as c_int,
            h: size.1 as c_int,
            internal_format: glow::RGBA8 as c_int,
        };
        let mut flip_y: c_int = FLIP_Y;
        let mut params = [
            MpvRenderParam {
                type_: MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&mut fbo as *mut MpvOpenglFbo).cast(),
            },
            MpvRenderParam {
                type_: MPV_RENDER_PARAM_FLIP_Y,
                data: (&mut flip_y as *mut c_int).cast(),
            },
            MpvRenderParam::END,
        ];
        // SAFETY: valid render context; the GL context is current on this
        // thread and is the one the render context was created with; `params`
        // is END-terminated and its targets outlive the call; `fbo` names a
        // complete framebuffer of the stated size.
        let code = unsafe { (api.render_context_render)(context.as_ptr(), params.as_mut_ptr()) };
        if code < 0 {
            return Err(RenderError::new(format!(
                "mpv_render_context_render failed: {} ({code})",
                error_message(&self.lib, code)
            )));
        }
        Ok(target.texture_id)
    }

    /// Creates the texture and framebuffer on first use and re-specifies the
    /// texture storage when the size changes. The texture is registered with
    /// eframe exactly once, so the `TextureId` never changes.
    fn ensure_target(
        &mut self,
        gl: &glow::Context,
        frame: &mut eframe::Frame,
        size: (u32, u32),
    ) -> Result<bool, RenderError> {
        let current = self.target.as_ref().map(|t| t.size);
        if !needs_resize(current, size) {
            return Ok(false);
        }
        match &mut self.target {
            Some(target) => {
                // SAFETY: GL context current (module contract); the texture and
                // the framebuffer are live objects of that context.
                unsafe {
                    allocate_storage(gl, target.texture, size);
                    check_complete(gl, target.fbo)?;
                }
                target.size = size;
            }
            None => {
                // SAFETY: GL context current (module contract).
                let (texture, fbo) = unsafe { create_texture_and_fbo(gl, size)? };
                let texture_id = frame.register_native_glow_texture(texture);
                self.target = Some(Target {
                    fbo,
                    texture,
                    texture_id,
                    size,
                });
            }
        }
        Ok(true)
    }

    /// Frees the mpv render context and the framebuffer. Must run with the GL
    /// context current (`App::on_exit`), before the [`Mpv`] is dropped. The
    /// texture itself belongs to eframe's painter, which deletes it.
    pub fn free(&mut self, gl: &glow::Context) {
        self.free_context();
        if let Some(target) = self.target.take() {
            // SAFETY: GL context current (caller contract); the framebuffer was
            // created by this renderer on that context.
            unsafe { gl.delete_framebuffer(target.fbo) };
        }
    }

    fn free_context(&mut self) {
        if let Some(context) = self.context.take() {
            let api = self.lib.api();
            // SAFETY: valid render context. Clearing the callback first
            // guarantees no update callback runs once the context is gone.
            unsafe {
                (api.render_context_set_update_callback)(
                    context.as_ptr(),
                    None,
                    std::ptr::null_mut(),
                );
                (api.render_context_free)(context.as_ptr());
            }
        }
    }
}

impl Drop for VideoRenderer {
    /// Dropped without `free(gl)`, so no GL context is known to be current.
    /// `mpv_render_context_free` runs GL calls (undefined without a current
    /// context), so the render context and the framebuffer are deliberately
    /// leaked. Only the update callback is cleared (not a GL call), because it
    /// points into memory this value is about to drop. The owner must then not
    /// destroy the core either (it would wait on the live render context), see
    /// `VideoPlayer`'s `Drop`.
    fn drop(&mut self) {
        if let Some(context) = self.context.take() {
            tracing::error!(
                "VideoRenderer dropped without free(); leaking the mpv render context and GL objects"
            );
            // SAFETY: valid render context, clearing its callback needs no GL.
            unsafe {
                (self.lib.api().render_context_set_update_callback)(
                    context.as_ptr(),
                    None,
                    std::ptr::null_mut(),
                );
            }
        }
    }
}

/// Clamps to at least 1x1: a zero-sized texture is invalid, and a minimized
/// window reports an empty rectangle.
fn clamp_size(width: u32, height: u32) -> (u32, u32) {
    (width.max(1), height.max(1))
}

/// True when the target has to be (re)created for `wanted`.
fn needs_resize(current: Option<(u32, u32)>, wanted: (u32, u32)) -> bool {
    current != Some(wanted)
}

unsafe extern "C" fn get_proc_address_trampoline(
    ctx: *mut c_void,
    name: *const c_char,
) -> *mut c_void {
    // SAFETY: `ctx` is the `GetProcAddress` box owned by the `VideoRenderer`,
    // alive for as long as the render context; `name` is NUL-terminated.
    let (lookup, name) = unsafe { (&*(ctx as *const GetProcAddress), CStr::from_ptr(name)) };
    lookup(name).cast_mut().cast()
}

unsafe extern "C" fn update_trampoline(ctx: *mut c_void) {
    // SAFETY: `ctx` is the boxed `egui::Context` owned by the `VideoRenderer`;
    // the callback is cleared before the box is dropped. `Context` is
    // `Send + Sync`, and requesting a repaint does not call into libmpv.
    let repaint = unsafe { &*(ctx as *const egui::Context) };
    repaint.request_repaint();
}

/// Creates the texture (linear filtering, clamped) and a framebuffer that
/// renders into it.
///
/// # Safety
/// The GL context must be current.
unsafe fn create_texture_and_fbo(
    gl: &glow::Context,
    size: (u32, u32),
) -> Result<(glow::Texture, glow::Framebuffer), RenderError> {
    // SAFETY: the caller guarantees a current GL context.
    unsafe {
        let texture = gl.create_texture().map_err(RenderError::new)?;
        allocate_storage(gl, texture, size);
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        let fbo = match gl.create_framebuffer() {
            Ok(fbo) => fbo,
            Err(message) => {
                gl.delete_texture(texture);
                return Err(RenderError::new(message));
            }
        };
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(texture),
            0,
        );
        if let Err(err) = check_complete(gl, fbo) {
            gl.delete_framebuffer(fbo);
            gl.delete_texture(texture);
            return Err(err);
        }
        Ok((texture, fbo))
    }
}

/// (Re)specifies the RGBA8 storage of `texture`. Leaves the texture bound.
///
/// # Safety
/// The GL context must be current and `texture` must belong to it.
unsafe fn allocate_storage(gl: &glow::Context, texture: glow::Texture, size: (u32, u32)) {
    // SAFETY: the caller guarantees a current GL context and a valid texture.
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            size.0 as i32,
            size.1 as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
    }
}

/// Binds `fbo` and verifies it is complete.
///
/// # Safety
/// The GL context must be current and `fbo` must belong to it.
unsafe fn check_complete(gl: &glow::Context, fbo: glow::Framebuffer) -> Result<(), RenderError> {
    // SAFETY: the caller guarantees a current GL context and a valid framebuffer.
    let status = unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.check_framebuffer_status(glow::FRAMEBUFFER)
    };
    if status == glow::FRAMEBUFFER_COMPLETE {
        Ok(())
    } else {
        Err(RenderError::new(format!(
            "offscreen framebuffer incomplete (status 0x{status:x})"
        )))
    }
}

/// Puts the state libmpv expects as its starting point (render_gl.h: "standard
/// defaults") in place: egui leaves scissor test and blending enabled.
fn reset_for_mpv(gl: &glow::Context) {
    // SAFETY: GL context current (module contract).
    unsafe {
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::BLEND);
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.color_mask(true, true, true, true);
    }
}

/// The GL state that rendering or resizing the target may disturb and that
/// egui's painter does not set again for itself before drawing the frame.
struct SavedState {
    framebuffer: i32,
    viewport: [i32; 4],
    active_texture: i32,
    texture_2d: i32,
    scissor: bool,
    blend: bool,
    depth: bool,
    cull: bool,
}

impl SavedState {
    fn capture(gl: &glow::Context) -> Self {
        let mut viewport = [0; 4];
        // SAFETY: GL context current (module contract); plain state queries.
        unsafe {
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            Self {
                framebuffer: gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING),
                viewport,
                active_texture: gl.get_parameter_i32(glow::ACTIVE_TEXTURE),
                texture_2d: gl.get_parameter_i32(glow::TEXTURE_BINDING_2D),
                scissor: gl.is_enabled(glow::SCISSOR_TEST),
                blend: gl.is_enabled(glow::BLEND),
                depth: gl.is_enabled(glow::DEPTH_TEST),
                cull: gl.is_enabled(glow::CULL_FACE),
            }
        }
    }

    fn restore(&self, gl: &glow::Context) {
        let framebuffer = NonZeroU32::new(self.framebuffer as u32).map(glow::NativeFramebuffer);
        let texture = NonZeroU32::new(self.texture_2d as u32).map(glow::NativeTexture);
        // SAFETY: GL context current (module contract); the saved names were
        // valid when captured and are only rebound, never created here.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, framebuffer);
            let [x, y, w, h] = self.viewport;
            gl.viewport(x, y, w, h);
            gl.active_texture(self.active_texture as u32);
            gl.bind_texture(glow::TEXTURE_2D, texture);
            set_enabled(gl, glow::SCISSOR_TEST, self.scissor);
            set_enabled(gl, glow::BLEND, self.blend);
            set_enabled(gl, glow::DEPTH_TEST, self.depth);
            set_enabled(gl, glow::CULL_FACE, self.cull);
        }
    }
}

/// # Safety
/// The GL context must be current.
unsafe fn set_enabled(gl: &glow::Context, capability: u32, enabled: bool) {
    // SAFETY: the caller guarantees a current GL context.
    unsafe {
        if enabled {
            gl.enable(capability);
        } else {
            gl.disable(capability);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_is_recreated_only_when_the_size_changes() {
        assert!(needs_resize(None, (640, 360)));
        assert!(!needs_resize(Some((640, 360)), (640, 360)));
        assert!(needs_resize(Some((640, 360)), (641, 360)));
        assert!(needs_resize(Some((640, 360)), (640, 359)));
    }

    #[test]
    fn empty_rectangles_are_clamped_to_one_pixel() {
        assert_eq!(clamp_size(0, 0), (1, 1));
        assert_eq!(clamp_size(0, 720), (1, 720));
        assert_eq!(clamp_size(1280, 0), (1280, 1));
        assert_eq!(clamp_size(1280, 720), (1280, 720));
    }
}

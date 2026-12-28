//! Hand-written mirrors of the libmpv C ABI (`client.h`, `render.h`, `render_gl.h`).
//!
//! Only what the application uses is declared. Enum-typed C fields are plain
//! `c_int` here so that a value added by a newer libmpv can never be an invalid
//! Rust enum. Layouts are checked at compile time below and, against the C
//! headers, by `tests/ffi_layout.rs`.

use std::ffi::{CStr, c_char, c_int, c_ulong, c_void};

/// Opaque `mpv_handle`.
#[repr(C)]
pub struct MpvHandle {
    _private: [u8; 0],
}

/// Opaque `mpv_render_context`.
#[repr(C)]
pub struct MpvRenderContext {
    _private: [u8; 0],
}

/// `mpv_event`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

/// `mpv_event_property`, the payload of `MPV_EVENT_PROPERTY_CHANGE`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MpvEventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

/// The prefix of `mpv_event_end_file` (reason and error) that the application
/// reads. The C struct has more fields after these; the prefix is stable
/// across libmpv 2.x, and this type is only ever read through a pointer that
/// libmpv owns, never constructed or copied by value from C memory.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MpvEventEndFile {
    pub reason: c_int,
    pub error: c_int,
}

/// `mpv_event_log_message`, the payload of `MPV_EVENT_LOG_MESSAGE`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MpvEventLogMessage {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
    pub log_level: c_int,
}

/// `mpv_render_param`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MpvRenderParam {
    pub type_: c_int,
    pub data: *mut c_void,
}

impl MpvRenderParam {
    /// The terminator of a parameter array (`MPV_RENDER_PARAM_INVALID`).
    pub const END: MpvRenderParam = MpvRenderParam {
        type_: MPV_RENDER_PARAM_INVALID,
        data: std::ptr::null_mut(),
    };
}

/// Callback type of `mpv_opengl_init_params::get_proc_address`.
pub type GetProcAddressFn =
    unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void;

/// `mpv_opengl_init_params`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MpvOpenglInitParams {
    pub get_proc_address: Option<GetProcAddressFn>,
    pub get_proc_address_ctx: *mut c_void,
}

/// `mpv_opengl_fbo`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MpvOpenglFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

/// Callback type of `mpv_render_context_set_update_callback`.
pub type RenderUpdateFn = unsafe extern "C" fn(cb_ctx: *mut c_void);

// mpv_format
pub const MPV_FORMAT_NONE: c_int = 0;
pub const MPV_FORMAT_STRING: c_int = 1;
pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_DOUBLE: c_int = 5;

// mpv_event_id
pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_LOG_MESSAGE: c_int = 2;
pub const MPV_EVENT_COMMAND_REPLY: c_int = 5;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

// mpv_end_file_reason
pub const MPV_END_FILE_REASON_EOF: c_int = 0;
pub const MPV_END_FILE_REASON_STOP: c_int = 2;
pub const MPV_END_FILE_REASON_QUIT: c_int = 3;
pub const MPV_END_FILE_REASON_ERROR: c_int = 4;
pub const MPV_END_FILE_REASON_REDIRECT: c_int = 5;

// mpv_render_param_type
pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;

/// `MPV_RENDER_API_TYPE_OPENGL`.
pub const MPV_RENDER_API_TYPE_OPENGL: &CStr = c"opengl";

/// `MPV_RENDER_UPDATE_FRAME`: bit of `mpv_render_context_update`'s result.
pub const MPV_RENDER_UPDATE_FRAME: u64 = 1;

/// Function pointers of the 20 libmpv functions the application calls.
///
/// The pointers are only valid while the library they were resolved from stays
/// loaded; `loader::Libmpv` owns both together.
#[derive(Clone, Copy)]
pub struct MpvApi {
    pub client_api_version: unsafe extern "C" fn() -> c_ulong,
    pub create: unsafe extern "C" fn() -> *mut MpvHandle,
    pub initialize: unsafe extern "C" fn(*mut MpvHandle) -> c_int,
    pub terminate_destroy: unsafe extern "C" fn(*mut MpvHandle),
    pub set_option_string:
        unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int,
    pub set_property_string:
        unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int,
    pub get_property_string: unsafe extern "C" fn(*mut MpvHandle, *const c_char) -> *mut c_char,
    pub command: unsafe extern "C" fn(*mut MpvHandle, *const *const c_char) -> c_int,
    pub command_async: unsafe extern "C" fn(*mut MpvHandle, u64, *const *const c_char) -> c_int,
    pub observe_property: unsafe extern "C" fn(*mut MpvHandle, u64, *const c_char, c_int) -> c_int,
    pub request_log_messages: unsafe extern "C" fn(*mut MpvHandle, *const c_char) -> c_int,
    pub wait_event: unsafe extern "C" fn(*mut MpvHandle, f64) -> *mut MpvEvent,
    pub wakeup: unsafe extern "C" fn(*mut MpvHandle),
    pub free: unsafe extern "C" fn(*mut c_void),
    pub error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    pub render_context_create: unsafe extern "C" fn(
        *mut *mut MpvRenderContext,
        *mut MpvHandle,
        *mut MpvRenderParam,
    ) -> c_int,
    pub render_context_render:
        unsafe extern "C" fn(*mut MpvRenderContext, *mut MpvRenderParam) -> c_int,
    pub render_context_set_update_callback:
        unsafe extern "C" fn(*mut MpvRenderContext, Option<RenderUpdateFn>, *mut c_void),
    pub render_context_update: unsafe extern "C" fn(*mut MpvRenderContext) -> u64,
    pub render_context_free: unsafe extern "C" fn(*mut MpvRenderContext),
}

/// Number of function pointers in [`MpvApi`] (the spec's "libmpv loading" list).
pub const API_FUNCTION_COUNT: usize = 20;

// Compile-time layout checks (LP64 and LLP64 agree on these numbers; the
// values were measured with a C compiler against the mpv 2.x headers).
#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::{align_of, size_of};
    assert!(size_of::<MpvEvent>() == 24 && align_of::<MpvEvent>() == 8);
    assert!(size_of::<MpvEventProperty>() == 24 && align_of::<MpvEventProperty>() == 8);
    assert!(size_of::<MpvEventEndFile>() == 8 && align_of::<MpvEventEndFile>() == 4);
    assert!(size_of::<MpvEventLogMessage>() == 32 && align_of::<MpvEventLogMessage>() == 8);
    assert!(size_of::<MpvRenderParam>() == 16 && align_of::<MpvRenderParam>() == 8);
    assert!(size_of::<MpvOpenglInitParams>() == 16 && align_of::<MpvOpenglInitParams>() == 8);
    assert!(size_of::<MpvOpenglFbo>() == 16 && align_of::<MpvOpenglFbo>() == 4);
    assert!(size_of::<MpvApi>() == API_FUNCTION_COUNT * size_of::<usize>());
};

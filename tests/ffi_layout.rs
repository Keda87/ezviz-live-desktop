//! Layout of the hand-written libmpv mirrors, compared with the numbers a C
//! compiler reports for the mpv client API headers (see the plan, Task 2).
#![cfg(target_pointer_width = "64")]

use std::mem::{align_of, offset_of, size_of};

use ezviz_live::player::sys::*;

#[test]
fn mpv_event_layout() {
    assert_eq!((size_of::<MpvEvent>(), align_of::<MpvEvent>()), (24, 8));
    assert_eq!(offset_of!(MpvEvent, event_id), 0);
    assert_eq!(offset_of!(MpvEvent, error), 4);
    assert_eq!(offset_of!(MpvEvent, reply_userdata), 8);
    assert_eq!(offset_of!(MpvEvent, data), 16);
}

#[test]
fn mpv_event_property_layout() {
    assert_eq!(
        (
            size_of::<MpvEventProperty>(),
            align_of::<MpvEventProperty>()
        ),
        (24, 8)
    );
    assert_eq!(offset_of!(MpvEventProperty, name), 0);
    assert_eq!(offset_of!(MpvEventProperty, format), 8);
    assert_eq!(offset_of!(MpvEventProperty, data), 16);
}

#[test]
fn mpv_event_end_file_prefix_layout() {
    // C's mpv_event_end_file is 32 bytes; only the 8-byte prefix is mirrored.
    assert_eq!(size_of::<MpvEventEndFile>(), 8);
    assert_eq!(offset_of!(MpvEventEndFile, reason), 0);
    assert_eq!(offset_of!(MpvEventEndFile, error), 4);
}

#[test]
fn mpv_event_log_message_layout() {
    assert_eq!(
        (
            size_of::<MpvEventLogMessage>(),
            align_of::<MpvEventLogMessage>()
        ),
        (32, 8)
    );
    assert_eq!(offset_of!(MpvEventLogMessage, prefix), 0);
    assert_eq!(offset_of!(MpvEventLogMessage, level), 8);
    assert_eq!(offset_of!(MpvEventLogMessage, text), 16);
    assert_eq!(offset_of!(MpvEventLogMessage, log_level), 24);
}

#[test]
fn mpv_render_param_layout() {
    assert_eq!(
        (size_of::<MpvRenderParam>(), align_of::<MpvRenderParam>()),
        (16, 8)
    );
    assert_eq!(offset_of!(MpvRenderParam, type_), 0);
    assert_eq!(offset_of!(MpvRenderParam, data), 8);
}

#[test]
fn mpv_opengl_init_params_layout() {
    assert_eq!(
        (
            size_of::<MpvOpenglInitParams>(),
            align_of::<MpvOpenglInitParams>()
        ),
        (16, 8)
    );
    assert_eq!(offset_of!(MpvOpenglInitParams, get_proc_address), 0);
    assert_eq!(offset_of!(MpvOpenglInitParams, get_proc_address_ctx), 8);
}

#[test]
fn mpv_opengl_fbo_layout() {
    assert_eq!(
        (size_of::<MpvOpenglFbo>(), align_of::<MpvOpenglFbo>()),
        (16, 4)
    );
    assert_eq!(offset_of!(MpvOpenglFbo, fbo), 0);
    assert_eq!(offset_of!(MpvOpenglFbo, w), 4);
    assert_eq!(offset_of!(MpvOpenglFbo, h), 8);
    assert_eq!(offset_of!(MpvOpenglFbo, internal_format), 12);
}

#[test]
fn constants_match_the_headers() {
    assert_eq!(MPV_FORMAT_NONE, 0);
    assert_eq!(MPV_FORMAT_STRING, 1);
    assert_eq!(MPV_FORMAT_FLAG, 3);
    assert_eq!(MPV_FORMAT_DOUBLE, 5);
    assert_eq!(MPV_EVENT_NONE, 0);
    assert_eq!(MPV_EVENT_SHUTDOWN, 1);
    assert_eq!(MPV_EVENT_LOG_MESSAGE, 2);
    assert_eq!(MPV_EVENT_COMMAND_REPLY, 5);
    assert_eq!(MPV_EVENT_END_FILE, 7);
    assert_eq!(MPV_EVENT_FILE_LOADED, 8);
    assert_eq!(MPV_EVENT_PLAYBACK_RESTART, 21);
    assert_eq!(MPV_EVENT_PROPERTY_CHANGE, 22);
    assert_eq!(MPV_END_FILE_REASON_EOF, 0);
    assert_eq!(MPV_END_FILE_REASON_STOP, 2);
    assert_eq!(MPV_END_FILE_REASON_QUIT, 3);
    assert_eq!(MPV_END_FILE_REASON_ERROR, 4);
    assert_eq!(MPV_END_FILE_REASON_REDIRECT, 5);
    assert_eq!(MPV_RENDER_PARAM_INVALID, 0);
    assert_eq!(MPV_RENDER_PARAM_API_TYPE, 1);
    assert_eq!(MPV_RENDER_PARAM_OPENGL_INIT_PARAMS, 2);
    assert_eq!(MPV_RENDER_PARAM_OPENGL_FBO, 3);
    assert_eq!(MPV_RENDER_PARAM_FLIP_Y, 4);
    assert_eq!(MPV_RENDER_UPDATE_FRAME, 1);
    assert_eq!(MPV_RENDER_API_TYPE_OPENGL.to_str(), Ok("opengl"));
}

#[test]
fn api_table_has_exactly_the_specified_functions() {
    assert_eq!(API_FUNCTION_COUNT, 20);
    assert_eq!(size_of::<MpvApi>(), 20 * size_of::<usize>());
}

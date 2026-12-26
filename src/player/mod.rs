//! libmpv playback: runtime loading, safe handle and OpenGL rendering.
//!
//! This is the only part of the crate that contains `unsafe` code. Every
//! `unsafe` block states its reason in a `// SAFETY:` comment, and unsafe
//! operations inside `unsafe fn` must be wrapped in explicit blocks.
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

pub mod gl;
pub mod loader;
pub mod mpv;
pub mod sys;
pub mod video;

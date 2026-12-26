//! `tracing` setup: filter from `EZVIZ_LOG` (default `info`), output to stderr
//! and to the log file, which is truncated at startup when it exceeds 5 MB.
#![forbid(unsafe_code)]

use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::Mutex;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::writer::MakeWriterExt;

use crate::paths::Paths;

pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// Empties `path` when it is larger than `max_bytes`. Returns whether it did.
pub fn truncate_if_large(path: &Path, max_bytes: u64) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(meta) if meta.len() > max_bytes => {
            fs::write(path, b"")?;
            Ok(true)
        }
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Installs the global subscriber. Call once, after `Paths::ensure_dirs`.
/// A log file that cannot be opened only costs the file output.
pub fn init(paths: &Paths) {
    let filter = EnvFilter::try_from_env("EZVIZ_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let file = truncate_if_large(&paths.log_file, MAX_LOG_BYTES).and_then(|_| {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&paths.log_file)
    });
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false);
    let result = match file {
        Ok(file) => builder
            .with_writer(io::stderr.and(Mutex::new(file)))
            .try_init(),
        Err(error) => {
            eprintln!("cannot open log file {}: {error}", paths.log_file.display());
            builder.with_writer(io::stderr).try_init()
        }
    };
    if let Err(error) = result {
        eprintln!("logging already initialised: {error}");
    }
}

#[cfg(test)]
mod tests;

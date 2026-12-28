//! Locations of the token file, logs and runtime data. The environment
//! (flags, executable directory, platform data directory) is passed in so
//! tests can use temporary directories.
#![forbid(unsafe_code)]

use std::io;
use std::path::{Path, PathBuf};

use directories::{ProjectDirs, UserDirs};

/// Marker file next to the executable that enables portable mode.
pub const PORTABLE_MARKER: &str = "ezviz-live.portable";
/// Data directory used in portable mode, next to the executable.
pub const PORTABLE_DIR: &str = "ezviz-live-data";
pub const TOKEN_FILE_NAME: &str = "ezviz_token.json";
pub const LOG_FILE_NAME: &str = "ezviz-live.log";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub token_file: PathBuf,
    pub logs_dir: PathBuf,
    pub log_file: PathBuf,
    /// Extracted libmpv lives here (used from D3 on).
    pub runtime_dir: PathBuf,
    pub portable: bool,
}

impl Paths {
    /// `portable_flag` is `--portable`; `token_override` is `--token-file`;
    /// `exe_dir` is the directory of the executable; `platform_data_dir` is
    /// the per-user data directory (`None` when the platform has no home).
    /// Portable mode (flag or marker file) wins over the platform directory;
    /// a missing platform directory also falls back to the portable layout.
    pub fn resolve(
        portable_flag: bool,
        token_override: Option<PathBuf>,
        exe_dir: &Path,
        platform_data_dir: Option<PathBuf>,
    ) -> Paths {
        let portable = portable_flag || exe_dir.join(PORTABLE_MARKER).is_file();
        let (data_dir, portable) = match (portable, platform_data_dir) {
            (false, Some(dir)) => (dir, false),
            _ => (exe_dir.join(PORTABLE_DIR), true),
        };
        let logs_dir = data_dir.join("logs");
        Paths {
            token_file: token_override.unwrap_or_else(|| data_dir.join(TOKEN_FILE_NAME)),
            log_file: logs_dir.join(LOG_FILE_NAME),
            runtime_dir: data_dir.join("runtime"),
            logs_dir,
            data_dir,
            portable,
        }
    }

    /// The per-user data directory of this platform for the application,
    /// e.g. `~/.local/share/ezviz-live` on Linux.
    pub fn platform_data_dir() -> Option<PathBuf> {
        ProjectDirs::from("", "", "ezviz-live").map(|dirs| dirs.data_dir().to_path_buf())
    }

    /// Where screenshots and recordings go: the user's `downloads` folder.
    /// Portable mode keeps them with the rest of its data.
    pub fn captures_dir(&self, downloads: Option<PathBuf>) -> PathBuf {
        match downloads {
            Some(dir) if !self.portable => dir,
            _ => self.data_dir.join("captures"),
        }
    }

    /// The user's downloads folder. Linux only knows one when `xdg-user-dirs`
    /// is set up; `~/Downloads` is its usual name otherwise.
    pub fn downloads_dir() -> Option<PathBuf> {
        let dirs = UserDirs::new()?;
        Some(match dirs.download_dir() {
            Some(dir) => dir.to_path_buf(),
            None => dirs.home_dir().join("Downloads"),
        })
    }

    /// Creates the data and logs directories.
    pub fn ensure_dirs(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.logs_dir)
    }

    /// True when a token file exists (startup goes straight to `Ready`).
    pub fn has_token(&self) -> bool {
        self.token_file.is_file()
    }
}

#[cfg(test)]
mod tests;

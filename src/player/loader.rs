//! Locating and loading libmpv at runtime.
//!
//! The executable has no link-time dependency on libmpv. [`load`] walks the
//! search order of the design spec (phase D3 adds the embedded copy between the
//! override and the bundled copy), records every attempt, and returns a
//! [`Libmpv`]: the table of function pointers together with the library they
//! were resolved from.
//!
//! A loaded libmpv is never unloaded. `dlclose` of libmpv segfaults when it
//! runs on a thread other than the main thread (reproduced with a 6-line C
//! program on Fedora 42, libmpv 2.5), and the pointers must stay valid for
//! the render context and the event thread anyway. The mapping lives until the
//! process exits.

use std::ffi::{OsString, c_ulong};
use std::fmt;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use libloading::Library;

use super::sys::MpvApi;

/// Environment variable holding an absolute path of a libmpv to use first.
pub const ENV_OVERRIDE: &str = "EZVIZ_LIBMPV";

/// The only supported `mpv_client_api_version() >> 16` (mpv 0.35 or newer).
pub const SUPPORTED_MAJOR: u32 = 2;

/// Library names handed to the platform loader as they are (spec: "System names").
const SYSTEM_NAMES: [&str; 6] = [
    "libmpv.so.2",
    "libmpv.so",
    "libmpv.2.dylib",
    "libmpv.dylib",
    "libmpv-2.dll",
    "mpv-2.dll",
];

/// A loaded libmpv, shared by everything that calls into it (the `Mpv` handle,
/// the render context).
pub struct Libmpv {
    api: MpvApi,
    path: PathBuf,
    version: u32,
    // Never dropped, see the module documentation: the function pointers in
    // `api` stay valid for the life of the process.
    _library: ManuallyDrop<Library>,
}

impl Libmpv {
    /// The resolved function table.
    pub fn api(&self) -> &MpvApi {
        &self.api
    }

    /// The path or library name that was loaded.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Major part of `mpv_client_api_version()`.
    pub fn major(&self) -> u32 {
        self.version >> 16
    }

    /// Minor part of `mpv_client_api_version()`.
    pub fn minor(&self) -> u32 {
        self.version & 0xffff
    }
}

impl fmt::Debug for Libmpv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Libmpv({}, client API {}.{})",
            self.path.display(),
            self.major(),
            self.minor()
        )
    }
}

/// One failed attempt to load a candidate.
#[derive(Debug, Clone)]
pub struct Attempt {
    pub path: PathBuf,
    pub reason: String,
}

/// Nothing could be loaded; lists every attempted path with its reason.
#[derive(Debug, Clone)]
pub struct LoadError {
    pub attempts: Vec<Attempt>,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "libmpv could not be loaded; attempted:")?;
        for attempt in &self.attempts {
            write!(f, "\n  {}: {}", attempt.path.display(), attempt.reason)?;
        }
        Ok(())
    }
}

impl std::error::Error for LoadError {}

/// Where to look for libmpv besides the system names.
#[derive(Debug, Clone, Default)]
pub struct SearchEnv {
    /// Value of `EZVIZ_LIBMPV`.
    pub override_path: Option<OsString>,
    /// Value of `APPDIR` (set inside an AppImage).
    pub appdir: Option<OsString>,
    /// Directory of the running executable.
    pub exe_dir: Option<PathBuf>,
}

impl SearchEnv {
    /// Reads the process environment and the executable location.
    pub fn from_process() -> Self {
        Self {
            override_path: std::env::var_os(ENV_OVERRIDE),
            appdir: std::env::var_os("APPDIR"),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf)),
        }
    }
}

/// The candidates in search order: override, bundled copy, system names.
/// An empty override counts as unset.
pub fn candidates(env: &SearchEnv) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(path) = env.override_path.as_deref().filter(|p| !p.is_empty()) {
        out.push(PathBuf::from(path));
    }
    if cfg!(target_os = "linux")
        && let Some(appdir) = env.appdir.as_deref().filter(|p| !p.is_empty())
    {
        out.push(Path::new(appdir).join("usr/lib/libmpv.so.2"));
    }
    if let Some(exe_dir) = &env.exe_dir {
        if cfg!(target_os = "macos") {
            out.push(exe_dir.join("../Frameworks/libmpv.2.dylib"));
        }
        if cfg!(target_os = "windows") {
            out.push(exe_dir.join("libmpv-2.dll"));
        }
    }
    out.extend(SYSTEM_NAMES.iter().map(PathBuf::from));
    out
}

/// [`candidates`] for the current process.
pub fn candidate_paths() -> Vec<PathBuf> {
    candidates(&SearchEnv::from_process())
}

/// Accepts only `mpv_client_api_version()` values whose major part is
/// [`SUPPORTED_MAJOR`].
fn check_version(version: u32) -> Result<(), String> {
    let major = version >> 16;
    if major == SUPPORTED_MAJOR {
        Ok(())
    } else {
        Err(format!(
            "unsupported libmpv client API {major}.{} (need {SUPPORTED_MAJOR}.x, mpv 0.35 or newer)",
            version & 0xffff
        ))
    }
}

macro_rules! resolve {
    ($library:expr, $name:literal) => {{
        // SAFETY: the symbol is looked up by its documented C name and copied
        // out as a plain function pointer of the exact type declared in
        // `MpvApi` (inferred from the struct field it initialises).
        let symbol = unsafe { $library.get(concat!($name, "\0").as_bytes()) }
            .map_err(|e| format!("missing symbol {}: {e}", $name))?;
        *symbol
    }};
}

fn resolve_api(library: &Library) -> Result<MpvApi, String> {
    Ok(MpvApi {
        client_api_version: resolve!(library, "mpv_client_api_version"),
        create: resolve!(library, "mpv_create"),
        initialize: resolve!(library, "mpv_initialize"),
        terminate_destroy: resolve!(library, "mpv_terminate_destroy"),
        set_option_string: resolve!(library, "mpv_set_option_string"),
        set_property_string: resolve!(library, "mpv_set_property_string"),
        command: resolve!(library, "mpv_command"),
        observe_property: resolve!(library, "mpv_observe_property"),
        wait_event: resolve!(library, "mpv_wait_event"),
        wakeup: resolve!(library, "mpv_wakeup"),
        free: resolve!(library, "mpv_free"),
        error_string: resolve!(library, "mpv_error_string"),
        render_context_create: resolve!(library, "mpv_render_context_create"),
        render_context_render: resolve!(library, "mpv_render_context_render"),
        render_context_set_update_callback: resolve!(
            library,
            "mpv_render_context_set_update_callback"
        ),
        render_context_update: resolve!(library, "mpv_render_context_update"),
        render_context_free: resolve!(library, "mpv_render_context_free"),
    })
}

/// Loads exactly one candidate. The error is a human-readable reason.
pub fn load_from(path: &Path) -> Result<Arc<Libmpv>, String> {
    // SAFETY: loading a shared library runs its initialisers. libmpv is a
    // well-behaved library, and the path comes from the fixed search order
    // (or from the user's own EZVIZ_LIBMPV).
    //
    // Wrapped at once: libmpv must never be `dlclose`d (R5), and that includes
    // the error paths below (missing symbol, wrong major version).
    let library = ManuallyDrop::new(unsafe { Library::new(path) }.map_err(|e| e.to_string())?);
    let api = resolve_api(&library)?;
    // SAFETY: `client_api_version` was just resolved from this library, takes
    // no arguments and has no preconditions.
    let raw: c_ulong = unsafe { (api.client_api_version)() };
    // The version is `(major << 16) | minor`; 32 bits are enough on every platform.
    let version = raw as u32;
    check_version(version)?;
    Ok(Arc::new(Libmpv {
        api,
        path: path.to_path_buf(),
        version,
        _library: library,
    }))
}

/// Tries the candidates in order; the first that loads and passes the version
/// gate wins. Every failure is recorded in the error and logged.
pub fn load_first(candidates: &[PathBuf]) -> Result<Arc<Libmpv>, LoadError> {
    let mut attempts = Vec::with_capacity(candidates.len());
    for path in candidates {
        match load_from(path) {
            Ok(lib) => {
                tracing::info!(path = %path.display(), "loaded {lib:?}");
                return Ok(lib);
            }
            Err(reason) => {
                tracing::debug!(path = %path.display(), %reason, "libmpv candidate rejected");
                attempts.push(Attempt {
                    path: path.clone(),
                    reason,
                });
            }
        }
    }
    Err(LoadError { attempts })
}

/// Loads libmpv following the search order.
pub fn load() -> Result<Arc<Libmpv>, LoadError> {
    load_first(&candidate_paths())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(override_path: Option<&str>, appdir: Option<&str>, exe_dir: Option<&str>) -> SearchEnv {
        SearchEnv {
            override_path: override_path.map(OsString::from),
            appdir: appdir.map(OsString::from),
            exe_dir: exe_dir.map(PathBuf::from),
        }
    }

    #[test]
    fn override_comes_first_and_an_empty_override_is_ignored() {
        let with = candidates(&env(Some("/opt/mpv/libmpv.so.2"), None, None));
        assert_eq!(with[0], PathBuf::from("/opt/mpv/libmpv.so.2"));
        assert_eq!(with.len(), SYSTEM_NAMES.len() + 1);

        let empty = candidates(&env(Some(""), None, None));
        assert_eq!(empty, SYSTEM_NAMES.map(PathBuf::from).to_vec());
    }

    #[test]
    fn system_names_close_the_list_in_spec_order() {
        let list = candidates(&env(None, None, None));
        let expected: Vec<PathBuf> = [
            "libmpv.so.2",
            "libmpv.so",
            "libmpv.2.dylib",
            "libmpv.dylib",
            "libmpv-2.dll",
            "mpv-2.dll",
        ]
        .map(PathBuf::from)
        .to_vec();
        assert_eq!(list[list.len() - 6..], expected[..]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn appimage_copy_sits_between_the_override_and_the_system_names() {
        let list = candidates(&env(Some("/x/libmpv.so.2"), Some("/tmp/.mount_app"), None));
        assert_eq!(list[0], PathBuf::from("/x/libmpv.so.2"));
        assert_eq!(
            list[1],
            PathBuf::from("/tmp/.mount_app/usr/lib/libmpv.so.2")
        );
        assert_eq!(list[2], PathBuf::from("libmpv.so.2"));
    }

    #[test]
    fn version_gate_accepts_only_major_2() {
        assert!(check_version(2 << 16).is_ok());
        assert!(check_version((2 << 16) | 5).is_ok());
        let old = check_version((1 << 16) | 109).unwrap_err();
        assert!(old.contains("1.109"), "{old}");
        assert!(check_version(3 << 16).is_err());
    }

    #[test]
    fn missing_library_error_lists_every_attempted_path() {
        let missing = [
            PathBuf::from("/nonexistent/one/libmpv.so.2"),
            PathBuf::from("/nonexistent/two/libmpv.so.2"),
            PathBuf::from("no-such-library-name.so"),
        ];
        let err = load_first(&missing).unwrap_err();
        assert_eq!(err.attempts.len(), 3);
        let text = err.to_string();
        for path in &missing {
            assert!(text.contains(&path.display().to_string()), "{text}");
        }
    }

    #[test]
    fn bogus_override_is_tried_first_and_reported() {
        let bogus = "/nonexistent/override/libmpv.so.2";
        let list = candidates(&env(Some(bogus), None, None));
        assert_eq!(list[0], PathBuf::from(bogus));

        let err = load_first(&list[..1]).unwrap_err();
        assert_eq!(err.attempts[0].path, PathBuf::from(bogus));
        assert!(err.to_string().contains(bogus));
    }

    #[test]
    fn a_file_that_is_not_a_library_is_rejected_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("libmpv.so.2");
        std::fs::write(&fake, b"this is not an ELF file").unwrap();
        let err = load_first(std::slice::from_ref(&fake)).unwrap_err();
        assert!(!err.attempts[0].reason.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_library_without_mpv_symbols_names_the_missing_symbol() {
        let reason = load_from(Path::new("libc.so.6")).unwrap_err();
        assert!(reason.contains("mpv_client_api_version"), "{reason}");
    }

    #[cfg(target_os = "linux")]
    fn probe_opens(name: &str) -> bool {
        // SAFETY: plain system libraries with benign initialisers; opened and
        // closed again so the real test starts from an unmapped state.
        unsafe { Library::new(name) }.is_ok_and(|library| library.close().is_ok())
    }

    /// A candidate that opens but fails the symbol check must stay mapped:
    /// dropping the `Library` would `dlclose` it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_rejected_library_is_never_unloaded() {
        fn mapped(name: &str) -> bool {
            std::fs::read_to_string("/proc/self/maps")
                .map(|maps| maps.lines().any(|line| line.contains(name)))
                .unwrap_or(false)
        }
        // Pick a system library nothing else in this process has loaded.
        let Some(name) = ["libz.so.1", "libresolv.so.2", "libanl.so.1", "libutil.so.1"]
            .into_iter()
            .find(|name| !mapped(name) && probe_opens(name))
        else {
            eprintln!("SKIPPED a_rejected_library_is_never_unloaded: no probe library");
            return;
        };
        assert!(!mapped(name), "probe library must start unmapped");
        let reason = load_from(Path::new(name)).unwrap_err();
        assert!(reason.contains("mpv_client_api_version"), "{reason}");
        assert!(mapped(name), "{name} was dlclosed after a failed load");
    }

    #[test]
    fn real_libmpv_loads_and_reports_major_2() {
        let lib = match load() {
            Ok(lib) => lib,
            Err(err) => {
                eprintln!("SKIPPED real_libmpv_loads_and_reports_major_2: {err}");
                return;
            }
        };
        assert_eq!(lib.major(), SUPPORTED_MAJOR);
        eprintln!("loaded {lib:?}");
    }
}

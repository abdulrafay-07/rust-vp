//! A thin, safe layer over libmpv, loaded at run time from `libmpv-2.dll`.
//!
//! We do not link libmpv at build time (no `libmpv2` crate, no `mpv.lib`): the DLL is opened with
//! `libloading` when the player starts. A missing DLL therefore becomes a normal
//! [`PlayerError::LibMpvMissing`] instead of a crash at program start, and the build needs no
//! import library.
//!
//! The function signatures below are copied from mpv's `client.h` (client API 2.x). Only what the
//! player uses today is declared here; the rest of the API (properties, events, the OpenGL render
//! context) is added in the pull requests that need it.

use std::ffi::{CStr, CString, c_char, c_int, c_ulong};
use std::path::{Path, PathBuf};

use libloading::Library;

use crate::PlayerError;

/// File name of libmpv, looked up in the program's own folder only.
pub(crate) const DLL_NAME: &str = "libmpv-2.dll";

/// The client API major version this code is written against (`MPV_MAKE_VERSION(2, x)`).
const API_MAJOR: c_ulong = 2;

/// Options that must be accepted, or the player cannot work.
const REQUIRED_OPTIONS: &[(&str, &str)] = &[
    // Draw through the render API (our OpenGL context) instead of opening mpv's own window.
    ("vo", "libmpv"),
    // Let the volume go to 150 %, as the contract in CONTEXT.md section 4 promises.
    ("volume-max", "150"),
];

/// Options that are nice to have. A libmpv build that lacks one is still usable, so a refusal is
/// ignored on purpose.
const OPTIONAL_OPTIONS: &[(&str, &str)] = &[
    ("config", "no"),                 // ignore the user's own mpv.conf: same behaviour everywhere
    ("terminal", "no"),               // nothing on a console
    ("idle", "yes"),                  // stay alive with no file loaded
    ("keep-open", "yes"),             // stay on the last frame at the end of a file
    ("hwdec", "auto-safe"),           // hardware decoding where it is known to work
    ("input-default-bindings", "no"), // our UI handles the keyboard, not mpv
    ("input-vo-keyboard", "no"),
    ("osc", "no"), // our UI draws the controls
    ("ytdl", "no"), // never start youtube-dl or yt-dlp
];

/// mpv's opaque handle (`mpv_handle`).
#[repr(C)]
pub(crate) struct MpvHandle {
    _private: [u8; 0],
}

type ClientApiVersionFn = unsafe extern "C" fn() -> c_ulong;
type ErrorStringFn = unsafe extern "C" fn(c_int) -> *const c_char;
type CreateFn = unsafe extern "C" fn() -> *mut MpvHandle;
type InitializeFn = unsafe extern "C" fn(*mut MpvHandle) -> c_int;
type TerminateDestroyFn = unsafe extern "C" fn(*mut MpvHandle);
type SetOptionStringFn = unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;

/// The functions we call, plus the library that keeps them valid.
struct Api {
    client_api_version: ClientApiVersionFn,
    error_string: ErrorStringFn,
    create: CreateFn,
    initialize: InitializeFn,
    terminate_destroy: TerminateDestroyFn,
    set_option_string: SetOptionStringFn,
    // Keeps the DLL loaded for as long as the function pointers above can be called. It is the
    // last field so it is dropped last.
    _lib: Library,
}

/// Looks up one function in `lib`. `T` must be the function pointer type that matches the C
/// signature of `name` in `client.h`.
fn symbol<T: Copy>(lib: &Library, name: &str) -> Result<T, PlayerError> {
    let mut bytes = Vec::with_capacity(name.len() + 1);
    bytes.extend_from_slice(name.as_bytes());
    bytes.push(0);
    // SAFETY: every call site picks `T` to match the C signature of `name` in client.h. The copied
    // pointer is only called while `lib` stays loaded, which `Api::_lib` guarantees.
    let found = unsafe { lib.get::<T>(&bytes) }.map_err(|e| {
        PlayerError::Mpv(format!(
            "{DLL_NAME} has no function {name} (is it the right version?): {e}"
        ))
    })?;
    Ok(*found)
}

impl Api {
    fn load(path: &Path) -> Result<Self, PlayerError> {
        if !path.is_file() {
            return Err(PlayerError::LibMpvMissing);
        }
        // SAFETY: loading a DLL runs its start-up code. This is the libmpv build pinned in
        // docs/status/claude-a.md, opened by full path from the program's own folder.
        let lib = unsafe { Library::new(path) }.map_err(|e| {
            PlayerError::Mpv(format!("could not load {}: {e}", path.display()))
        })?;
        Ok(Self {
            client_api_version: symbol(&lib, "mpv_client_api_version")?,
            error_string: symbol(&lib, "mpv_error_string")?,
            create: symbol(&lib, "mpv_create")?,
            initialize: symbol(&lib, "mpv_initialize")?,
            terminate_destroy: symbol(&lib, "mpv_terminate_destroy")?,
            set_option_string: symbol(&lib, "mpv_set_option_string")?,
            _lib: lib,
        })
    }
}

/// An initialised libmpv instance. The raw handle makes it neither `Send` nor `Sync`.
pub(crate) struct Mpv {
    api: Api,
    handle: *mut MpvHandle,
}

/// Where libmpv is expected: next to the running program.
pub(crate) fn dll_next_to_exe() -> Result<PathBuf, PlayerError> {
    let exe = std::env::current_exe()
        .map_err(|e| PlayerError::Mpv(format!("cannot find the program's own folder: {e}")))?;
    let dir = exe
        .parent()
        .ok_or_else(|| PlayerError::Mpv("the program has no folder".to_owned()))?;
    Ok(dir.join(DLL_NAME))
}

/// Turns text into a C string; text with a NUL byte in it is refused rather than cut short.
fn c_string(text: &str) -> Result<CString, PlayerError> {
    CString::new(text)
        .map_err(|_| PlayerError::Mpv(format!("text for libmpv contains a NUL byte: {text:?}")))
}

impl Mpv {
    /// Loads libmpv from `dll`, creates an instance and starts it with our options.
    pub(crate) fn new(dll: &Path) -> Result<Self, PlayerError> {
        let api = Api::load(dll)?;

        // SAFETY: a plain call into the loaded library, no arguments.
        let version = unsafe { (api.client_api_version)() };
        if version >> 16 != API_MAJOR {
            return Err(PlayerError::Mpv(format!(
                "{DLL_NAME} speaks client API {}.{}, this program needs {API_MAJOR}.x",
                version >> 16,
                version & 0xffff
            )));
        }

        // SAFETY: a plain call into the loaded library, no arguments.
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err(PlayerError::Mpv("libmpv could not create a player".to_owned()));
        }
        // From here on, dropping `mpv` destroys the handle, whatever fails next.
        let mpv = Self { api, handle };

        for (name, value) in REQUIRED_OPTIONS {
            mpv.set_option(name, value)?;
        }
        for (name, value) in OPTIONAL_OPTIONS {
            // Ignored on purpose, see OPTIONAL_OPTIONS.
            let _ = mpv.set_option(name, value);
        }

        // SAFETY: `handle` is a live handle from mpv_create that has not been initialised yet.
        let rc = unsafe { (mpv.api.initialize)(mpv.handle) };
        mpv.check(rc)?;
        Ok(mpv)
    }

    /// Sets an option. Options only work before initialisation.
    fn set_option(&self, name: &str, value: &str) -> Result<(), PlayerError> {
        let name = c_string(name)?;
        let value = c_string(value)?;
        // SAFETY: `handle` is live, and both strings are NUL-terminated and outlive the call.
        let rc = unsafe { (self.api.set_option_string)(self.handle, name.as_ptr(), value.as_ptr()) };
        self.check(rc)
    }

    /// Turns a negative mpv return code into an error with mpv's own description.
    fn check(&self, rc: c_int) -> Result<(), PlayerError> {
        if rc >= 0 {
            return Ok(());
        }
        // SAFETY: mpv_error_string accepts any code and returns a static string.
        let text = unsafe { (self.api.error_string)(rc) };
        if text.is_null() {
            return Err(PlayerError::Mpv(format!("libmpv error {rc}")));
        }
        // SAFETY: `text` is non-null and points to a static NUL-terminated string.
        let text = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
        Err(PlayerError::Mpv(format!("{text} (libmpv error {rc})")))
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        // SAFETY: `handle` came from mpv_create and is destroyed exactly once, here.
        unsafe { (self.api.terminate_destroy)(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_dll_is_reported_as_libmpv_missing() {
        let err = Mpv::new(Path::new("no-such-folder").join(DLL_NAME).as_path()).err();
        assert_eq!(err, Some(PlayerError::LibMpvMissing));
    }

    #[test]
    fn a_file_that_is_not_a_dll_is_an_error_not_a_crash() {
        let fake = std::env::temp_dir().join(format!("rust-vp-fake-{}.dll", std::process::id()));
        std::fs::write(&fake, b"this is not a dll").expect("write the fake dll");
        let err = Mpv::new(&fake).err();
        std::fs::remove_file(&fake).expect("remove the fake dll");
        assert!(matches!(err, Some(PlayerError::Mpv(_))), "got {err:?}");
    }

    #[test]
    fn the_dll_is_looked_up_next_to_the_program() {
        let dll = dll_next_to_exe().expect("the test program has a folder");
        let exe = std::env::current_exe().expect("the test program has a path");
        assert_eq!(dll.file_name().and_then(|n| n.to_str()), Some(DLL_NAME));
        assert_eq!(dll.parent(), exe.parent());
    }

    #[test]
    fn text_with_a_nul_byte_is_refused() {
        assert!(c_string("volume-max").is_ok());
        assert!(matches!(c_string("bad\0text"), Err(PlayerError::Mpv(_))));
    }

    /// Needs the real DLL: set `RUST_VP_TEST_LIBMPV` to its full path and run with `--ignored`.
    #[test]
    #[ignore = "needs libmpv-2.dll; set RUST_VP_TEST_LIBMPV to its path"]
    fn the_real_libmpv_starts_and_stops() {
        let dll = std::env::var_os("RUST_VP_TEST_LIBMPV").expect("RUST_VP_TEST_LIBMPV is set");
        let mpv = Mpv::new(Path::new(&dll)).expect("libmpv starts");
        drop(mpv);
    }
}

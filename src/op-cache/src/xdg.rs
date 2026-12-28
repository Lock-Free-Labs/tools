//! The one rule for the base directories of op-cache.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The base directory that `configured` names, or `below_home` in `home`.
///
/// `configured` is the value of an XDG variable, for example
/// `XDG_STATE_HOME`. It wins when it is set, not empty, and an absolute path.
/// Otherwise the result is `below_home` in `home`, when `home` is set and not
/// empty. Otherwise there is no base directory, and the result is `None`.
///
/// This function is pure: it never reads the process environment.
pub(crate) fn base_directory(
    configured: Option<&OsStr>,
    home: Option<&OsStr>,
    below_home: &str,
) -> Option<PathBuf> {
    match configured.map(Path::new) {
        Some(directory) if directory.is_absolute() => Some(directory.to_path_buf()),
        _ => home
            .filter(|value| !value.is_empty())
            .map(|home| Path::new(home).join(below_home)),
    }
}

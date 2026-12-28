//! Helpers that more than one integration test file of `crap` uses.

/// Whether `field` is a fork id that `crap` generated: a UUID v4 in the
/// lowercase, hyphenated `8-4-4-4-12` form that `claude --session-id` takes.
pub fn is_generated_fork_id(field: &str) -> bool {
    uuid::Uuid::try_parse(field).is_ok_and(|id| {
        id.get_version() == Some(uuid::Version::Random) && id.hyphenated().to_string() == field
    })
}

/// Builds a `Command` for the real `crap` binary with a hermetic environment.
///
/// The command inherits the environment of the test run, except that every
/// variable whose name starts with `XDG_` is removed, and `HOME` is `home`.
/// `crap` writes its fork log under the data directory of the user. On Linux
/// that directory comes from `XDG_DATA_HOME`, so an inherited value would send
/// the log of a test into the real data directory. The function strips by
/// prefix, so a variable that the XDG standard adds later is stripped too.
pub fn crap_command(home: &std::path::Path) -> std::process::Command {
    let mut command = childenv::fixture_command(env!("CARGO_BIN_EXE_crap"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("XDG_") {
            command.env_remove(name);
        }
    }
    command.env("HOME", home);
    command
}

/// Directories that are sealed with mode 0o000 until the guard drops.
#[cfg(unix)]
pub struct Sealed(Vec<std::path::PathBuf>);

#[cfg(unix)]
impl Sealed {
    /// Seals `dirs`. It returns `None` and restores them when this process can
    /// read through the seal, for example under root.
    pub fn new(dirs: &[std::path::PathBuf]) -> Option<Self> {
        let sealed = Self(dirs.to_vec());
        for dir in dirs {
            set_mode(dir, 0o000);
            if std::fs::metadata(dir.join("probe")).err().map(|e| e.kind())
                != Some(std::io::ErrorKind::PermissionDenied)
            {
                return None;
            }
        }
        Some(sealed)
    }
}

#[cfg(unix)]
impl Drop for Sealed {
    fn drop(&mut self) {
        for dir in &self.0 {
            set_mode(dir, 0o755);
        }
    }
}

/// Sets the permission bits of `dir`.
#[cfg(unix)]
fn set_mode(dir: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
}

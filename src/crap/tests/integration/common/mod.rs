//! Helpers that more than one integration test file of `crap` uses.

/// Whether `field` is a fork id that `crap` generated: a UUID v4 in the
/// lowercase, hyphenated `8-4-4-4-12` form that `claude --session-id` takes.
pub fn is_generated_fork_id(field: &str) -> bool {
    uuid::Uuid::try_parse(field).is_ok_and(|id| {
        id.get_version() == Some(uuid::Version::Random) && id.hyphenated().to_string() == field
    })
}

/// The `TZ` of each run of the binary: UTC-5, with no daylight saving time.
/// The zone of the machine must not change the text of a test, and the zone is
/// not UTC, thus a text in UTC cannot pass.
const LOCAL_ZONE: &str = "EST5";

/// Builds a `Command` for the real `crap` binary with a hermetic environment.
///
/// The command inherits the environment of the test run, except that every
/// variable whose name starts with `XDG_` is removed, and `HOME` is `home`.
/// `crap` writes its fork log under the data directory of the user. On Linux
/// that directory comes from `XDG_DATA_HOME`, so an inherited value would send
/// the log of a test into the real data directory. The function strips by
/// prefix, so a variable that the XDG standard adds later is stripped too.
/// `TZ` is [`LOCAL_ZONE`], thus the zone of the machine does not change a text.
pub fn crap_command(home: &std::path::Path) -> std::process::Command {
    let mut command = childenv::fixture_command(env!("CARGO_BIN_EXE_crap"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("XDG_") {
            command.env_remove(name);
        }
    }
    command.env("HOME", home).env("TZ", LOCAL_ZONE);
    command
}

/// Directories and files that are sealed with mode 0o000 until the guard drops.
#[cfg(unix)]
pub struct Sealed(Vec<std::path::PathBuf>);

#[cfg(unix)]
impl Sealed {
    /// Seals `paths`. It returns `None` and restores them when this process can
    /// read through a seal, for example under root.
    pub fn new(paths: &[std::path::PathBuf]) -> Option<Self> {
        let sealed = Self(paths.to_vec());
        for path in paths {
            set_mode(path, 0o000);
            if !is_refused(path) {
                return None;
            }
        }
        Some(sealed)
    }
}

/// Whether the system refuses this process the sealed `path`. For a directory,
/// the probe looks up a name in it. For a file, the probe opens the file.
#[cfg(unix)]
fn is_refused(path: &std::path::Path) -> bool {
    let probe = if path.is_dir() {
        std::fs::metadata(path.join("probe")).map(drop)
    } else {
        std::fs::File::open(path).map(drop)
    };
    probe.err().map(|e| e.kind()) == Some(std::io::ErrorKind::PermissionDenied)
}

#[cfg(unix)]
impl Drop for Sealed {
    fn drop(&mut self) {
        for path in &self.0 {
            let mode = if path.is_dir() { 0o755 } else { 0o644 };
            set_mode(path, mode);
        }
    }
}

/// Sets the permission bits of `path`.
#[cfg(unix)]
fn set_mode(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

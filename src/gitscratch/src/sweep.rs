//! The sweep of scratch worktrees that a signal left behind.
//!
//! A signal stops a process with no `Drop`, so [`Scratch`](crate::scratch::Scratch)
//! cannot remove its worktree. The worktree stays registered in the repository
//! of the developer, and its folder stays in the temporary directory. Each new
//! scratch worktree removes such a leftover before it starts.
//!
//! Each scratch directory holds a marker file that names the process that made
//! it. The sweep looks only at a linked worktree with the name `worktree`. It
//! reads the marker only in a private folder: a real folder of the same user,
//! with no write permission for the group or for other users. It removes a
//! leftover only when the name is correct, the folder is private, the marker is
//! valid, and the process is proven dead. Each other case keeps the entry.
//!
//! The sweep never runs `git worktree prune`. Pruning is repo-wide, and it
//! deletes the state of a worktree whose folder is only missing for now, for
//! example on an unmounted drive.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use crate::git::{path_from_git, Git};

/// The name of the marker file in the root of a scratch directory.
const MARKER_FILE: &str = "owner";

/// The name of the linked worktree in the root of a scratch directory.
pub(crate) const WORKTREE_DIR: &str = "worktree";

/// The first line of a marker. It names the format and its version.
const MARKER_FORMAT_LINE: &str = "gitscratch-owner 1";

/// The prefix of the second line of a marker. The PID follows it.
const MARKER_PID_PREFIX: &str = "pid ";

/// The largest marker that the sweep reads, in bytes. A bigger file is not a
/// marker.
const MARKER_READ_CAP: u64 = 64;

/// The prefix of the field that starts a record of `git worktree list`.
const WORKTREE_FIELD_PREFIX: &[u8] = b"worktree ";

/// The mode of a scratch directory. Only its user can read it or write into
/// it.
#[cfg(unix)]
const PRIVATE_DIR_MODE: u32 = 0o700;

/// Make the folder of a new scratch worktree. On Unix, its mode is 0700 with
/// each umask, thus a different user cannot put a file into it.
///
/// # Errors
///
/// Returns the error of the creation.
pub(crate) fn private_dir() -> std::io::Result<TempDir> {
    #[cfg_attr(
        not(unix),
        expect(unused_mut, reason = "only Unix sets the permissions")
    )]
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(PRIVATE_DIR_MODE));
    }
    builder.tempdir()
}

/// The permission bits that let the group or other users write into a folder.
#[cfg(unix)]
const SHARED_WRITE_BITS: u32 = 0o022;

/// Tell if `root` is a private folder of the user `uid`: a real folder and not
/// a symlink, owned by `uid`, with no write permission for the group or for
/// other users. An error of the read gives `false`.
///
/// The sweep asks this before it reads a file in `root`. A different user can
/// put a forged marker or a FIFO into a folder that is not private.
#[cfg(unix)]
fn is_private_to(root: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;

    std::fs::symlink_metadata(root).is_ok_and(|metadata| {
        metadata.is_dir() && metadata.uid() == uid && metadata.mode() & SHARED_WRITE_BITS == 0
    })
}

/// Tell if `root` is a private folder. This platform has no check, thus the
/// answer is always `false` and the sweep keeps each entry.
#[cfg(not(unix))]
fn is_private_to(_root: &Path, _uid: u32) -> bool {
    false
}

/// The user ID of the owner of `folder`. An error of the read gives `None`.
#[cfg(unix)]
fn owner_of(folder: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;

    std::fs::symlink_metadata(folder)
        .ok()
        .map(|metadata| metadata.uid())
}

/// The user ID of the owner of `folder`. This platform has no user ID, thus the
/// answer is always `None` and the sweep does nothing.
#[cfg(not(unix))]
fn owner_of(_folder: &Path) -> Option<u32> {
    None
}

/// Write the marker of this process into `root`.
///
/// # Errors
///
/// Returns the error of the write.
pub(crate) fn write_marker(root: &Path) -> std::io::Result<()> {
    std::fs::write(
        root.join(MARKER_FILE),
        format!(
            "{MARKER_FORMAT_LINE}\n{MARKER_PID_PREFIX}{}\n",
            std::process::id()
        ),
    )
}

/// Read the linked worktrees from the output of `git worktree list --porcelain -z`.
///
/// Under `-z`, each field is one line and a NUL ends it. A record starts with
/// the field `worktree <path>`. The first record is the main worktree, and this
/// function leaves it out.
fn linked_worktrees(listing: &[u8]) -> Vec<PathBuf> {
    listing
        .split(|&byte| byte == 0)
        .filter_map(|field| field.strip_prefix(WORKTREE_FIELD_PREFIX))
        .skip(1)
        .map(|path| path_from_git(path.to_vec()))
        .collect()
}

/// Read the PID from the contents of a marker. A marker is valid only when it
/// is exactly `gitscratch-owner 1\npid <digits>\n` and the digits are a PID in
/// `1..=i32::MAX`.
fn parse_marker(contents: &[u8]) -> Option<i32> {
    let text = std::str::from_utf8(contents).ok()?;
    let rest = text.strip_prefix(MARKER_FORMAT_LINE)?.strip_prefix('\n')?;
    let digits = rest.strip_prefix(MARKER_PID_PREFIX)?.strip_suffix('\n')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i32>().ok().filter(|&pid| pid >= 1)
}

/// Read the marker of the scratch directory `root`. It gives `None` when the
/// file is missing, unreadable, too big, or not valid.
fn read_marker(root: &Path) -> Option<i32> {
    let file = std::fs::File::open(root.join(MARKER_FILE)).ok()?;
    let mut contents = Vec::new();
    file.take(MARKER_READ_CAP + 1)
        .read_to_end(&mut contents)
        .ok()?;
    if contents.len() as u64 > MARKER_READ_CAP {
        return None;
    }
    parse_marker(&contents)
}

/// Tell if the process `pid` is proven dead.
///
/// Only the error `ESRCH` of `kill(pid, 0)` proves it. Success means the
/// process is alive. `EPERM` means a process of another user is alive. Each
/// other error leaves the answer open, and the answer is then "not proven".
#[cfg(unix)]
fn is_proven_dead(pid: i32) -> bool {
    // SAFETY: `kill` with signal 0 sends no signal. It only checks that the
    // process exists. It reads no memory of this program.
    #[expect(unsafe_code, reason = "kill(pid, 0) has no safe wrapper in std")]
    let result = unsafe { libc::kill(pid, 0) };
    result == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// Tell if the process `pid` is proven dead. This platform has no check, thus
/// the answer is always "not proven" and the sweep keeps each entry.
#[cfg(not(unix))]
fn is_proven_dead(_pid: i32) -> bool {
    false
}

/// Remove each scratch worktree of the repository that a dead process left.
///
/// `repo_git` is a runner rooted in the repository. `own_root` is the folder of
/// the new scratch of this run. This process made it just now, thus its owner
/// is the user of this run. An entry goes only when its name is `worktree`, the
/// folder above it is private, its marker is valid, and its process is proven
/// dead. The sweep reads no file in a folder that is not private. The folder
/// goes only when git removed the worktree. This function ignores each failure,
/// and it never fails a replay.
pub(crate) fn sweep(repo_git: &Git, own_root: &Path) {
    let Some(uid) = owner_of(own_root) else {
        return;
    };
    let Ok(listing) = repo_git.verbatim("worktree", &["list", "--porcelain", "-z"]) else {
        return;
    };
    for entry in linked_worktrees(&listing) {
        if entry.file_name() != Some(OsStr::new(WORKTREE_DIR)) {
            continue;
        }
        let Some(root) = entry.parent() else {
            continue;
        };
        if !is_private_to(root, uid) {
            continue;
        }
        let Some(pid) = read_marker(root) else {
            continue;
        };
        if !is_proven_dead(pid) {
            continue;
        }
        let Some(entry_arg) = entry.to_str() else {
            continue;
        };
        let removed = repo_git
            .try_run("worktree", &["remove", "--force", entry_arg])
            .is_ok_and(|output| output.success);
        if removed {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Set the mode of `path`. The umask has no effect on it.
    fn set_mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .expect("set the mode");
    }

    /// A new folder of mode `mode`, and the user ID of its owner.
    fn folder_of_mode(mode: u32) -> (TempDir, u32) {
        let folder = TempDir::new().expect("make a folder");
        set_mode(folder.path(), mode);
        let uid = owner_of(folder.path()).expect("read the owner");
        (folder, uid)
    }

    #[test]
    fn a_folder_of_mode_0700_is_private_to_its_owner() {
        let (folder, uid) = folder_of_mode(0o700);

        assert!(is_private_to(folder.path(), uid));
    }

    #[test]
    fn a_folder_is_not_private_to_a_different_user() {
        let (folder, uid) = folder_of_mode(0o700);

        assert!(!is_private_to(folder.path(), uid.wrapping_add(1)));
    }

    #[test]
    fn a_regular_file_is_not_a_private_folder() {
        let (folder, uid) = folder_of_mode(0o700);
        let file = folder.path().join("file");
        std::fs::write(&file, "").expect("write the file");
        set_mode(&file, 0o600);

        assert!(!is_private_to(&file, uid));
    }

    #[test]
    fn a_symlink_to_a_private_folder_is_not_a_private_folder() {
        let (folder, uid) = folder_of_mode(0o700);
        let (links, _) = folder_of_mode(0o700);
        let link = links.path().join("link");
        std::os::unix::fs::symlink(folder.path(), &link).expect("make the symlink");

        assert!(!is_private_to(&link, uid));
    }

    #[test]
    fn only_a_write_permission_of_other_users_makes_a_folder_not_private() {
        for (mode, private) in [(0o720, false), (0o702, false), (0o755, true)] {
            let (folder, uid) = folder_of_mode(mode);

            assert_eq!(is_private_to(folder.path(), uid), private, "mode {mode:o}");
        }
    }
}

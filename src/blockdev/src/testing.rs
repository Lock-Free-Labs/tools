//! A tree of [`PATH`](crate::PATH) in a temporary directory, for the tests of each tool that reads
//! it.

use std::fs;
use std::path::Path;

use tempfile::TempDir;

use crate::{HARDWARE_LINK, IN_FLIGHT, STAT};

/// The path of [`PATH`](crate::PATH) relative to a root.
#[must_use]
pub fn directory() -> &'static str {
    crate::relative_path()
}

/// The path of the file `file` of the device `name`, relative to a root.
#[must_use]
pub fn path_of(name: &str, file: &str) -> String {
    format!("{}/{name}/{file}", directory())
}

/// A root directory that a test fills. The drop removes it.
#[derive(Debug)]
pub struct Tree {
    /// The root.
    root: TempDir,
}

impl Tree {
    /// Makes a root with an empty [`PATH`](crate::PATH).
    ///
    /// # Panics
    ///
    /// Panics when the system makes no directory.
    #[must_use]
    pub fn new() -> Self {
        let root = TempDir::new().expect("a temporary directory");
        fs::create_dir_all(root.path().join(directory())).expect("a directory");
        Self { root }
    }

    /// The root of the tree.
    #[must_use]
    pub fn root(&self) -> &Path {
        self.root.path()
    }

    /// Writes `text` to the file at `path`, which is relative to the root.
    ///
    /// # Panics
    ///
    /// Panics when the file cannot be written.
    pub fn write(&self, path: &str, text: &str) {
        let path = self.root().join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
        fs::write(path, text).expect("a file");
    }

    /// Removes the file at `path`, which is relative to the root.
    ///
    /// # Panics
    ///
    /// Panics when the file does not exist.
    pub fn remove(&self, path: &str) {
        fs::remove_file(self.root().join(path)).expect("the file goes away");
    }

    /// Writes the files of the device `name`, with its counters in units of 512
    /// bytes, 3 reads in flight, and 157 writes in flight.
    ///
    /// # Panics
    ///
    /// Panics when a file cannot be written.
    pub fn device(&self, name: &str, read: u64, written: u64) {
        self.write(
            &path_of(name, STAT),
            &format!(
                "     11       22 {read}       44       55       66 {written}       88        0\n"
            ),
        );
        self.write(&path_of(name, IN_FLIGHT), "        3      157\n");
    }

    /// Writes the files of a device with a `device` link. The target of the link does
    /// not exist in the tree.
    ///
    /// # Panics
    ///
    /// Panics when a file cannot be written, or when the device has its link already.
    #[cfg(unix)]
    pub fn disk(&self, name: &str, read: u64, written: u64) {
        self.device(name, read, written);
        let link = self.root().join(path_of(name, HARDWARE_LINK));
        std::os::unix::fs::symlink("../../../0000:01:00.0", link).expect("a link");
    }
}

impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}

//! A tree of `/proc` and `/sys/block` in a temporary directory, for the tests.

use std::fs;
use std::path::Path;

use tempfile::TempDir;

/// The page size that the tests use.
pub const PAGE_SIZE: u64 = 4096;

/// A root directory with the files that `dca` reads.
pub struct Fixture {
    directory: TempDir,
}

impl Fixture {
    /// Makes a root with 1000 kB of dirty memory, 24 kB of writeback memory, a
    /// background threshold of 100 pages, a hard threshold of 300 pages, and an
    /// empty `/sys/block`.
    pub fn new() -> Self {
        let fixture = Self {
            directory: TempDir::new().expect("a temporary directory"),
        };
        fixture.memory(1000, 24);
        fixture.write(
            "proc/vmstat",
            "nr_dirty 250\nnr_dirty_threshold 300\nnr_dirty_background_threshold 100\n",
        );
        fs::create_dir_all(fixture.root().join("sys/block")).expect("a directory");
        fixture
    }

    /// The root of the tree.
    pub fn root(&self) -> &Path {
        self.directory.path()
    }

    /// Writes `text` to the file at `path`, which is relative to the root.
    pub fn write(&self, path: &str, text: &str) {
        let path = self.root().join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
        fs::write(path, text).expect("a file");
    }

    /// Removes the file at `path`, which is relative to the root.
    pub fn remove(&self, path: &str) {
        fs::remove_file(self.root().join(path)).expect("the file goes away");
    }

    /// Writes a `/proc/meminfo` with these sizes in kB.
    pub fn memory(&self, dirty: u64, writeback: u64) {
        self.write(
            "proc/meminfo",
            &format!("MemTotal: 62258444 kB\nDirty: {dirty} kB\nWriteback: {writeback} kB\nWritebackTmp: 7 kB\n"),
        );
    }

    /// Writes the files of the device `name`, with its counters in units of 512
    /// bytes, 3 reads in flight, and 157 writes in flight.
    pub fn device(&self, name: &str, read: u64, written: u64) {
        self.write(
            &format!("sys/block/{name}/stat"),
            &format!(
                "     11       22 {read}       44       55       66 {written}       88        0\n"
            ),
        );
        self.write(
            &format!("sys/block/{name}/inflight"),
            "        3      157\n",
        );
    }

    /// Writes the files of a physical disk: a device with a `device` link. The
    /// target of the link does not exist in the tree.
    pub fn disk(&self, name: &str, read: u64, written: u64) {
        self.device(name, read, written);
        let link = self.root().join("sys/block").join(name).join("device");
        std::os::unix::fs::symlink("../../../0000:01:00.0", link).expect("a link");
    }
}

//! A tree of `/proc` and `/sys/block` in a temporary directory, for the tests.

use std::path::Path;

use blockdev::testing::Tree;

/// The page size that the tests use.
pub const PAGE_SIZE: u64 = 4096;

/// A root directory with the files that `dca` reads.
pub struct Fixture {
    /// The root, with the files of the devices.
    tree: Tree,
}

impl Fixture {
    /// Makes a root with 1000 kB of dirty memory, 24 kB of writeback memory, a
    /// background threshold of 100 pages, a hard threshold of 300 pages, and an
    /// empty `/sys/block`.
    pub fn new() -> Self {
        let fixture = Self { tree: Tree::new() };
        fixture.memory(1000, 24);
        fixture.write(
            "proc/vmstat",
            "nr_dirty 250\nnr_dirty_threshold 300\nnr_dirty_background_threshold 100\n",
        );
        fixture
    }

    /// The root of the tree.
    pub fn root(&self) -> &Path {
        self.tree.root()
    }

    /// Writes `text` to the file at `path`, which is relative to the root.
    pub fn write(&self, path: &str, text: &str) {
        self.tree.write(path, text);
    }

    /// Removes the file at `path`, which is relative to the root.
    pub fn remove(&self, path: &str) {
        self.tree.remove(path);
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
        self.tree.device(name, read, written);
    }

    /// Writes the files of a device with a `device` link.
    pub fn disk(&self, name: &str, read: u64, written: u64) {
        self.tree.disk(name, read, written);
    }
}

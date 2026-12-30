//! The values that the unit tests of more than one module use.

use std::path::Path;
use std::time::Instant;

use blockdev::testing::Tree;
use blockdev::Transferred;

use crate::poll::{Backlog, Counters, Disk, Poll, Reader, Reading};
use crate::smart::{DataUnits, Health};

/// The disks with the names and the models `disks`, in this order. Each disk has one
/// block device.
pub fn disks(disks: &[(&str, &str)]) -> Vec<Disk> {
    disks_without_block_device(disks, &[])
}

/// The disks of [`disks`], but each disk that `without` names has no block device.
pub fn disks_without_block_device(disks: &[(&str, &str)], without: &[&str]) -> Vec<Disk> {
    let tree = Tree::new();
    for (name, model) in disks {
        tree.write(&format!("sys/class/nvme/{name}/model"), model);
        if !without.contains(name) {
            tree.disk(&format!("{name}n1"), 0, 0);
        }
    }
    let names: Vec<String> = disks.iter().map(|(name, _)| (*name).to_owned()).collect();
    let reader = Reader::open(tree.root(), &names).expect("a reader");
    reader.disks().to_vec()
}

/// The bytes, or the rates, of the reads and of the writes.
pub fn moved(read: u64, written: u64) -> Transferred {
    Transferred { read, written }
}

/// The counters of a disk that read `read` bytes and wrote `written` bytes.
pub fn counters(at: Instant, read: u64, written: u64) -> Counters {
    Counters {
        at,
        namespaces: vec![moved(read, written)],
    }
}

/// A reading of `disks` on a host that gives no backlog, at the time of the first counters.
pub fn reading(disks: Vec<Poll>) -> Reading {
    let mut good = disks.iter().filter_map(|disk| disk.counters.as_ref().ok());
    Reading {
        at: good
            .next()
            .map_or_else(Instant::now, |counters| counters.at),
        backlog: Backlog::default(),
        disks,
    }
}

/// Good SMART values of a disk that used `used` percent of its rated life.
pub fn health(temperature: i32, used: u8, read: u128, written: u128) -> Health {
    Health {
        temperature,
        spare: 100,
        spare_threshold: 10,
        used,
        read: DataUnits(read),
        written: DataUnits(written),
    }
}

/// An error of a counter.
pub fn unreadable() -> blockdev::Error {
    blockdev::Reader::new(Path::new("/this/root/does/not/exist"))
        .transferred("nvme0n1")
        .expect_err("an error")
}

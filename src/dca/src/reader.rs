//! The reader of the files below one root directory.

use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::sources::{Fault, InFlight, Thresholds, Transferred};

/// One reading of the kernel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// The bytes that wait for a write to a disk.
    pub dirty: u64,
    /// The bytes that the kernel writes to a disk now.
    pub writeback: u64,
    /// The two thresholds, in pages.
    pub thresholds: Thresholds,
    /// The bytes of one page.
    pub page_size: u64,
    /// Each device that the reader reads.
    pub devices: Vec<Device>,
}

/// The counters of one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// The name of the entry in `/sys/block`.
    pub name: String,
    /// The bytes that the device moved since its start.
    pub transferred: Transferred,
    /// The requests that the device did not complete.
    pub in_flight: InFlight,
}

/// The reason why the reader gives no reading.
#[derive(Debug, Error)]
pub enum Error {
    /// A file or a directory cannot be read.
    #[error("cannot read")]
    Read {
        /// The path that the reader asked for.
        path: PathBuf,
        /// The program that shows the content of the path.
        program: &'static str,
        /// The error of the system.
        source: io::Error,
    },
    /// The text of a file does not parse.
    #[error("cannot parse")]
    Parse {
        /// The path of the file.
        path: PathBuf,
        /// What is wrong with the text.
        fault: Fault,
    },
    /// The person picked a device that does not exist.
    #[error("no device")]
    UnknownDevice {
        /// The name that the person gave.
        name: String,
        /// The directory with the devices.
        directory: PathBuf,
        /// Each device that exists, sorted.
        entries: Vec<String>,
    },
    /// The person picked no device, and no device is a physical disk.
    #[error("no disk")]
    NoDisk {
        /// The directory with the devices.
        directory: PathBuf,
        /// Each device that exists, sorted.
        entries: Vec<String>,
    },
}

/// Reads the memory values and the counters of a fixed list of devices.
#[derive(Debug)]
pub struct Reader {
    /// The names of the devices.
    devices: Vec<String>,
}

impl Reader {
    /// Makes a reader of the files below `root`.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`].
    pub fn open(_root: &Path, _page_size: u64, _picked: &[String]) -> Result<Self, Error> {
        Ok(Self {
            devices: Vec::new(),
        })
    }

    /// The names of the devices that this reader reads.
    #[cfg(test)]
    pub fn devices(&self) -> &[String] {
        &self.devices
    }

    /// Reads each file one time.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`].
    pub fn read(&self) -> Result<Reading, Error> {
        Ok(Reading {
            dirty: 0,
            writeback: 0,
            thresholds: Thresholds {
                background: 0,
                hard: 0,
            },
            page_size: 0,
            devices: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{Fixture, PAGE_SIZE};

    /// The names that a test picks with `--device`.
    fn picked(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    /// The reader of `fixture` for the devices `names`, or for each physical disk.
    fn open(fixture: &Fixture, names: &[&str]) -> Result<Reader, Error> {
        Reader::open(fixture.root(), PAGE_SIZE, &picked(names))
    }

    /// A tree with two physical disks and three devices with no `device` link.
    fn host() -> Fixture {
        let fixture = Fixture::new();
        fixture.disk("sda", 10, 20);
        fixture.disk("nvme0n1", 1, 2);
        for name in ["loop0", "dm-0", "zram0"] {
            fixture.device(name, 5, 6);
        }
        fixture
    }

    #[test]
    fn a_reading_holds_the_value_of_each_file() {
        let fixture = Fixture::new();
        fixture.disk("nvme0n1", 100, 200);
        let reading = open(&fixture, &[])
            .expect("a reader")
            .read()
            .expect("a reading");
        assert_eq!(
            reading,
            Reading {
                dirty: 1000 * 1024,
                writeback: 24 * 1024,
                thresholds: Thresholds {
                    background: 100,
                    hard: 300,
                },
                page_size: PAGE_SIZE,
                devices: vec![Device {
                    name: "nvme0n1".to_owned(),
                    transferred: Transferred {
                        read: 100 * 512,
                        written: 200 * 512,
                    },
                    in_flight: InFlight {
                        reads: 3,
                        writes: 157,
                    },
                }],
            }
        );
    }

    #[test]
    fn the_unit_of_the_counters_does_not_change_with_the_sector_size() {
        let fixture = Fixture::new();
        fixture.disk("nvme0n1", 100, 200);
        for file in [
            "logical_block_size",
            "physical_block_size",
            "hw_sector_size",
        ] {
            fixture.write(&format!("sys/block/nvme0n1/queue/{file}"), "4096\n");
        }
        let reading = open(&fixture, &[])
            .expect("a reader")
            .read()
            .expect("a reading");
        let written: Vec<u64> = reading
            .devices
            .iter()
            .map(|device| device.transferred.written)
            .collect();
        assert_eq!(written, [200 * 512]);
    }

    #[test]
    fn a_second_reading_reads_the_files_again() {
        let fixture = Fixture::new();
        fixture.disk("nvme0n1", 100, 200);
        let reader = open(&fixture, &[]).expect("a reader");
        reader.read().expect("a reading");
        fixture.memory(500, 0);
        assert_eq!(reader.read().expect("a reading").dirty, 500 * 1024);
    }

    #[test]
    fn the_default_is_each_device_with_a_device_link() {
        let reader = open(&host(), &[]).expect("a reader");
        assert_eq!(reader.devices(), ["nvme0n1", "sda"]);
    }

    #[test]
    fn a_picked_device_needs_no_device_link() {
        let reader = open(&host(), &["dm-0", "sda"]).expect("a reader");
        assert_eq!(reader.devices(), ["dm-0", "sda"]);
        assert_eq!(reader.read().expect("a reading").devices.len(), 2);
    }

    #[test]
    fn a_device_that_is_picked_two_times_counts_one_time() {
        let reader = open(&host(), &["sda", "dm-0", "sda"]).expect("a reader");
        assert_eq!(reader.devices(), ["sda", "dm-0"]);
    }

    #[test]
    fn an_unknown_device_lists_each_device_that_exists() {
        let fixture = host();
        // The last two names are paths of real directories.
        for name in ["sdb", "", "sda/", "../block/sda"] {
            let error = open(&fixture, &["sda", name]).expect_err("an unknown device");
            assert_eq!(
                error.to_string(),
                format!(
                    "{} has no device `{name}`\n\nUse one of these names: dm-0, loop0, nvme0n1, \
                     sda, zram0",
                    fixture.root().join("sys/block").display()
                )
            );
        }
    }

    #[test]
    fn a_host_with_no_physical_disk_is_an_error() {
        let fixture = Fixture::new();
        fixture.device("zram0", 5, 6);
        fixture.device("loop0", 5, 6);
        let error = open(&fixture, &[]).expect_err("no disk");
        assert_eq!(
            error.to_string(),
            format!(
                "no entry of {} has a `device` link, thus dca finds no physical disk\n\n\
                 Name each device with `--device <NAME>`. These devices exist: loop0, zram0",
                fixture.root().join("sys/block").display()
            )
        );
    }

    #[test]
    fn an_empty_list_of_devices_says_none() {
        let error = open(&Fixture::new(), &[]).expect_err("no disk");
        assert!(
            error.to_string().ends_with("These devices exist: none"),
            "{error}"
        );
    }

    #[test]
    fn a_missing_file_is_named_with_the_next_step() {
        for path in [
            "proc/meminfo",
            "proc/vmstat",
            "sys/block/sda/stat",
            "sys/block/sda/inflight",
        ] {
            let fixture = host();
            let reader = open(&fixture, &[]).expect("a reader");
            fixture.remove(path);
            let error = reader.read().expect_err("a missing file").to_string();
            let full = fixture.root().join(path).display().to_string();
            let start = format!("cannot read {full}: ");
            assert!(error.starts_with(&start), "{error}");
            let step = format!(
                "\n\nMake sure that /proc and /sys are mounted, and that this command works:\n\n    \
                 cat '{full}'\n\nIf a disk went away during the run, run dca again."
            );
            assert!(error.ends_with(&step), "{error}");
        }
    }

    #[test]
    fn a_missing_directory_of_the_devices_is_named_with_the_next_step() {
        let directory = tempfile::TempDir::new().expect("a temporary directory");
        let error = Reader::open(directory.path(), PAGE_SIZE, &[])
            .expect_err("no directory")
            .to_string();
        let full = directory.path().join("sys/block").display().to_string();
        assert!(
            error.starts_with(&format!("cannot read {full}: ")),
            "{error}"
        );
        assert!(error.contains(&format!("\n\n    ls '{full}'\n")), "{error}");
    }

    #[test]
    fn a_file_that_does_not_parse_is_named_with_its_line_and_the_next_step() {
        for (path, text, fault) in [
            (
                "proc/meminfo",
                "Dirty: 1 kB\n",
                "the file has no line Writeback",
            ),
            (
                "proc/meminfo",
                "Dirty: x kB\nWriteback: 1 kB\n",
                "the line Dirty holds \"x\", which is not a size",
            ),
            (
                "proc/vmstat",
                "nr_dirty_background_threshold 1\n",
                "the file has no line nr_dirty_threshold",
            ),
            (
                "sys/block/sda/stat",
                "1 2 3\n",
                "line 1 has 3 fields, and dca needs 7",
            ),
            (
                "sys/block/sda/inflight",
                "1 y\n",
                "field 2 of line 1 holds \"y\", which is not a count",
            ),
        ] {
            let fixture = host();
            fixture.write(path, text);
            let error = open(&fixture, &[])
                .expect("a reader")
                .read()
                .expect_err("a file that does not parse");
            let full = fixture.root().join(path).display().to_string();
            assert_eq!(
                error.to_string(),
                format!(
                    "cannot parse {full}: {fault}\n\nNo fix is known. Report this problem with the \
                     output of these commands:\n\n    cat '{full}'\n    uname -r"
                )
            );
        }
    }
}

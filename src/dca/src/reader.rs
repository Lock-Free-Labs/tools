//! The reader of the files below one root directory.
//!
//! The root of a host is `/`. A test gives a tree in a temporary directory, thus
//! this module compiles on each platform, and its tests also run on macOS.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use meminfo::Key;
use shellquote::shell_quote;
use thiserror::Error;

use crate::sources::{self, Fault, InFlight, Thresholds, Transferred};

/// The file with the two thresholds, relative to the root.
const VMSTAT: &str = "proc/vmstat";

/// The directory with one entry for each device, relative to the root.
const BLOCK: &str = "sys/block";

/// The entry of a device that links to its hardware. The devices `loop`, `dm`,
/// `md`, `zram`, and `ram` have no such link.
const HARDWARE_LINK: &str = "device";

/// The file of a device that tells if the kernel hides it. With NVMe multipath,
/// each path to a disk is a hidden device.
const HIDDEN_FILE: &str = "hidden";

/// The program that shows the content of a file.
const SHOW_FILE: &str = "cat";

/// The program that shows the content of a directory.
const SHOW_DIRECTORY: &str = "ls";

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

/// The reason why the reader gives no reading. Each message gives the fact, and
/// then the next step.
#[derive(Debug, Error)]
pub enum Error {
    /// A file or a directory cannot be read.
    #[error(
        "cannot read {}: {source}\n\nMake sure that /proc and /sys are mounted, and that this \
         command works:\n\n    {program} {}\n\nIf a disk went away during the run, run dca again.",
        path.display(),
        quoted(path)
    )]
    Read {
        /// The path that the reader asked for.
        path: PathBuf,
        /// The program that shows the content of the path.
        program: &'static str,
        /// The error of the system.
        source: io::Error,
    },
    /// The text of a file does not parse.
    #[error(
        "cannot parse {}: {fault}\n\nNo fix is known. Report this problem with the output of these \
         commands:\n\n    {SHOW_FILE} {}\n    uname -r",
        path.display(),
        quoted(path)
    )]
    Parse {
        /// The path of the file.
        path: PathBuf,
        /// What is wrong with the text.
        fault: Fault,
    },
    /// The person picked a device that does not exist.
    #[error(
        "{} has no device `{name}`\n\nUse one of these names: {}",
        directory.display(),
        listed(entries)
    )]
    UnknownDevice {
        /// The name that the person gave.
        name: String,
        /// The directory with the devices.
        directory: PathBuf,
        /// Each device that exists, sorted.
        entries: Vec<String>,
    },
    /// The person picked no device, and no device is a physical disk. A report has a
    /// write rate of 0 then, which is false.
    #[error(
        "no visible entry of {} has a `{HARDWARE_LINK}` link, thus dca finds no physical \
         disk\n\nName each device with `--device <NAME>`. These devices exist: {}",
        directory.display(),
        listed(entries)
    )]
    NoDisk {
        /// The directory with the devices.
        directory: PathBuf,
        /// Each device that exists, sorted.
        entries: Vec<String>,
    },
}

/// `path` as one word of a shell command.
fn quoted(path: &Path) -> String {
    shell_quote(&path.display().to_string())
}

/// The names of the devices, for an error.
fn listed(entries: &[String]) -> String {
    if entries.is_empty() {
        "none".to_owned()
    } else {
        entries.join(", ")
    }
}

/// Reads the memory values and the counters of a fixed list of devices.
#[derive(Debug)]
pub struct Reader {
    /// The directory that holds `proc` and `sys`.
    root: PathBuf,
    /// The bytes of one page.
    page_size: u64,
    /// The names of the devices. Each one is an entry of `/sys/block`.
    devices: Vec<String>,
}

impl Reader {
    /// Makes a reader of the files below `root`.
    ///
    /// The reader reads the devices `picked`, each one time. If `picked` is empty,
    /// the reader reads each physical disk: each entry of `/sys/block` with a
    /// `device` link that the kernel does not hide. A write to a `dm` device also
    /// arrives at its disk, thus a sum over both counts that write two times. The
    /// same is true for a hidden device and its disk.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Read`] when the list of the devices or a file `hidden`
    /// cannot be read, [`Error::Parse`] when a file `hidden` does not parse,
    /// [`Error::UnknownDevice`] when a name of `picked` is not in the list, and
    /// [`Error::NoDisk`] when `picked` is empty and the host has no physical disk.
    pub fn open(root: &Path, page_size: u64, picked: &[String]) -> Result<Self, Error> {
        let directory = root.join(BLOCK);
        let entries = names_in(&directory)?;
        let mut devices: Vec<String> = Vec::new();
        for name in picked {
            // The name goes into a path only after this check, thus it cannot name a
            // file outside the directory.
            if !entries.contains(name) {
                return Err(Error::UnknownDevice {
                    name: name.clone(),
                    directory,
                    entries,
                });
            }
            if !devices.contains(name) {
                devices.push(name.clone());
            }
        }
        if picked.is_empty() {
            for name in &entries {
                let path = directory.join(name);
                if has_hardware(&path)? && !is_hidden(&path)? {
                    devices.push(name.clone());
                }
            }
        }
        if devices.is_empty() {
            return Err(Error::NoDisk { directory, entries });
        }
        Ok(Self {
            root: root.to_owned(),
            page_size,
            devices,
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
    /// Returns [`Error::Read`] when a file cannot be read, and [`Error::Parse`] when
    /// its text does not parse.
    pub fn read(&self) -> Result<Reading, Error> {
        let meminfo = meminfo::PATH.trim_start_matches('/');
        let (dirty, writeback) = self.parse(Path::new(meminfo), |text| {
            Ok((
                sources::memory_bytes(text, Key::Dirty)?,
                sources::memory_bytes(text, Key::Writeback)?,
            ))
        })?;
        Ok(Reading {
            dirty,
            writeback,
            thresholds: self.parse(Path::new(VMSTAT), sources::thresholds)?,
            page_size: self.page_size,
            devices: self
                .devices
                .iter()
                .map(|name| self.read_device(name))
                .collect::<Result<_, _>>()?,
        })
    }

    /// Reads the counters of the device `name`.
    fn read_device(&self, name: &str) -> Result<Device, Error> {
        let directory = Path::new(BLOCK).join(name);
        Ok(Device {
            name: name.to_owned(),
            transferred: self.parse(&directory.join("stat"), sources::transferred)?,
            in_flight: self.parse(&directory.join("inflight"), sources::in_flight)?,
        })
    }

    /// Gives the text of the file at `path`, which is relative to the root, to
    /// `parser`.
    fn parse<T>(
        &self,
        path: &Path,
        parser: impl FnOnce(&str) -> Result<T, Fault>,
    ) -> Result<T, Error> {
        parse_file(self.root.join(path), parser)
    }
}

/// Gives the text of the file at `path` to `parser`.
fn parse_file<T>(path: PathBuf, parser: impl FnOnce(&str) -> Result<T, Fault>) -> Result<T, Error> {
    match fs::read_to_string(&path) {
        Ok(text) => parser(&text).map_err(|fault| Error::Parse { path, fault }),
        Err(source) => Err(Error::Read {
            path,
            program: SHOW_FILE,
            source,
        }),
    }
}

/// The names of the entries of `directory`, sorted.
fn names_in(directory: &Path) -> Result<Vec<String>, Error> {
    let names = || {
        fs::read_dir(directory)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect::<io::Result<Vec<String>>>()
    };
    let mut names = names().map_err(|source| Error::Read {
        path: directory.to_owned(),
        program: SHOW_DIRECTORY,
        source,
    })?;
    names.sort_unstable();
    Ok(names)
}

/// Tells if the device in `directory` is a physical disk: it has a `device` link.
fn has_hardware(directory: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(directory.join(HARDWARE_LINK)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(Error::Read {
            path: directory.to_owned(),
            program: SHOW_DIRECTORY,
            source,
        }),
    }
}

/// Tells if the kernel hides the device in `directory`. An old kernel has no file
/// for this, and it hides no device.
fn is_hidden(directory: &Path) -> Result<bool, Error> {
    match parse_file(directory.join(HIDDEN_FILE), sources::hidden) {
        Err(Error::Read { source, .. }) if source.kind() == io::ErrorKind::NotFound => Ok(false),
        result => result,
    }
}

/// The disk of an NVMe multipath path, from the name of the path: `nvme0n1` for
/// `nvme0c1n1`. Each other name gives `None`.
fn disk_of_path(_name: &str) -> Option<String> {
    None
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
    fn the_name_of_a_path_gives_the_name_of_its_disk() {
        for (path, disk) in [
            ("nvme0c0n1", "nvme0n1"),
            ("nvme0c1n1", "nvme0n1"),
            ("nvme10c0n1", "nvme10n1"),
            ("nvme1c10n12", "nvme1n12"),
        ] {
            assert_eq!(disk_of_path(path).as_deref(), Some(disk), "{path}");
        }
    }

    #[test]
    fn a_name_that_is_not_a_path_gives_no_disk() {
        for name in [
            "nvme0n1",
            "nvme10n1",
            "sda",
            "loop0",
            "nvmec0n1",
            "nvme0cn1",
            "nvme0c0n",
            "nvme0c0",
            "nvme0c0n1p1",
            "nvme0cxn1",
            "nvme0c+1n1",
            "xnvme0c0n1",
            "nvme日c0n1",
            "",
        ] {
            assert_eq!(disk_of_path(name), None, "{name}");
        }
    }

    #[test]
    fn the_default_reads_each_path_and_not_its_disk() {
        let fixture = Fixture::new();
        for name in [
            "nvme0n1",
            "nvme0c0n1",
            "nvme0c1n1",
            "nvme10n1",
            "nvme10c0n1",
            "nvme1n1",
            "sda",
        ] {
            fixture.disk(name, 1, 2);
        }
        let reader = open(&fixture, &[]).expect("a reader");
        assert_eq!(
            reader.devices(),
            ["nvme0c0n1", "nvme0c1n1", "nvme10c0n1", "nvme1n1", "sda"]
        );
    }

    #[test]
    fn a_write_to_a_multipath_disk_counts_one_time_on_each_kernel() {
        // Before Linux 6.2 the disk counts nothing. From Linux 6.2 it counts each
        // write of its paths too.
        for disk_written in [0, 20 + 30] {
            let fixture = Fixture::new();
            for (name, written, hidden) in [
                ("nvme0n1", disk_written, "0\n"),
                ("nvme0c0n1", 20, "1\n"),
                ("nvme0c1n1", 30, "1\n"),
            ] {
                fixture.disk(name, 0, written);
                fixture.write(&format!("sys/block/{name}/hidden"), hidden);
            }
            let reading = open(&fixture, &[])
                .expect("a reader")
                .read()
                .expect("a reading");
            let written: u64 = reading
                .devices
                .iter()
                .map(|device| device.transferred.written)
                .sum();
            assert_eq!(written, (20 + 30) * 512, "the disk counts {disk_written}");
        }
    }

    #[test]
    fn a_path_can_be_picked_together_with_its_disk() {
        let fixture = Fixture::new();
        for name in ["nvme0c0n1", "nvme0n1"] {
            fixture.disk(name, 1, 2);
        }
        let reader = open(&fixture, &["nvme0c0n1", "nvme0n1"]).expect("a reader");
        assert_eq!(reader.devices(), ["nvme0c0n1", "nvme0n1"]);
    }

    #[test]
    fn a_hidden_file_that_does_not_parse_is_named_with_the_next_step() {
        let fixture = host();
        fixture.write("sys/block/sda/hidden", "x\n");
        let error = open(&fixture, &[]).expect_err("a file that does not parse");
        let full = fixture
            .root()
            .join("sys/block/sda/hidden")
            .display()
            .to_string();
        assert_eq!(
            error.to_string(),
            format!(
                "cannot parse {full}: field 1 of line 1 holds \"x\", which is not a count\n\nNo \
                 fix is known. Report this problem with the output of these commands:\n\n    cat \
                 '{full}'\n    uname -r"
            )
        );
    }

    #[test]
    fn a_hidden_file_that_cannot_be_read_is_named_with_the_next_step() {
        let fixture = host();
        let path = fixture.root().join("sys/block/sda/hidden");
        // A read of a directory fails, and not because the file is missing.
        std::fs::create_dir_all(&path).expect("a directory");
        let error = open(&fixture, &[])
            .expect_err("a file that cannot be read")
            .to_string();
        let full = path.display().to_string();
        assert!(
            error.starts_with(&format!("cannot read {full}: ")),
            "{error}"
        );
        assert!(error.contains(&format!("cat '{full}'")), "{error}");
    }

    #[test]
    fn a_path_with_no_disk_is_in_the_default_list() {
        let fixture = Fixture::new();
        fixture.disk("nvme0c0n1", 1, 2);
        fixture.write("sys/block/nvme0c0n1/hidden", "1\n");
        fixture.device("loop0", 5, 6);
        let reader = open(&fixture, &[]).expect("a reader");
        assert_eq!(reader.devices(), ["nvme0c0n1"]);
    }

    #[test]
    fn a_picked_device_needs_no_device_link() {
        let fixture = host();
        let reader = open(&fixture, &["dm-0", "sda"]).expect("a reader");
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

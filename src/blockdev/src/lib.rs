//! The counters of the block devices of a Linux host, from `/sys/block`.
//!
//! `dca` had a private reader of these files, and `seessd` needed the same values.
//! This crate holds the one reader.
//!
//! ```no_run
//! use std::path::Path;
//!
//! # fn main() -> Result<(), blockdev::Error> {
//! let reader = blockdev::Reader::new(Path::new("/"));
//! for name in reader.physical_disks()? {
//!     let moved = reader.transferred(&name)?;
//!     println!("{name} wrote {} bytes since its start", moved.written);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! | Value | Source |
//! | --- | --- |
//! | bytes read and written | fields 3 and 7 of `/sys/block/<dev>/stat`, in units of 512 bytes |
//! | requests in flight | the two fields of `/sys/block/<dev>/inflight`: the reads, then the writes |
//!
//! # What stays with the caller
//!
//! - **The root directory.** [`Reader::new`] takes it. The root of a host is `/`, and
//!   a test gives a tree in a temporary directory, thus this crate compiles on each
//!   platform.
//! - **The next step in an error.** [`enum@Error`] names the file and the fault. The
//!   caller knows its own name and its flags.
//! - **The clock.** [`per_second`] takes the measured time between two readings.
//!
//! `repo_guards::blockdev_wall` refuses a second reader in this workspace: no other
//! Rust source file holds the text of [`PATH`].

#![forbid(unsafe_code)]

#[cfg(any(test, feature = "testing"))]
pub mod testing;

use std::fs;
use std::io;
use std::iter::Sum;
use std::path::{Path, PathBuf};
use std::time::Duration;

use thiserror::Error;

/// The directory with one entry for each block device of a Linux host.
pub const PATH: &str = "/sys/block";

/// The file with the counters of a device, in the directory of the device.
const STAT: &str = "stat";

/// The file with the requests in flight of a device, in the directory of the device.
const IN_FLIGHT: &str = "inflight";

/// The entry of a device that links to its hardware. The devices `loop`, `dm`,
/// `md`, `zram`, and `ram` have no such link.
pub const HARDWARE_LINK: &str = "device";

/// The bytes of one unit of `/sys/block/<dev>/stat`. The unit does not change with
/// the sector size of the disk.
const BYTES_PER_UNIT: u64 = 512;

/// The nanoseconds of one second.
const NANOS_PER_SECOND: u128 = 1_000_000_000;

/// The start of the name of each NVMe device.
const NVME: &str = "nvme";

/// The reason why the text of a file gives no value.
///
/// The message names the line and not the file. It has no full stop, thus a caller
/// can put it into a longer sentence.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Fault {
    /// The one line of the file is too short.
    #[error("line 1 has {found} fields, and {needed} are necessary")]
    TooFewFields {
        /// The number of the fields that the line has.
        found: usize,
        /// The number of the fields that the value needs.
        needed: usize,
    },
    /// A field of the one line of the file holds no count.
    #[error("field {field} of line 1 holds \"{word}\", which is not a count")]
    FieldNotACount {
        /// The number of the field, from 1.
        field: usize,
        /// The word in the place of the count.
        word: String,
    },
}

/// The reason why the reader gives no value. The message gives the fact, and the
/// caller adds the next step.
#[derive(Debug, Error)]
pub enum Error {
    /// A file cannot be read.
    #[error("cannot read {}: {source}", path.display())]
    ReadFile {
        /// The path of the file.
        path: PathBuf,
        /// The error of the system.
        source: io::Error,
    },
    /// A directory cannot be read.
    #[error("cannot read {}: {source}", path.display())]
    ReadDirectory {
        /// The path of the directory.
        path: PathBuf,
        /// The error of the system.
        source: io::Error,
    },
    /// The text of a file does not parse.
    #[error("cannot parse {}: {fault}", path.display())]
    Parse {
        /// The path of the file.
        path: PathBuf,
        /// What is wrong with the text.
        fault: Fault,
    },
}

/// The bytes that a device moved since its start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Transferred {
    /// The bytes that the device read.
    pub read: u64,
    /// The bytes that the device wrote.
    pub written: u64,
}

impl Transferred {
    /// The bytes that the device moved after the reading `earlier`.
    ///
    /// A counter decreases when the device goes away and comes back. Such a counter
    /// gives 0.
    #[must_use]
    pub fn since(self, earlier: Self) -> Self {
        Self {
            read: self.read.saturating_sub(earlier.read),
            written: self.written.saturating_sub(earlier.written),
        }
    }
}

/// The bytes of more than one device. A sum that does not fit in 64 bits gives the
/// largest count of bytes.
impl Sum for Transferred {
    fn sum<I: Iterator<Item = Self>>(devices: I) -> Self {
        devices.fold(Self::default(), |sum, device| Self {
            read: sum.read.saturating_add(device.read),
            written: sum.written.saturating_add(device.written),
        })
    }
}

/// The requests that a device did not complete.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InFlight {
    /// The reads.
    pub reads: u64,
    /// The writes.
    pub writes: u64,
}

/// The requests of more than one device. A sum that does not fit in 64 bits gives the
/// largest count.
impl Sum for InFlight {
    fn sum<I: Iterator<Item = Self>>(devices: I) -> Self {
        devices.fold(Self::default(), |sum, device| Self {
            reads: sum.reads.saturating_add(device.reads),
            writes: sum.writes.saturating_add(device.writes),
        })
    }
}

/// The bytes that a device moved, from the text of `/sys/block/<dev>/stat`. A count
/// that does not fit in 64 bits gives the largest count of bytes.
///
/// # Errors
///
/// Returns a [`Fault`] when line 1 has fewer than 7 fields, or when field 3 or
/// field 7 holds no count.
pub fn transferred(stat: &str) -> Result<Transferred, Fault> {
    let [_, _, read, _, _, _, written] = fields(stat)?;
    Ok(Transferred {
        read: read.count()?.saturating_mul(BYTES_PER_UNIT),
        written: written.count()?.saturating_mul(BYTES_PER_UNIT),
    })
}

/// The requests in flight, from the text of `/sys/block/<dev>/inflight`.
///
/// # Errors
///
/// Returns a [`Fault`] when line 1 has fewer than 2 fields, or when one of them
/// holds no count.
pub fn in_flight(inflight: &str) -> Result<InFlight, Fault> {
    let [reads, writes] = fields(inflight)?;
    Ok(InFlight {
        reads: reads.count()?,
        writes: writes.count()?,
    })
}

/// The rate of `bytes` in the time `elapsed`, for one second.
///
/// Give the measured time and not the interval that the person asked for. A loaded
/// host sleeps longer. The rate rounds up, thus only 0 bytes give a rate of 0. No
/// time counts as 1 ns.
#[must_use]
pub fn per_second(bytes: u64, elapsed: Duration) -> u64 {
    // The product is below 2^94, thus it fits.
    let rate = (u128::from(bytes) * NANOS_PER_SECOND).div_ceil(elapsed.as_nanos().max(1));
    u64::try_from(rate).unwrap_or(u64::MAX)
}

/// The number of the controller of an NVMe device, from its name in `/sys/block`: 0
/// for the namespace `nvme0n1`, and 1 for the multipath path `nvme0c1n1`. Each other
/// name gives `None`.
///
/// A disk with NVMe multipath has the number of its subsystem in its name, and not
/// that of a controller. [`Reader::physical_disks`] does not give such a disk.
#[must_use]
pub fn nvme_controller(name: &str) -> Option<u32> {
    let NvmeName {
        first, controller, ..
    } = NvmeName::of(name)?;
    controller.unwrap_or(first).parse().ok()
}

/// The disk of an NVMe multipath path, from the name of the path: `nvme0n1` for
/// `nvme0c1n1`. Each other name gives `None`.
///
/// [`Reader::physical_disks`] gives the path and not this disk. Use this name to find
/// the path of a disk that a person names, because `lsblk` shows the disk.
#[must_use]
pub fn disk_of_path(name: &str) -> Option<String> {
    let NvmeName {
        first,
        controller,
        namespace,
    } = NvmeName::of(name)?;
    controller.map(|_| format!("{NVME}{first}n{namespace}"))
}

/// The numbers in the name of an NVMe device. Each one is a text of digits.
struct NvmeName<'a> {
    /// The controller of `nvme<first>n<namespace>`, or the subsystem of
    /// `nvme<first>c<controller>n<namespace>`.
    first: &'a str,
    /// The controller, when the name is that of a multipath path.
    controller: Option<&'a str>,
    /// The namespace.
    namespace: &'a str,
}

impl<'a> NvmeName<'a> {
    /// The numbers of `name`, or `None` for a name of a different form.
    fn of(name: &'a str) -> Option<Self> {
        let (front, namespace) = name.strip_prefix(NVME)?.split_once('n')?;
        let (first, controller) = match front.split_once('c') {
            Some((subsystem, controller)) => (subsystem, Some(controller)),
            None => (front, None),
        };
        [Some(first), controller, Some(namespace)]
            .into_iter()
            .flatten()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then_some(Self {
                first,
                controller,
                namespace,
            })
    }
}

/// [`PATH`] relative to a root. A `join` with an absolute path drops the root.
fn relative_path() -> &'static str {
    PATH.trim_start_matches('/')
}

/// Reads the files of [`PATH`] below one root directory.
#[derive(Debug, Clone)]
pub struct Reader {
    /// The directory with one entry for each device.
    directory: PathBuf,
}

impl Reader {
    /// Makes a reader of the files below `root`, the directory that holds `sys`. It
    /// reads no file.
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self {
            directory: root.join(relative_path()),
        }
    }

    /// The directory with one entry for each device.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The name of each device, sorted.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ReadDirectory`] when the directory cannot be read.
    pub fn names(&self) -> Result<Vec<String>, Error> {
        let names = || {
            fs::read_dir(&self.directory)?
                .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
                .collect::<io::Result<Vec<String>>>()
        };
        let mut names = names().map_err(|source| Error::ReadDirectory {
            path: self.directory.clone(),
            source,
        })?;
        names.sort_unstable();
        Ok(names)
    }

    /// The name of each physical disk, sorted: each device with a `device` link. A
    /// write to a `dm` device also arrives at its disk, thus a sum over both counts
    /// that write two times.
    ///
    /// The list does not hold a disk with an NVMe multipath path in the list. A path
    /// counts each write on each kernel, and the disk counts it only from Linux 6.2.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ReadDirectory`] when the directory or a `device` link cannot
    /// be read.
    pub fn physical_disks(&self) -> Result<Vec<String>, Error> {
        let mut disks = Vec::new();
        for name in self.names()? {
            if self.has_hardware(&name)? {
                disks.push(name);
            }
        }
        let disks_with_a_path: Vec<String> =
            disks.iter().filter_map(|name| disk_of_path(name)).collect();
        disks.retain(|name| !disks_with_a_path.contains(name));
        Ok(disks)
    }

    /// The bytes that the device `name` moved since its start.
    ///
    /// `name` goes into a path, thus give only a name of [`Reader::names`] or of
    /// [`Reader::physical_disks`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::ReadFile`] when the file cannot be read, and [`Error::Parse`]
    /// when its text does not parse.
    pub fn transferred(&self, name: &str) -> Result<Transferred, Error> {
        self.parse(name, STAT, transferred)
    }

    /// The requests in flight of the device `name`, which has the same rule as in
    /// [`Reader::transferred`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::ReadFile`] when the file cannot be read, and [`Error::Parse`]
    /// when its text does not parse.
    pub fn in_flight(&self, name: &str) -> Result<InFlight, Error> {
        self.parse(name, IN_FLIGHT, in_flight)
    }

    /// Gives the text of the file `file` of the device `name` to `parser`.
    fn parse<T>(
        &self,
        name: &str,
        file: &str,
        parser: impl FnOnce(&str) -> Result<T, Fault>,
    ) -> Result<T, Error> {
        let path = self.directory.join(name).join(file);
        match fs::read_to_string(&path) {
            Ok(text) => parser(&text).map_err(|fault| Error::Parse { path, fault }),
            Err(source) => Err(Error::ReadFile { path, source }),
        }
    }

    /// Tells if the device `name` has a `device` link.
    fn has_hardware(&self, name: &str) -> Result<bool, Error> {
        let device = self.directory.join(name);
        match fs::symlink_metadata(device.join(HARDWARE_LINK)) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(source) => Err(Error::ReadDirectory {
                path: device,
                source,
            }),
        }
    }
}

/// One field of line 1.
#[derive(Debug, Clone, Copy, Default)]
struct Field<'a> {
    /// The number of the field, from 1.
    number: usize,
    /// The text of the field.
    word: &'a str,
}

impl Field<'_> {
    /// The count that the field holds.
    fn count(self) -> Result<u64, Fault> {
        self.word.parse().map_err(|_| Fault::FieldNotACount {
            field: self.number,
            word: self.word.to_owned(),
        })
    }
}

/// The first `N` fields of line 1 of `text`.
fn fields<const N: usize>(text: &str) -> Result<[Field<'_>; N], Fault> {
    let line = text.lines().next().unwrap_or_default();
    let mut fields = [Field::default(); N];
    let mut found = 0;
    for ((field, number), word) in fields
        .iter_mut()
        .zip(1..)
        .zip(line.split_ascii_whitespace())
    {
        *field = Field { number, word };
        found = number;
    }
    if found < N {
        return Err(Fault::TooFewFields { found, needed: N });
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{path_of, Tree};

    /// The real `/sys/block/nvme0n1/stat` of a Linux host.
    const STAT: &str = " 4567890   123456 987654321  1234567 23456789  3456789 1876543210 98765432      157  7654321 99999999        0        0        0        0  1234567  8765432\n";

    /// The text of the error of `result`.
    fn message<T: std::fmt::Debug>(result: Result<T, Fault>) -> String {
        result.expect_err("the text does not parse").to_string()
    }

    /// The reader of `tree`.
    fn reader(tree: &Tree) -> Reader {
        Reader::new(tree.root())
    }

    #[test]
    fn a_unit_of_the_stat_file_is_512_bytes() {
        assert_eq!(
            transferred(STAT),
            Ok(Transferred {
                read: 987_654_321 * 512,
                written: 1_876_543_210 * 512,
            })
        );
    }

    #[test]
    fn a_stat_value_that_is_too_large_gives_the_largest_count() {
        let text = format!("0 0 {max} 0 0 0 {max}", max = u64::MAX);
        assert_eq!(
            transferred(&text),
            Ok(Transferred {
                read: u64::MAX,
                written: u64::MAX,
            })
        );
    }

    #[test]
    fn a_stat_file_that_is_too_short_does_not_parse() {
        assert_eq!(
            message(transferred("1 2 3\n")),
            "line 1 has 3 fields, and 7 are necessary"
        );
        assert_eq!(
            message(transferred("")),
            "line 1 has 0 fields, and 7 are necessary"
        );
    }

    #[test]
    fn a_stat_field_that_is_not_a_count_is_named() {
        assert_eq!(
            message(transferred("1 2 x 4 5 6 7 8\n")),
            "field 3 of line 1 holds \"x\", which is not a count"
        );
        assert_eq!(
            message(transferred("1 2 3 4 5 6 -7 8\n")),
            "field 7 of line 1 holds \"-7\", which is not a count"
        );
    }

    #[test]
    fn the_reads_in_flight_come_before_the_writes() {
        assert_eq!(
            in_flight("       3      157\n"),
            Ok(InFlight {
                reads: 3,
                writes: 157,
            })
        );
    }

    #[test]
    fn an_inflight_file_that_does_not_parse_names_the_line() {
        assert_eq!(
            message(in_flight("3\n")),
            "line 1 has 1 fields, and 2 are necessary"
        );
        assert_eq!(
            message(in_flight("3 y\n")),
            "field 2 of line 1 holds \"y\", which is not a count"
        );
    }

    #[test]
    fn a_counter_that_decreases_counts_as_0() {
        let earlier = Transferred {
            read: 100,
            written: 500,
        };
        let later = Transferred {
            read: 40,
            written: 700,
        };
        assert_eq!(
            later.since(earlier),
            Transferred {
                read: 0,
                written: 200,
            }
        );
    }

    #[test]
    fn the_sum_of_two_devices_adds_each_counter() {
        let device = |read, written| Transferred { read, written };
        let sum: Transferred = [device(1, 20), device(300, 4000)].into_iter().sum();
        assert_eq!(sum, device(301, 4020));
        let sum: Transferred = [device(u64::MAX, 1), device(1, 1)].into_iter().sum();
        assert_eq!(sum, device(u64::MAX, 2));
        assert_eq!([].into_iter().sum::<Transferred>(), Transferred::default());
    }

    #[test]
    fn the_sum_of_two_devices_adds_the_reads_and_the_writes_in_flight() {
        let device = |reads, writes| InFlight { reads, writes };
        let sum: InFlight = [device(1, 20), device(300, 4000)].into_iter().sum();
        assert_eq!(sum, device(301, 4020));
        let sum: InFlight = [device(u64::MAX, 1), device(1, u64::MAX)].into_iter().sum();
        assert_eq!(sum, device(u64::MAX, u64::MAX));
        assert_eq!([].into_iter().sum::<InFlight>(), InFlight::default());
    }

    #[test]
    fn a_rate_uses_the_measured_time_and_rounds_up() {
        assert_eq!(per_second(1000, Duration::from_secs(4)), 250);
        assert_eq!(per_second(1000, Duration::from_millis(500)), 2000);
        assert_eq!(per_second(1, Duration::from_hours(1)), 1);
        assert_eq!(per_second(0, Duration::from_secs(1)), 0);
        assert_eq!(per_second(u64::MAX, Duration::ZERO), u64::MAX);
        assert_eq!(per_second(0, Duration::MAX), 0);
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
    fn the_name_of_a_namespace_or_of_a_path_gives_its_controller() {
        for (name, controller) in [
            ("nvme0n1", Some(0)),
            ("nvme10n12", Some(10)),
            ("nvme0c3n1", Some(3)),
            ("nvme0", None),
            ("nvme0n1p1", None),
            ("nvme+1n1", None),
            ("nvme99999999999n1", None),
            ("nvme日n1", None),
            ("sda", None),
            ("", None),
        ] {
            assert_eq!(nvme_controller(name), controller, "{name}");
        }
    }

    #[test]
    fn the_names_are_sorted_and_the_disks_have_a_device_link() {
        let tree = Tree::new();
        tree.disk("sda", 10, 20);
        tree.disk("nvme0n1", 1, 2);
        for name in ["loop0", "dm-0"] {
            tree.device(name, 5, 6);
        }
        let reader = reader(&tree);
        assert_eq!(
            reader.names().expect("the names"),
            ["dm-0", "loop0", "nvme0n1", "sda"]
        );
        assert_eq!(
            reader.physical_disks().expect("the disks"),
            ["nvme0n1", "sda"]
        );
    }

    #[test]
    fn the_disks_hold_each_path_and_not_the_disk_of_a_path() {
        let tree = Tree::new();
        for name in ["nvme0n1", "nvme0c0n1", "nvme0c1n1", "nvme1n1"] {
            tree.disk(name, 1, 2);
        }
        assert_eq!(
            reader(&tree).physical_disks().expect("the disks"),
            ["nvme0c0n1", "nvme0c1n1", "nvme1n1"]
        );
    }

    #[test]
    fn a_reading_gives_the_counters_of_the_files() {
        let tree = Tree::new();
        tree.disk("nvme0n1", 100, 200);
        // The unit does not change with the sector size.
        tree.write(&path_of("nvme0n1", "queue/logical_block_size"), "4096\n");
        let reader = reader(&tree);
        assert_eq!(
            reader.transferred("nvme0n1").expect("the counters"),
            Transferred {
                read: 100 * 512,
                written: 200 * 512,
            }
        );
        assert_eq!(
            reader.in_flight("nvme0n1").expect("the requests"),
            InFlight {
                reads: 3,
                writes: 157,
            }
        );
    }

    #[test]
    fn an_error_names_the_file_and_the_fault() {
        let tree = Tree::new();
        tree.disk("sda", 1, 2);
        tree.write(&path_of("sda", "stat"), "1 2 3\n");
        tree.remove(&path_of("sda", "inflight"));
        let reader = reader(&tree);
        let stat = tree.root().join(path_of("sda", "stat"));
        assert_eq!(
            reader.transferred("sda").expect_err("a fault").to_string(),
            format!(
                "cannot parse {}: line 1 has 3 fields, and 7 are necessary",
                stat.display()
            )
        );
        let inflight = tree.root().join(path_of("sda", "inflight"));
        let error = reader.in_flight("sda").expect_err("no file").to_string();
        assert!(
            error.starts_with(&format!("cannot read {}: ", inflight.display())),
            "{error}"
        );
    }

    #[test]
    fn a_missing_directory_is_an_error() {
        let directory = tempfile::TempDir::new().expect("a temporary directory");
        let reader = Reader::new(directory.path());
        for error in [
            reader.names().expect_err("no directory"),
            reader.physical_disks().expect_err("no directory"),
        ] {
            assert!(matches!(error, Error::ReadDirectory { .. }), "{error}");
        }
    }
}

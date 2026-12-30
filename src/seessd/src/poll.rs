//! The readings of the host and of the picked disks: the backlog, the counters and the
//! requests in flight of sysfs, and the values of the SMART log page.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use blockdev::{InFlight, Transferred};
use meminfo::Key;
use shellquote::shell_quote;
use thiserror::Error;

use crate::disks::{self, Controller};
use crate::smart::{self, Health};

/// The host gives no reader of the picked disks, or no first reading. Each message gives
/// the fact, and then the next step.
#[derive(Debug, Error)]
pub enum Error {
    /// The names on the command line pick no correct set of disks.
    #[error(transparent)]
    Pick(#[from] disks::Error),
    /// The command names no disk, and the host has none.
    #[error(
        "this host has no NVMe disk, and seessd shows only NVMe disks\n\n{}",
        disks::LIST_EACH_DISK
    )]
    NoDisk,
    /// A list of disks or a counter cannot be read.
    #[error("{0}\n\n{step}", step = next_step(.0))]
    Unreadable(#[from] blockdev::Error),
}

/// The one command that a person runs next for `error`.
pub fn command_for(error: &blockdev::Error) -> String {
    let quoted = |path: &Path| shell_quote(&path.to_string_lossy());
    match error {
        blockdev::Error::ReadDirectory { path, .. } => format!("ls {}", quoted(path)),
        blockdev::Error::ReadFile { path, .. } | blockdev::Error::Parse { path, .. } => {
            format!("cat {}", quoted(path))
        }
    }
}

/// What a person can do about `error`.
fn next_step(error: &blockdev::Error) -> String {
    let command = command_for(error);
    let works = "Make sure that /sys is mounted, and that this command works:";
    match error {
        blockdev::Error::ReadDirectory { .. } => format!("{works}\n\n    {command}"),
        blockdev::Error::ReadFile { .. } => {
            format!("{works}\n\n    {command}\n\nIf the disk went away, run seessd again.")
        }
        blockdev::Error::Parse { .. } => format!(
            "No fix is known. Report this problem with the output of these commands:\n\n    \
             {command}\n    uname -r"
        ),
    }
}

/// One picked disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// The controller of the disk.
    pub controller: Controller,
    /// The model name.
    pub model: String,
    /// The block devices of the disk. They do not change in a run.
    namespaces: Vec<String>,
}

impl Disk {
    /// Tells if the disk has a block device. A disk with none has no counter, thus its
    /// readings have no rate.
    pub fn has_block_device(&self) -> bool {
        !self.namespaces.is_empty()
    }
}

/// The counters of one disk at one time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counters {
    /// The time of the reading.
    pub at: Instant,
    /// The bytes that each namespace moved since the start of the host.
    pub namespaces: Vec<Transferred>,
}

/// The data that one disk moved between two readings, or in some such times.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Traffic {
    /// The bytes.
    pub bytes: Transferred,
    /// The bytes for each second.
    pub rate: Transferred,
    /// The measured time between the two readings, or the sum of such times.
    pub time: Duration,
}

/// One reading of one disk. The three sources fail independently.
#[derive(Debug)]
pub struct Poll {
    /// The counters of sysfs.
    pub counters: Result<Counters, blockdev::Error>,
    /// The requests in flight of all namespaces together, or `None` when a namespace does
    /// not give them. A sum with no value of one namespace is too low.
    pub in_flight: Option<InFlight>,
    /// The values of the SMART log page.
    pub health: Result<Health, smart::Fault>,
}

/// The data in the memory of the host that waits for its disks, in bytes. Its source,
/// `/proc/meminfo`, does not give it for each disk. `None` is a value that the host does
/// not give.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Backlog {
    /// The data that waits for a write to a disk.
    pub dirty: Option<u64>,
    /// The data that the kernel writes to a disk now.
    pub writeback: Option<u64>,
}

/// One reading of the host and of each picked disk.
#[derive(Debug)]
pub struct Reading {
    /// The time of each value that is not a counter. A counter has a time of its own.
    pub at: Instant,
    /// The backlog of the host.
    pub backlog: Backlog,
    /// The readings of the disks, in the order of the command line.
    pub disks: Vec<Poll>,
}

/// The reader of the picked disks.
#[derive(Debug)]
pub struct Reader {
    /// The file with the memory values of the host.
    memory: PathBuf,
    /// The reader of the block devices.
    block: blockdev::Reader,
    /// The picked disks, in the order of the command line.
    disks: Vec<Disk>,
}

impl Traffic {
    /// The data between the readings `earlier` and `later` of one disk.
    ///
    /// The difference comes first and the sum comes second. Thus a namespace whose
    /// counter decreased counts as 0, and it takes nothing from a different namespace.
    pub fn between(earlier: &Counters, later: &Counters) -> Self {
        let bytes: Transferred = earlier
            .namespaces
            .iter()
            .zip(&later.namespaces)
            .map(|(earlier, later)| later.since(*earlier))
            .sum();
        let time = later.at.saturating_duration_since(earlier.at);
        Self {
            bytes,
            rate: Transferred {
                read: blockdev::per_second(bytes.read, time),
                written: blockdev::per_second(bytes.written, time),
            },
            time,
        }
    }

    /// The bytes of the last `inside` of the time of this traffic, with the bytes spread
    /// evenly over that time. The result rounds down.
    pub fn bytes_of_last(&self, inside: Duration) -> Transferred {
        if inside >= self.time {
            return self.bytes;
        }
        // A product that does not fit in 128 bits needs a time of more than 584 years.
        let part = |bytes: u64| {
            u128::from(bytes)
                .checked_mul(inside.as_nanos())
                .and_then(|product| product.checked_div(self.time.as_nanos()))
                .and_then(|part| u64::try_from(part).ok())
                .unwrap_or(bytes)
        };
        Transferred {
            read: part(self.bytes.read),
            written: part(self.bytes.written),
        }
    }

    /// Takes the traffic of `later`, a time that comes after this one.
    ///
    /// The bytes and the times sum. The rates keep the largest value, thus a merge hides no peak.
    pub fn merge(&mut self, later: Self) {
        self.bytes = [self.bytes, later.bytes].into_iter().sum();
        self.rate.read = self.rate.read.max(later.rate.read);
        self.rate.written = self.rate.written.max(later.rate.written);
        self.time = self.time.saturating_add(later.time);
    }
}

impl Reader {
    /// The reader of the disks that `picked` names, or of each disk, on the host with
    /// the root directory `root`.
    ///
    /// # Errors
    ///
    /// Returns an [`enum@Error`] when `picked` is not correct, when the host has no disk, and
    /// when a directory cannot be read.
    pub fn open(root: &Path, picked: &[String]) -> Result<Self, Error> {
        let existing = disks::existing(root).map_err(|source| blockdev::Error::ReadDirectory {
            path: disks::directory(root),
            source,
        })?;
        let block = blockdev::Reader::new(root);
        let devices = block.physical_disks()?;
        let selected = disks::select(&existing, &devices, picked)?;
        if selected.is_empty() {
            return Err(Error::NoDisk);
        }
        let disks = selected
            .into_iter()
            .map(|controller| Disk {
                controller,
                model: controller.model(root),
                namespaces: controller.namespaces(&devices),
            })
            .collect();
        Ok(Self {
            memory: root.join(meminfo::PATH.trim_start_matches('/')),
            block,
            disks,
        })
    }

    /// The picked disks, in the order of the command line.
    pub fn disks(&self) -> &[Disk] {
        &self.disks
    }

    /// The counters of each disk. `clock` gives the time of each reading.
    ///
    /// # Errors
    ///
    /// Returns the first error of a disk.
    pub fn counters(
        &self,
        mut clock: impl FnMut() -> Instant,
    ) -> Result<Vec<Counters>, blockdev::Error> {
        self.disks
            .iter()
            .map(|disk| self.counters_of(disk, clock()))
            .collect()
    }

    /// One reading of the host. `clock` gives the time of the reading, and then the time
    /// of the counters of each disk. `health` gives the SMART values of a disk.
    ///
    /// The SMART values come last, because a slow disk can delay them.
    pub fn poll(
        &self,
        mut clock: impl FnMut() -> Instant,
        mut health: impl FnMut(Controller) -> Result<Health, smart::Fault>,
    ) -> Reading {
        let at = clock();
        let backlog = self.backlog();
        let of_the_kernel: Vec<_> = self
            .disks
            .iter()
            .map(|disk| (self.in_flight_of(disk), self.counters_of(disk, clock())))
            .collect();
        let disks = of_the_kernel
            .into_iter()
            .zip(&self.disks)
            .map(|((in_flight, counters), disk)| Poll {
                counters,
                in_flight,
                health: health(disk.controller),
            })
            .collect();
        Reading { at, backlog, disks }
    }

    /// The backlog of the host.
    fn backlog(&self) -> Backlog {
        // A file that does not open has no line, thus it gives no value.
        let text = fs::read_to_string(&self.memory).unwrap_or_default();
        Backlog {
            dirty: meminfo::bytes(&text, Key::Dirty).ok(),
            writeback: meminfo::bytes(&text, Key::Writeback).ok(),
        }
    }

    /// The requests in flight of `disk`, or `None` when one of its namespaces does not
    /// give them. A disk with no block device has none.
    fn in_flight_of(&self, disk: &Disk) -> Option<InFlight> {
        if !disk.has_block_device() {
            return None;
        }
        disk.namespaces
            .iter()
            .map(|name| self.block.in_flight(name))
            .sum::<Result<_, _>>()
            .ok()
    }

    /// The counters of `disk` at the time `at`.
    fn counters_of(&self, disk: &Disk, at: Instant) -> Result<Counters, blockdev::Error> {
        let namespaces = disk
            .namespaces
            .iter()
            .map(|name| self.block.transferred(name))
            .collect::<Result<_, _>>()?;
        Ok(Counters { at, namespaces })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use blockdev::testing::{path_of, Tree};

    use super::*;

    /// The bytes of one unit of a counter in sysfs.
    const UNIT: u64 = 512;

    /// The files of one controller with the model `model`.
    fn controller(tree: &Tree, name: &str, model: &str) {
        tree.write(&format!("sys/class/nvme/{name}/model"), model);
    }

    /// The names that a test picks on the command line.
    fn picked(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    /// A host with the disks `nvme0`, which has two namespaces, and `nvme1`, and with a
    /// device that is no NVMe disk.
    fn host() -> Tree {
        let tree = Tree::new();
        controller(&tree, "nvme0", "First\n");
        controller(&tree, "nvme1", "Second\n");
        tree.disk("nvme0n1", 100, 1000);
        tree.disk("nvme0n2", 10, 20);
        tree.disk("nvme1n1", 7, 8);
        tree.disk("sda", 1, 1);
        tree
    }

    /// The seconds `seconds` after `start`, one for each look at the clock.
    fn clock(start: Instant, seconds: &[u64]) -> impl FnMut() -> Instant {
        let mut times: Vec<Instant> = seconds
            .iter()
            .rev()
            .map(|second| start + Duration::from_secs(*second))
            .collect();
        move || {
            times
                .pop()
                .expect("a look at the clock that the test expects")
        }
    }

    /// The bytes or the rates of `read` and `written` units.
    fn units(read: u64, written: u64) -> Transferred {
        Transferred {
            read: read * UNIT,
            written: written * UNIT,
        }
    }

    /// The rate comes from the measured time, and the two namespaces of `nvme0` sum.
    #[test]
    fn two_readings_give_the_bytes_and_the_rates_of_each_disk() {
        let tree = host();
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        let start = Instant::now();
        let earlier = reader.counters(clock(start, &[0, 0])).expect("counters");
        tree.device("nvme0n1", 300, 9000);
        tree.device("nvme0n2", 30, 60);
        tree.device("nvme1n1", 7, 38);
        let later = reader.counters(clock(start, &[4, 5])).expect("counters");

        let traffic: Vec<Traffic> = earlier
            .iter()
            .zip(&later)
            .map(|(earlier, later)| Traffic::between(earlier, later))
            .collect();
        assert_eq!(
            traffic,
            [
                Traffic {
                    bytes: units(220, 8040),
                    rate: units(55, 2010),
                    time: Duration::from_secs(4),
                },
                Traffic {
                    bytes: units(0, 30),
                    rate: units(0, 6),
                    time: Duration::from_secs(5),
                },
            ]
        );
    }

    /// The counter of one namespace decreased, for example after a reset. The other
    /// namespace and the other counter keep their data.
    #[test]
    fn a_counter_that_decreases_gives_0() {
        let tree = host();
        let reader = Reader::open(tree.root(), &picked(&["nvme0"])).expect("a reader");
        let start = Instant::now();
        let earlier = reader.counters(clock(start, &[0])).expect("counters");
        tree.device("nvme0n1", 104, 3);
        tree.device("nvme0n2", 10, 28);
        let later = reader.counters(clock(start, &[2])).expect("counters");
        let traffic = Traffic::between(
            earlier.first().expect("one disk"),
            later.first().expect("one disk"),
        );
        assert_eq!(
            traffic,
            Traffic {
                bytes: units(4, 8),
                rate: units(2, 4),
                time: Duration::from_secs(2),
            }
        );
    }

    #[test]
    fn two_readings_at_the_same_time_cause_no_panic() {
        let at = Instant::now();
        let counters = |bytes| Counters {
            at,
            namespaces: vec![units(bytes, bytes)],
        };
        let traffic = Traffic::between(&counters(1), &counters(2));
        assert_eq!(traffic.bytes, units(1, 1));
    }

    /// The product of the bytes written and the nanoseconds of such a time is more than a
    /// `u128` holds. The part is then all of the bytes.
    #[test]
    fn the_part_of_the_longest_time_causes_no_panic() {
        let traffic = Traffic {
            bytes: units(8, u64::MAX / UNIT),
            time: Duration::MAX,
            ..Traffic::default()
        };
        let part = traffic.bytes_of_last(Duration::MAX / 2);
        assert_eq!(part.read, traffic.bytes.read / 2 - 1);
        assert_eq!(part.written, traffic.bytes.written);
    }

    #[test]
    fn the_disks_have_their_model_and_the_order_of_the_command_line() {
        let tree = host();
        for (names, expected) in [
            (
                &["nvme1", "nvme0n1"][..],
                &["nvme1 Second", "nvme0 First"][..],
            ),
            (&[], &["nvme0 First", "nvme1 Second"]),
        ] {
            let reader = Reader::open(tree.root(), &picked(names)).expect("a reader");
            let disks: Vec<String> = reader
                .disks()
                .iter()
                .map(|disk| format!("{} {}", disk.controller, disk.model))
                .collect();
            assert_eq!(disks, expected);
        }
    }

    /// Each source of each disk fails alone.
    #[test]
    fn a_disk_that_fails_does_not_stop_the_other_disk() {
        let tree = host();
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        tree.remove(&path_of("nvme0n2", "stat"));
        let start = Instant::now();
        let order = RefCell::new(Vec::new());
        let mut clock = clock(start, &[0, 1, 2]);
        let reading = reader.poll(
            || {
                order.borrow_mut().push("clock".to_owned());
                clock()
            },
            |controller| {
                order.borrow_mut().push(controller.to_string());
                Err(smart::Fault::NeedsRoot)
            },
        );
        assert_eq!(
            *order.borrow(),
            ["clock", "clock", "clock", "nvme0", "nvme1"]
        );
        assert_eq!(reading.at, start);

        let [first, second] = &reading.disks[..] else {
            panic!("one poll for each disk: {reading:?}");
        };
        let error = first.counters.as_ref().expect_err("no counters");
        let path = tree.root().join(path_of("nvme0n2", "stat"));
        assert!(
            error
                .to_string()
                .starts_with(&format!("cannot read {}: ", path.display())),
            "{error}"
        );
        let counters = second.counters.as_ref().expect("counters");
        assert_eq!(counters.at, start + Duration::from_secs(2));
        assert_eq!(counters.namespaces, [units(7, 8)]);
        assert!(second.health.is_err());
    }

    /// The path of the file with the memory values, relative to a root.
    fn memory_file() -> &'static str {
        meminfo::PATH.trim_start_matches('/')
    }

    /// One reading of `reader`, with no SMART values.
    fn read(reader: &Reader) -> Reading {
        reader.poll(Instant::now, |_| Err(smart::Fault::NeedsRoot))
    }

    #[test]
    fn a_reading_has_the_backlog_of_the_host_in_bytes() {
        let tree = host();
        tree.write(
            memory_file(),
            "MemTotal: 62258444 kB\nDirty: 1153434 kB\nWriteback: 10240 kB\nWritebackTmp: 7 kB\n",
        );
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        assert_eq!(
            read(&reader).backlog,
            Backlog {
                dirty: Some(1_153_434 * 1024),
                writeback: Some(10_240 * 1024),
            }
        );
    }

    /// Each value fails alone, and no failure stops the reading of the disks.
    #[test]
    fn a_memory_value_that_the_host_does_not_give_is_none() {
        let tree = host();
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        let backlog = |dirty, writeback| Backlog { dirty, writeback };
        for (text, expected) in [
            ("Writeback: 2 kB\n", backlog(None, Some(2048))),
            ("Dirty: 1 kB\n", backlog(Some(1024), None)),
            ("Dirty: x kB\nWriteback: 2 kB\n", backlog(None, Some(2048))),
            ("", backlog(None, None)),
        ] {
            tree.write(memory_file(), text);
            let reading = read(&reader);
            assert_eq!(reading.backlog, expected, "{text:?}");
            assert_eq!(reading.disks.len(), 2, "{text:?}");
        }
        tree.remove(memory_file());
        assert_eq!(read(&reader).backlog, Backlog::default());
    }

    /// Gives the device `name` the requests in flight `reads` and `writes`.
    fn set_in_flight(tree: &Tree, name: &str, reads: u64, writes: u64) {
        let text = format!("{reads:>9}{writes:>9}\n");
        tree.write(&path_of(name, "inflight"), &text);
    }

    /// The requests in flight of each disk of `reader`.
    fn in_flight(reader: &Reader) -> Vec<Option<InFlight>> {
        let reading = read(reader);
        reading.disks.iter().map(|disk| disk.in_flight).collect()
    }

    /// The device `sda` is no NVMe disk, thus its requests count for no disk.
    #[test]
    fn the_requests_in_flight_of_the_namespaces_of_a_controller_sum() {
        let tree = host();
        set_in_flight(&tree, "nvme0n1", 1, 70);
        set_in_flight(&tree, "nvme0n2", 2, 6);
        set_in_flight(&tree, "nvme1n1", 0, 5);
        let requests = |reads, writes| Some(InFlight { reads, writes });
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        assert_eq!(in_flight(&reader), [requests(3, 76), requests(0, 5)]);
        let reader = Reader::open(tree.root(), &picked(&["nvme1", "nvme0"])).expect("a reader");
        assert_eq!(in_flight(&reader), [requests(0, 5), requests(3, 76)]);
    }

    /// The sum of the other namespace alone is too low. The counters of the disk and the
    /// other disk keep their values.
    #[test]
    fn a_disk_with_an_absent_file_of_the_requests_in_flight_has_none() {
        let tree = host();
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        let other = Some(InFlight {
            reads: 3,
            writes: 157,
        });
        let file = path_of("nvme0n2", "inflight");
        tree.write(&file, "1\n");
        assert_eq!(in_flight(&reader), [None, other]);
        tree.remove(&file);
        assert_eq!(in_flight(&reader), [None, other]);
        for disk in read(&reader).disks {
            assert!(disk.counters.is_ok(), "{disk:?}");
        }
    }

    /// A sum of no namespace is 0, which is not true.
    #[test]
    fn a_disk_with_no_block_device_has_no_requests_in_flight() {
        let tree = host();
        controller(&tree, "nvme2", "Third\n");
        let reader = Reader::open(tree.root(), &picked(&["nvme1", "nvme2"])).expect("a reader");
        assert!(matches!(in_flight(&reader)[..], [Some(_), None]));
    }

    /// A controller with no namespace has only its entry in the class directory. Its
    /// reading has no counter and no error.
    #[test]
    fn a_controller_with_no_namespace_is_a_disk_with_no_block_device() {
        let tree = host();
        controller(&tree, "nvme2", "Third\n");
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        let devices: Vec<bool> = reader.disks().iter().map(Disk::has_block_device).collect();
        assert_eq!(devices, [true, true, false]);
        let counters = reader.counters(Instant::now).expect("counters");
        let third = counters.last().expect("three disks");
        assert_eq!(third.namespaces, []);
    }

    /// The text of the error of a reader of `names` on the host `tree`.
    fn error(tree: &Tree, names: &[&str]) -> String {
        Reader::open(tree.root(), &picked(names))
            .expect_err("no reader")
            .to_string()
    }

    #[test]
    fn a_wrong_name_and_a_host_with_no_disk_are_errors() {
        let text = error(&host(), &["sda"]);
        assert!(
            text.starts_with("this host has no NVMe disk `sda`"),
            "{text}"
        );
        assert_eq!(
            error(&Tree::new(), &[]),
            "this host has no NVMe disk, and seessd shows only NVMe disks\n\nTo see each disk of \
             this host, run this command:\n\n    lsblk --nodeps -o NAME,TRAN,MODEL"
        );
    }

    /// The controller `nvme0` exists, and the device `nvme0n9` does not.
    #[test]
    fn a_name_of_a_device_that_the_host_does_not_have_is_an_error() {
        let text = error(&host(), &["nvme0n9"]);
        assert!(
            text.starts_with("this host has no NVMe disk `nvme0n9`"),
            "{text}"
        );
    }

    #[test]
    fn a_list_of_controllers_that_does_not_open_gives_its_path_and_a_command() {
        let tree = Tree::new();
        tree.write("sys/class/nvme", "a file, and not a directory");
        let text = error(&tree, &[]);
        let directory = tree.root().join("sys/class/nvme");
        let directory = directory.display();
        assert!(
            text.starts_with(&format!("cannot read {directory}: ")),
            "{text}"
        );
        assert!(
            text.ends_with(&format!(
                "\n\nMake sure that /sys is mounted, and that this command works:\n\n    ls \
                 '{directory}'"
            )),
            "{text}"
        );
    }

    #[test]
    fn each_error_of_a_block_device_has_its_command() {
        let path = || "/a dir/file".into();
        let failed = || std::io::Error::from_raw_os_error(5);
        for (error, expected) in [
            (
                blockdev::Error::ReadDirectory {
                    path: path(),
                    source: failed(),
                },
                "ls '/a dir/file'",
            ),
            (
                blockdev::Error::ReadFile {
                    path: path(),
                    source: failed(),
                },
                "cat '/a dir/file'",
            ),
            (
                blockdev::Error::Parse {
                    path: path(),
                    fault: blockdev::Fault::TooFewFields {
                        found: 2,
                        needed: 7,
                    },
                },
                "cat '/a dir/file'",
            ),
        ] {
            assert_eq!(command_for(&error), expected, "{error}");
        }
    }

    #[test]
    fn a_counter_that_does_not_parse_or_open_gives_the_next_step() {
        let tree = host();
        let path = path_of("nvme1n1", "stat");
        let file = tree.root().join(&path);
        let file = file.display();
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        let text = || {
            let error = reader.counters(Instant::now).expect_err("no counters");
            Error::from(error).to_string()
        };

        tree.write(&path, "1 2\n");
        let parse = text();
        assert!(
            parse.starts_with(&format!("cannot parse {file}: ")),
            "{parse}"
        );
        assert!(
            parse.ends_with(&format!(
                "\n\nNo fix is known. Report this problem with the output of these commands:\n\n    \
                 cat '{file}'\n    uname -r"
            )),
            "{parse}"
        );

        tree.remove(&path);
        let read = text();
        assert!(read.starts_with(&format!("cannot read {file}: ")), "{read}");
        assert!(
            read.ends_with(&format!(
                "\n\nMake sure that /sys is mounted, and that this command works:\n\n    cat \
                 '{file}'\n\nIf the disk went away, run seessd again."
            )),
            "{read}"
        );
    }
}

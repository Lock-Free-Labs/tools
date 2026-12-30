//! What the screen knows of each disk: the newest good values, the traffic of the
//! window, and the errors of the newest reading.
//!
//! This module reads no file and no clock.

use std::time::{Duration, Instant};

use blockdev::Transferred;

use crate::poll::{Counters, Disk, Poll, Traffic};
use crate::smart::{Fault, Health};

/// The samples that a window holds, approximately. Each frame visits each sample.
/// 4096 is much more than the columns of a wide terminal, and the default window of 15m
/// with the shortest interval of 250ms stays below it.
const MOST_SAMPLES: u32 = 4096;

/// The history of each disk of one run.
#[derive(Debug)]
pub struct History {
    /// The disks, in the order of the command line.
    disks: Vec<DiskHistory>,
}

/// The history of one disk.
#[derive(Debug)]
pub struct DiskHistory {
    /// The disk.
    disk: Disk,
    /// The length of the history.
    window: Duration,
    /// The time of the first reading.
    start: Instant,
    /// The newest counters that did not fail.
    last: Counters,
    /// The rates between the two newest readings that did not fail.
    rate: Transferred,
    /// The traffic of the readings of the window. A sample holds the sum of its bytes
    /// and the largest of its rates.
    samples: timeseries::History<Traffic>,
    /// The error of the newest reading of the counters, if it failed.
    error: Option<blockdev::Error>,
    /// The SMART values.
    smart: Smart,
}

/// The SMART values of one disk.
#[derive(Debug)]
struct Smart {
    /// The newest good values. Before the first good values, the newest fault.
    shown: Result<Health, Fault>,
    /// The fault of the newest reading, when `shown` holds older good values.
    fault: Option<Fault>,
}

impl History {
    /// Makes the history of the last `window` from the first two readings of `disks`.
    ///
    /// # Errors
    ///
    /// Returns the error of the counters of `later`, because one reading gives no rate.
    pub fn new(
        window: Duration,
        disks: &[Disk],
        earlier: Vec<Counters>,
        later: Vec<Poll>,
    ) -> Result<Self, blockdev::Error> {
        let disks = disks
            .iter()
            .zip(earlier)
            .zip(later)
            .map(|((disk, earlier), later)| {
                let last = later.counters?;
                let traffic = Traffic::between(&earlier, &last);
                let mut samples = timeseries::History::new(window, last.at);
                samples.push(last.at, traffic);
                Ok(DiskHistory {
                    disk: disk.clone(),
                    window,
                    start: earlier.at,
                    rate: traffic.rate,
                    samples,
                    last,
                    error: None,
                    smart: Smart {
                        shown: later.health,
                        fault: None,
                    },
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { disks })
    }

    /// Takes one reading of each disk, in the order of the disks.
    ///
    /// A value that failed keeps its last good value, and its error shows until the next
    /// good one.
    pub fn record(&mut self, polls: Vec<Poll>) {
        for (disk, poll) in self.disks.iter_mut().zip(polls) {
            disk.record(poll);
        }
    }

    /// The disks, in the order of the command line.
    pub fn disks(&self) -> &[DiskHistory] {
        &self.disks
    }
}

impl DiskHistory {
    /// Takes one reading of the disk.
    fn record(&mut self, poll: Poll) {
        self.error = match poll.counters {
            Ok(counters) => {
                let traffic = Traffic::between(&self.last, &counters);
                self.rate = traffic.rate;
                self.samples.push_merged(
                    counters.at,
                    traffic,
                    self.window / MOST_SAMPLES,
                    Traffic::merge,
                );
                self.last = counters;
                None
            }
            Err(error) => Some(error),
        };
        self.smart.record(poll.health);
    }

    /// The disk.
    pub fn disk(&self) -> &Disk {
        &self.disk
    }

    /// The newest good SMART values, or the reason why the disk gave none yet.
    pub fn smart(&self) -> Result<&Health, &Fault> {
        self.smart.shown.as_ref()
    }

    /// The rates between the two newest good readings, in bytes for each second.
    pub fn rate(&self) -> Transferred {
        self.rate
    }

    /// The bytes that the disk moved in the window.
    pub fn bytes(&self) -> Transferred {
        self.samples.iter().map(|sample| sample.bytes).sum()
    }

    /// The time that [`bytes`](Self::bytes) covers: the window, or the time since the
    /// start of a run that is shorter.
    pub fn covered(&self) -> Duration {
        let run = self.last.at.saturating_duration_since(self.start);
        run.min(self.window)
    }

    /// The largest rates of each of `count` columns of the window at `now`, or `None`
    /// for a column with no reading.
    pub fn peaks(&self, now: Instant, count: usize) -> Vec<Option<Transferred>> {
        self.samples
            .columns(now, count)
            .iter()
            .map(|column| {
                let peaks = column.iter().copied().reduce(|mut held, later| {
                    held.merge(later);
                    held
                });
                peaks.map(|traffic| traffic.rate)
            })
            .collect()
    }

    /// The errors of the newest reading. The values on the screen are then older.
    pub fn errors(&self) -> Vec<String> {
        let counters = self.error.as_ref().map(ToString::to_string);
        let smart = self.smart.fault.as_ref().map(ToString::to_string);
        counters
            .into_iter()
            .chain(smart)
            .map(|error| format!("{}: {error}", self.disk.controller))
            .collect()
    }
}

impl Smart {
    /// Takes one reading of the values.
    fn record(&mut self, health: Result<Health, Fault>) {
        self.fault = match health {
            Err(fault) if self.shown.is_ok() => Some(fault),
            newest => {
                self.shown = newest;
                None
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use blockdev::testing::Tree;

    use super::*;
    use crate::poll::Reader;
    use crate::smart::DataUnits;

    /// The window of the histories here: 10 columns of 1 s.
    const WINDOW: Duration = Duration::from_secs(10);

    /// The disks `nvme0` and `nvme1`.
    fn two_disks() -> Vec<Disk> {
        let tree = Tree::new();
        for name in ["nvme0", "nvme1"] {
            tree.write(&format!("sys/class/nvme/{name}/model"), "A model\n");
        }
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        reader.disks().to_vec()
    }

    /// The time `millis` after `start`.
    fn after(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    /// The counters of a disk that read `read` bytes and wrote `written` bytes.
    fn counters(at: Instant, read: u64, written: u64) -> Counters {
        Counters {
            at,
            namespaces: vec![moved(read, written)],
        }
    }

    /// The bytes, or the rates, of the reads and of the writes.
    fn moved(read: u64, written: u64) -> Transferred {
        Transferred { read, written }
    }

    /// Good SMART values with the temperature `temperature`.
    fn health(temperature: i32) -> Health {
        Health {
            temperature,
            spare: 100,
            spare_threshold: 10,
            used: 7,
            read: DataUnits(1),
            written: DataUnits(2),
        }
    }

    /// An error of a counter.
    fn unreadable() -> blockdev::Error {
        blockdev::Reader::new(Path::new("/this/root/does/not/exist"))
            .transferred("nvme0n1")
            .expect_err("an error")
    }

    /// A good reading: the bytes read and written at the time `at`.
    fn good(at: Instant, read: u64, written: u64) -> Poll {
        Poll {
            counters: Ok(counters(at, read, written)),
            health: Ok(health(41)),
        }
    }

    /// The history of one disk, whose first two readings are at `start` and 1 s later.
    /// It wrote 100 bytes and read 10 bytes between them.
    fn history(start: Instant, window: Duration) -> History {
        let disks = two_disks();
        History::new(
            window,
            disks.get(..1).expect("one disk"),
            vec![counters(start, 1000, 1000)],
            vec![good(after(start, 1000), 1010, 1100)],
        )
        .expect("a history")
    }

    /// The one disk of `history`.
    fn only(history: &History) -> &DiskHistory {
        let [disk] = history.disks() else {
            panic!("one disk: {history:?}");
        };
        disk
    }

    #[test]
    fn the_first_two_readings_give_a_rate() {
        let start = Instant::now();
        let history = history(start, WINDOW);
        let disk = only(&history);
        assert_eq!(disk.disk().controller.to_string(), "nvme0");
        assert_eq!(disk.rate(), moved(10, 100));
        assert_eq!(disk.bytes(), moved(10, 100));
        assert_eq!(disk.covered(), Duration::from_secs(1));
        assert_eq!(disk.smart().expect("values"), &health(41));
        assert!(disk.errors().is_empty());
    }

    #[test]
    fn a_first_reading_that_fails_gives_no_history() {
        let start = Instant::now();
        let disks = two_disks();
        let poll = Poll {
            counters: Err(unreadable()),
            health: Ok(health(41)),
        };
        let result = History::new(
            WINDOW,
            disks.get(..1).expect("one disk"),
            vec![counters(start, 0, 0)],
            vec![poll],
        );
        assert!(result.is_err());
    }

    /// The rate is that of the two newest readings, and the bytes are those of the
    /// window. The first sample, with 100 bytes at 1 s, leaves after 11 s.
    #[test]
    fn the_bytes_are_those_of_the_window() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        history.record(vec![good(after(start, 3000), 1010, 1500)]);
        assert_eq!(only(&history).rate(), moved(0, 200));
        assert_eq!(only(&history).bytes(), moved(10, 500));
        assert_eq!(only(&history).covered(), Duration::from_secs(3));

        history.record(vec![good(after(start, 11_000), 1010, 1500)]);
        assert_eq!(only(&history).rate(), moved(0, 0));
        assert_eq!(only(&history).bytes(), moved(10, 500));
        assert_eq!(only(&history).covered(), WINDOW);

        history.record(vec![good(after(start, 12_000), 1012, 1500)]);
        assert_eq!(only(&history).bytes(), moved(2, 400));
        assert_eq!(only(&history).covered(), WINDOW);
    }

    /// The next good reading covers the time of the failed one, thus no byte is lost.
    #[test]
    fn a_failed_reading_keeps_the_last_good_numbers() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        history.record(vec![Poll {
            counters: Err(unreadable()),
            health: Ok(health(43)),
        }]);
        let disk = only(&history);
        assert_eq!(disk.rate(), moved(10, 100));
        assert_eq!(disk.bytes(), moved(10, 100));
        assert_eq!(disk.errors(), [format!("nvme0: {}", unreadable())]);
        assert_eq!(disk.smart().expect("values"), &health(43));

        history.record(vec![good(after(start, 5000), 1010, 1500)]);
        let disk = only(&history);
        assert_eq!(disk.rate(), moved(0, 100));
        assert_eq!(disk.bytes(), moved(10, 500));
        assert!(disk.errors().is_empty());
    }

    #[test]
    fn a_smart_fault_after_good_values_is_an_error_and_the_values_stay() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        history.record(vec![Poll {
            health: Err(Fault::NeedsRoot),
            ..good(after(start, 2000), 1010, 1200)
        }]);
        let disk = only(&history);
        assert_eq!(disk.smart().expect("the last values"), &health(41));
        assert_eq!(disk.errors(), ["nvme0: SMART data needs root"]);
        assert_eq!(disk.bytes(), moved(10, 200));

        history.record(vec![good(after(start, 3000), 1010, 1200)]);
        assert!(only(&history).errors().is_empty());
    }

    /// A disk that never gave SMART values has no old value to keep. The fault is then
    /// in the place of the values, and it is no error above the disks.
    #[test]
    fn a_smart_fault_with_no_good_values_is_in_the_place_of_the_values() {
        let start = Instant::now();
        let no_smart = |poll| Poll {
            health: Err(Fault::NeedsRoot),
            ..poll
        };
        let disks = two_disks();
        let mut history = History::new(
            WINDOW,
            disks.get(..1).expect("one disk"),
            vec![counters(start, 0, 0)],
            vec![no_smart(good(after(start, 1000), 0, 0))],
        )
        .expect("a history");
        history.record(vec![no_smart(good(after(start, 2000), 0, 5))]);
        let disk = only(&history);
        assert!(matches!(disk.smart(), Err(Fault::NeedsRoot)));
        assert!(disk.errors().is_empty());
        assert_eq!(disk.rate(), moved(0, 5));

        history.record(vec![good(after(start, 3000), 0, 5)]);
        assert_eq!(only(&history).smart().expect("values"), &health(41));
    }

    #[test]
    fn a_disk_that_fails_does_not_stop_the_other_disk() {
        let start = Instant::now();
        let disks = two_disks();
        let mut history = History::new(
            WINDOW,
            &disks,
            vec![counters(start, 0, 0), counters(start, 0, 0)],
            vec![
                good(after(start, 1000), 0, 1),
                good(after(start, 1000), 0, 2),
            ],
        )
        .expect("a history");
        history.record(vec![
            Poll {
                counters: Err(unreadable()),
                health: Ok(health(41)),
            },
            good(after(start, 2000), 0, 32),
        ]);
        let rates: Vec<Transferred> = history.disks().iter().map(DiskHistory::rate).collect();
        assert_eq!(rates, [moved(0, 1), moved(0, 30)]);
        let errors: Vec<usize> = history
            .disks()
            .iter()
            .map(|disk| disk.errors().len())
            .collect();
        assert_eq!(errors, [1, 0]);
    }

    /// A column holds the largest rate of its readings, thus a short peak stays
    /// visible. A column with no reading is empty, and it is not 0.
    #[test]
    fn a_column_shows_the_largest_rates_of_its_readings() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        for (millis, read, written) in [
            (3250, 1010, 1100),
            (3500, 1010, 1300),
            (3750, 1020, 1301),
            (6500, 1020, 1301),
        ] {
            history.record(vec![good(after(start, millis), read, written)]);
        }
        assert_eq!(
            only(&history).peaks(after(start, 7000), 10),
            [
                None,
                None,
                None,
                None,
                Some(moved(10, 100)),
                None,
                Some(moved(40, 800)),
                None,
                None,
                Some(moved(0, 0)),
            ]
        );
    }

    /// The window of 4096 s merges the readings of 1 s. The sample keeps the sum of the
    /// bytes and the largest rates.
    #[test]
    fn a_long_window_loses_no_byte_and_no_peak() {
        let start = Instant::now();
        let mut history = history(start, Duration::from_secs(4096));
        for (millis, read, written) in [
            (1250, 1010, 1200),
            (1500, 1060, 1200),
            (1750, 1060, 1201),
            (2000, 1060, 1201),
        ] {
            history.record(vec![good(after(start, millis), read, written)]);
        }
        let disk = only(&history);
        assert_eq!(disk.samples.iter().count(), 2);
        assert_eq!(disk.bytes(), moved(60, 201));
        assert_eq!(disk.peaks(after(start, 2000), 1), [Some(moved(200, 400))]);
    }
}

//! What the live view knows: the newest estimate, the readings of the window, and
//! the error of the last reading.
//!
//! This module reads no file and no clock. Each instant comes from the caller.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use blockdev::InFlight;
use timeseries::Column;

use crate::estimate::{Estimate, State, Writers};
use crate::reader::{self, Reading, Timed};

/// The time that the rates and the trend cover. A rate over 1 second has too much
/// noise.
const RATE_SPAN: Duration = Duration::from_secs(5);

/// The samples that a window holds, approximately. Each frame visits each sample
/// for the columns and for each row, and `dca` runs on hosts with little free
/// memory. Thus a long window must not keep each reading. 4096 is much more than
/// the columns of a wide terminal. The default window of 15m with the shortest
/// interval of 250ms stays below it.
const MOST_SAMPLES: u32 = 4096;

/// The values that the rows draw, of one reading or of some close readings.
#[derive(Debug)]
struct Sample {
    /// The dirty bytes.
    dirty: u64,
    /// The writeback bytes.
    writeback: u64,
    /// The backlog was above the freerun ceiling, thus writers waited.
    writers_wait: bool,
    /// The state of the backlog, with the time to drain.
    state: State,
    /// The requests in flight of each device, in the order of the reader.
    in_flight: Vec<InFlight>,
}

/// What one row shows in one column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cell {
    /// The column has no reading.
    Empty,
    /// The largest value of the readings of the column.
    Level(f64),
    /// The same, and the backlog was above the freerun ceiling in the column.
    AboveCeiling(f64),
    /// The disk did not write in the column, and the backlog was above the
    /// background limit.
    Stalled,
}

impl Sample {
    /// The values of the later reading of `estimate`.
    fn of(estimate: &Estimate) -> Self {
        Self {
            dirty: estimate.dirty,
            writeback: estimate.writeback,
            writers_wait: estimate.writers != Writers::Run,
            state: estimate.state,
            in_flight: estimate
                .devices
                .iter()
                .map(|device| InFlight {
                    reads: device.reads_in_flight,
                    writes: device.writes_in_flight,
                })
                .collect(),
        }
    }

    /// Takes the values of `later`, a reading that is close to this one.
    ///
    /// A column shows the largest value of its samples. Thus this sample keeps the
    /// largest value of each row, and a merge hides no peak. A stall replaces each
    /// other state, and a time to drain replaces [`State::Held`] and
    /// [`State::Clear`].
    fn merge(&mut self, later: Sample) {
        self.dirty = self.dirty.max(later.dirty);
        self.writeback = self.writeback.max(later.writeback);
        self.writers_wait |= later.writers_wait;
        self.state = match (self.state, later.state) {
            (State::Stalled, _) | (_, State::Stalled) => State::Stalled,
            (State::Draining(first), State::Draining(second)) => State::Draining(first.max(second)),
            (State::Draining(time), _) | (_, State::Draining(time)) => State::Draining(time),
            (State::Held | State::Clear, held_or_clear) => held_or_clear,
        };
        for (index, requests) in later.in_flight.into_iter().enumerate() {
            match self.in_flight.get_mut(index) {
                Some(most) => {
                    most.reads = most.reads.max(requests.reads);
                    most.writes = most.writes.max(requests.writes);
                }
                // The device came after the first reading of this sample.
                None => self.in_flight.push(requests),
            }
        }
    }
}

/// The history of one run of the live view.
#[derive(Debug)]
pub struct History {
    /// The length of the history.
    window: Duration,
    /// The reading that the rates start from.
    start: Timed,
    /// The readings after `start`, oldest first.
    recent: VecDeque<Timed>,
    /// The values of the readings of the window. Readings that are less than the
    /// window / [`MOST_SAMPLES`] apart share one sample.
    samples: timeseries::History<Sample>,
    /// The estimate at the newest reading that did not fail.
    newest: Estimate,
    /// The message of the newest reading, if it failed.
    error: Option<String>,
}

impl History {
    /// Makes the history of the last `window` from its first two readings.
    ///
    /// One reading gives no rate, thus it gives no state and no time to drain. The
    /// rows start at the reading `later`.
    pub fn new(window: Duration, earlier: Timed, later: Timed) -> Self {
        let newest = Estimate::between_timed(&earlier, &later);
        let mut samples = timeseries::History::new(window, later.0);
        samples.push(later.0, Sample::of(&newest));
        Self {
            window,
            start: earlier,
            recent: VecDeque::from([later]),
            samples,
            newest,
            error: None,
        }
    }

    /// Takes the result of the reading at `at`.
    ///
    /// The rates and the trend cover the time from the oldest reading of the last
    /// [`RATE_SPAN`]. If no other reading is in that time, they cover the time from
    /// the reading before this one.
    ///
    /// A failed reading changes only [`error`](Self::error), thus the last good
    /// values stay. The next good reading removes the error.
    pub fn record(&mut self, at: Instant, outcome: Result<Reading, reader::Error>) {
        let reading = match outcome {
            Ok(reading) => (at, reading),
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        while at.saturating_duration_since(self.start.0) > RATE_SPAN {
            let Some(next) = self.recent.pop_front() else {
                break;
            };
            self.start = next;
        }
        self.newest = Estimate::between_timed(&self.start, &reading);
        self.samples.push_merged(
            at,
            Sample::of(&self.newest),
            self.window / MOST_SAMPLES,
            Sample::merge,
        );
        self.recent.push_back(reading);
        self.error = None;
    }

    /// The length of the history.
    pub fn window(&self) -> Duration {
        self.window
    }

    /// The estimate at the newest reading that did not fail.
    pub fn newest(&self) -> &Estimate {
        &self.newest
    }

    /// The message of the newest reading, if it failed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The readings of the window at `now`, in `count` columns.
    pub fn columns(&self, now: Instant, count: usize) -> Columns<'_> {
        Columns(self.samples.columns(now, count))
    }
}

/// The readings of the window in columns, oldest first. Each method gives one row.
///
/// A cell holds the largest value of its column, thus a short peak stays visible.
#[derive(Debug)]
pub struct Columns<'a>(Vec<Column<'a, Sample>>);

impl Columns<'_> {
    /// The dirty bytes.
    pub fn dirty(&self) -> Vec<Cell> {
        self.row(|column| {
            let level = largest(column, |sample| Some(sample.dirty as f64));
            match level {
                Cell::Level(value) if column.iter().any(|sample| sample.writers_wait) => {
                    Cell::AboveCeiling(value)
                }
                other => other,
            }
        })
    }

    /// The writeback bytes.
    pub fn writeback(&self) -> Vec<Cell> {
        self.row(|column| largest(column, |sample| Some(sample.writeback as f64)))
    }

    /// The seconds that the disks need to write the backlog. A backlog of 0 and a
    /// backlog that the kernel holds count as 0.
    pub fn time_to_drain(&self) -> Vec<Cell> {
        self.row(|column| {
            if column.iter().any(|sample| sample.state == State::Stalled) {
                return Cell::Stalled;
            }
            largest(column, |sample| match sample.state {
                State::Draining(time) => Some(time.as_secs_f64()),
                State::Clear | State::Held => Some(0.0),
                State::Stalled => None,
            })
        })
    }

    /// The reads in flight of the device at `index`, in the order of the reader.
    pub fn reads(&self, index: usize) -> Vec<Cell> {
        self.in_flight(index, |requests| requests.reads)
    }

    /// The writes in flight of the device at `index`, in the order of the reader.
    pub fn writes(&self, index: usize) -> Vec<Cell> {
        self.in_flight(index, |requests| requests.writes)
    }

    /// One count of the requests in flight of the device at `index`.
    fn in_flight(&self, index: usize, count: fn(&InFlight) -> u64) -> Vec<Cell> {
        self.row(|column| {
            largest(column, |sample| {
                sample
                    .in_flight
                    .get(index)
                    .map(|requests| count(requests) as f64)
            })
        })
    }

    /// One cell for each column.
    fn row(&self, cell: impl Fn(&Column<'_, Sample>) -> Cell) -> Vec<Cell> {
        self.0.iter().map(cell).collect()
    }
}

/// The largest value that `value` gives for a sample of `column`.
fn largest(column: &Column<'_, Sample>, value: impl Fn(&Sample) -> Option<f64>) -> Cell {
    column
        .iter()
        .filter_map(value)
        .reduce(f64::max)
        .map_or(Cell::Empty, Cell::Level)
}

#[cfg(test)]
mod tests {
    use blockdev::Transferred;

    use super::*;
    use crate::estimate::Trend;
    use crate::reader::Device;
    use crate::sources::Thresholds;

    /// The bytes of one page of the readings here.
    const PAGE: u64 = 4096;

    /// The bytes of 1000 pages. The background limit is 10 of them, the freerun
    /// ceiling is 20 of them, and the hard limit is 30 of them.
    const UNIT: u64 = 1000 * PAGE;

    /// The window of the histories here: 10 columns of 1 s, or 5 columns of 2 s.
    const WINDOW: Duration = Duration::from_secs(10);

    /// A reading with `dirty` units, and with one device that wrote `written` units
    /// since its start.
    fn reading(dirty: u64, written: u64) -> Reading {
        Reading {
            dirty: dirty * UNIT,
            writeback: 0,
            thresholds: Thresholds {
                background: 10_000,
                hard: 30_000,
            },
            page_size: PAGE,
            devices: vec![device("sda", written, 0, 0)],
        }
    }

    /// A device that wrote `written` units since its start.
    fn device(name: &str, written: u64, reads: u64, writes: u64) -> Device {
        Device {
            name: name.to_owned(),
            transferred: Transferred {
                read: 0,
                written: written * UNIT,
            },
            in_flight: InFlight { reads, writes },
        }
    }

    /// The error of a reading that fails.
    fn failure() -> reader::Error {
        reader::Error::UnknownDevice {
            name: "sda".to_owned(),
            directory: blockdev::PATH.into(),
            entries: Vec::new(),
        }
    }

    /// The second `second` of a test. The first one is -1, which is `start`, thus the
    /// first reading of a test can come before the second 0.
    fn after(start: Instant, second: f64) -> Instant {
        start + Duration::from_secs_f64(second + 1.0)
    }

    /// The history of `readings` with a window of [`WINDOW`].
    fn history(start: Instant, readings: &[(f64, Reading)]) -> History {
        history_of(WINDOW, start, readings)
    }

    /// The history of `readings`, each one with its second. The grid of the columns
    /// starts at the second of the second reading.
    fn history_of(window: Duration, start: Instant, readings: &[(f64, Reading)]) -> History {
        let mut timed = readings
            .iter()
            .map(|(second, reading)| (after(start, *second), reading.clone()));
        let first = timed.next().expect("a first reading");
        let second = timed.next().expect("a second reading");
        let mut history = History::new(window, first, second);
        for (at, reading) in timed {
            history.record(at, Ok(reading));
        }
        history
    }

    /// The cell of `units` units of bytes.
    fn level(units: u64) -> Cell {
        Cell::Level(bytes(units))
    }

    /// `units` units, in bytes.
    #[expect(
        clippy::cast_precision_loss,
        reason = "the tests use small counts, thus the value is exact"
    )]
    fn bytes(units: u64) -> f64 {
        (units * UNIT) as f64
    }

    /// A window so long that each reading of a test goes into one sample.
    const LONG_WINDOW: Duration = Duration::from_secs(30 * 24 * 60 * 60);

    /// The samples that `history` shows in one column at `now`.
    fn sample_count(history: &History, now: Instant) -> usize {
        history
            .columns(now, 1)
            .0
            .iter()
            .map(|column| column.iter().count())
            .sum()
    }

    #[test]
    fn a_long_window_keeps_a_limited_count_of_samples() {
        let start = Instant::now();
        let readings: Vec<(f64, Reading)> = (0_u32..10_000)
            .map(|index| (f64::from(index) * 0.25, reading(1, 0)))
            .collect();
        let history = history_of(LONG_WINDOW, start, &readings);
        let count = sample_count(&history, after(start, 2_500.0));
        assert!(
            (1..=4_097).contains(&count),
            "a window keeps at most about {MOST_SAMPLES} samples, got {count}"
        );
    }

    /// The only column of the history of `readings` in [`LONG_WINDOW`], where all
    /// of them go into one sample.
    fn merged_row(
        readings: &[(f64, Reading)],
        row: impl Fn(&Columns<'_>) -> Vec<Cell>,
    ) -> Vec<Cell> {
        let start = Instant::now();
        let history = history_of(LONG_WINDOW, start, readings);
        let now = after(start, 30.0);
        assert_eq!(sample_count(&history, now), 1, "the readings must merge");
        row(&history.columns(now, 1))
    }

    /// A reading before the first sample, and then the two readings `first` and
    /// `second`, which merge.
    fn pair(first: Reading, second: Reading) -> [(f64, Reading); 3] {
        [(-1.0, reading(0, 0)), (0.0, first), (10.0, second)]
    }

    #[test]
    fn a_merge_keeps_the_largest_dirty_and_writeback_bytes_and_the_ceiling() {
        let mut high = reading(21, 0);
        high.writeback = 9 * UNIT;
        let low = reading(1, 0);
        for readings in [pair(high.clone(), low.clone()), pair(low, high)] {
            assert_eq!(
                merged_row(&readings, |columns| columns.dirty()),
                [Cell::AboveCeiling(bytes(21))]
            );
            assert_eq!(
                merged_row(&readings, |columns| columns.writeback()),
                [level(9)]
            );
        }
    }

    /// A second device can come between two readings, thus one of the two readings
    /// of a merge can have no count for it.
    #[test]
    fn a_merge_keeps_the_most_requests_in_flight_of_each_device() {
        let mut high = reading(1, 0);
        high.devices = vec![device("sda", 0, 7, 2), device("sdb", 0, 3, 4)];
        let mut low = reading(1, 0);
        low.devices = vec![device("sda", 0, 1, 9)];
        for readings in [pair(high.clone(), low.clone()), pair(low, high)] {
            for (index, reads, writes) in [(0, 7.0, 9.0), (1, 3.0, 4.0)] {
                let row = merged_row(&readings, |columns| columns.reads(index));
                assert_eq!(row, [Cell::Level(reads)], "reads of device {index}");
                let row = merged_row(&readings, |columns| columns.writes(index));
                assert_eq!(row, [Cell::Level(writes)], "writes of device {index}");
            }
        }
    }

    #[test]
    fn a_merge_keeps_the_longest_time_to_drain() {
        // 8 units, at 1 unit in 1 s and then at 4 units in 1 s: 8 s and then 2 s.
        let long_first = [
            (-1.0, reading(8, 0)),
            (0.0, reading(8, 1)),
            (10.0, reading(8, 41)),
        ];
        let long_last = [
            (-1.0, reading(8, 0)),
            (0.0, reading(8, 4)),
            (10.0, reading(8, 14)),
        ];
        // A clear backlog after the longest time counts as 0 s.
        let clear_last = [
            (-1.0, reading(8, 0)),
            (0.0, reading(8, 1)),
            (10.0, reading(0, 41)),
        ];
        for readings in [long_first, long_last, clear_last] {
            assert_eq!(
                merged_row(&readings, |columns| columns.time_to_drain()),
                [Cell::Level(8.0)]
            );
        }
    }

    #[test]
    fn a_merge_keeps_a_stall() {
        let stall_first = [
            (-1.0, reading(11, 0)),
            (0.0, reading(11, 0)),
            (10.0, reading(11, 40)),
        ];
        let stall_last = [
            (-1.0, reading(11, 0)),
            (0.0, reading(11, 4)),
            (10.0, reading(11, 4)),
        ];
        for readings in [stall_first, stall_last] {
            assert_eq!(
                merged_row(&readings, |columns| columns.time_to_drain()),
                [Cell::Stalled]
            );
        }
    }

    /// The default window with the shortest interval: 250 ms is more than the
    /// window / [`MOST_SAMPLES`].
    #[test]
    fn the_default_window_keeps_each_reading_of_the_shortest_interval() {
        let start = Instant::now();
        let readings: Vec<(f64, Reading)> = (0_u32..100)
            .map(|index| (f64::from(index) * 0.25, reading(1, 0)))
            .collect();
        let history = history_of(Duration::from_secs(15 * 60), start, &readings);
        assert_eq!(sample_count(&history, after(start, 25.0)), 99);
    }

    #[test]
    fn a_column_shows_the_largest_value_of_its_readings() {
        let start = Instant::now();
        let history = history(
            start,
            &[
                (-1.0, reading(1, 0)),
                (0.0, reading(1, 0)),
                (0.2, reading(7, 0)),
                (0.4, reading(3, 0)),
                (1.5, reading(2, 0)),
            ],
        );
        let dirty = history.columns(after(start, 2.0), 10).dirty();
        assert_eq!(dirty.get(8..), Some(&[level(7), level(2)][..]), "{dirty:?}");
    }

    #[test]
    fn a_window_that_is_not_full_starts_with_columns_that_have_no_reading() {
        let start = Instant::now();
        let history = history(
            start,
            &[
                (-0.5, reading(1, 0)),
                (0.0, reading(1, 0)),
                (0.5, reading(4, 0)),
            ],
        );
        let columns = history.columns(after(start, 1.0), 10);
        for row in [
            columns.dirty(),
            columns.writeback(),
            columns.time_to_drain(),
            columns.reads(0),
            columns.writes(0),
        ] {
            let (last, before) = row.split_last().expect("ten columns");
            assert_eq!(before, [Cell::Empty; 9]);
            assert_ne!(*last, Cell::Empty);
        }
    }

    #[test]
    fn a_column_between_two_readings_has_no_reading() {
        let start = Instant::now();
        let history = history(
            start,
            &[
                (-1.0, reading(1, 0)),
                (0.5, reading(1, 0)),
                (2.7, reading(5, 0)),
            ],
        );
        let dirty = history.columns(after(start, 3.5), 10).dirty();
        // The grid starts at 0.5 s, thus the last three columns end at 1.5 s,
        // 2.5 s and 3.5 s.
        assert_eq!(
            dirty.get(6..),
            Some(&[Cell::Empty, level(1), Cell::Empty, level(5)][..]),
            "{dirty:?}"
        );
    }

    /// The same history in a narrower terminal: each column covers more time, and
    /// the peak stays.
    #[test]
    fn a_change_of_the_width_divides_the_same_window_again() {
        let start = Instant::now();
        let mut readings = vec![(-1.0, reading(0, 0))];
        for (second, units) in (0_u32..10).zip([1, 2, 9, 4, 5, 6, 3, 8, 7, 1]) {
            readings.push((f64::from(second) + 0.5, reading(units, 0)));
        }
        let history = history(start, &readings);
        let now = after(start, 9.5);
        let row = |count: usize| history.columns(now, count).dirty();

        // The grid starts at 0.5 s. The five columns start there, and the last of the
        // ten columns ends at 9.5 s.
        assert_eq!(row(5), [2, 9, 6, 8, 7].map(level));
        let mut ten = vec![Cell::Empty];
        ten.extend([1, 2, 9, 4, 5, 6, 3, 8, 7].map(level));
        assert_eq!(row(10), ten);
        assert_eq!(row(1), [level(9)]);
        assert_eq!(row(0), []);
    }

    #[test]
    fn a_column_above_the_ceiling_keeps_its_largest_value() {
        let start = Instant::now();
        let history = history(
            start,
            &[
                (-1.0, reading(1, 0)),
                (0.0, reading(20, 0)),
                (1.0, reading(21, 0)),
                (1.2, reading(3, 0)),
                (2.0, reading(3, 0)),
            ],
        );
        let dirty = history.columns(after(start, 3.0), 10).dirty();
        assert_eq!(
            dirty.get(7..),
            Some(&[level(20), Cell::AboveCeiling(bytes(21)), level(3)][..]),
            "{dirty:?}"
        );
    }

    /// The writeback bytes count for the ceiling, and the Dirty row shows only the
    /// dirty bytes.
    #[test]
    fn the_writeback_row_has_its_own_values_and_no_ceiling() {
        let start = Instant::now();
        let mut later = reading(12, 0);
        later.writeback = 9 * UNIT;
        let history = history(start, &[(-1.0, reading(1, 0)), (0.0, later)]);
        let columns = history.columns(after(start, 0.5), 10);
        assert_eq!(columns.writeback().last(), Some(&level(9)));
        assert_eq!(columns.dirty().last(), Some(&Cell::AboveCeiling(bytes(12))));
    }

    #[test]
    fn a_clear_and_a_held_backlog_need_no_time() {
        let start = Instant::now();
        let history = history(
            start,
            &[
                (-1.0, reading(5, 0)),
                (0.0, reading(0, 0)),
                (1.0, reading(5, 0)),
            ],
        );
        let drain = history.columns(after(start, 2.0), 10).time_to_drain();
        assert_eq!(
            drain.get(8..),
            Some(&[Cell::Level(0.0), Cell::Level(0.0)][..]),
            "{drain:?}"
        );
    }

    #[test]
    fn a_column_shows_the_longest_time_to_drain() {
        let start = Instant::now();
        let history = history(
            start,
            &[
                (-1.0, reading(8, 0)),
                // 1 unit in 1 s, thus 8 s.
                (0.0, reading(8, 1)),
                // 2 units in 1.25 s, thus 5 s.
                (0.25, reading(8, 2)),
                // The disk writes, but no data waits.
                (0.5, reading(0, 3)),
            ],
        );
        let drain = history.columns(after(start, 1.0), 10).time_to_drain();
        assert_eq!(drain.last(), Some(&Cell::Level(8.0)));
    }

    #[test]
    fn a_stalled_reading_wins_its_column() {
        let start = Instant::now();
        let history = history(
            start,
            &[
                (-1.0, reading(11, 0)),
                (0.0, reading(11, 0)),
                (0.5, reading(11, 1)),
                (1.0, reading(11, 2)),
            ],
        );
        assert!(matches!(history.newest().state, State::Draining(_)));
        let columns = history.columns(after(start, 2.0), 10);
        let drain = columns.time_to_drain();
        assert_eq!(drain.get(8), Some(&Cell::Stalled), "{drain:?}");
        assert!(matches!(drain.get(9), Some(Cell::Level(time)) if *time > 0.0));
        // The stall is about the disk, and the size of the backlog stays.
        assert_eq!(columns.dirty().get(8), Some(&level(11)));
    }

    #[test]
    fn each_device_has_its_own_requests_in_flight() {
        let start = Instant::now();
        let with = |first: (u64, u64), second: (u64, u64)| {
            let mut reading = reading(1, 0);
            reading.devices = vec![
                device("sda", 0, first.0, first.1),
                device("sdb", 0, second.0, second.1),
            ];
            reading
        };
        let history = history(
            start,
            &[
                (-1.0, with((0, 0), (0, 0))),
                (0.0, with((1, 20), (300, 4))),
                (0.5, with((2, 10), (100, 5))),
            ],
        );
        let columns = history.columns(after(start, 1.0), 10);
        let last = |row: Vec<Cell>| row.last().copied();
        assert_eq!(last(columns.reads(0)), Some(Cell::Level(2.0)));
        assert_eq!(last(columns.writes(0)), Some(Cell::Level(20.0)));
        assert_eq!(last(columns.reads(1)), Some(Cell::Level(300.0)));
        assert_eq!(last(columns.writes(1)), Some(Cell::Level(5.0)));
        assert_eq!(last(columns.reads(2)), Some(Cell::Empty));
    }

    /// The rate at 7 s covers the time from 2 s. The disk wrote 100 units before
    /// that, and they do not count.
    #[test]
    fn the_rates_and_the_trend_cover_the_last_5_seconds() {
        let start = Instant::now();
        let history = history(
            start,
            &[
                (0.0, reading(100, 0)),
                (1.0, reading(100, 100)),
                (2.0, reading(9, 100)),
                (4.0, reading(9, 100)),
                (7.0, reading(4, 110)),
            ],
        );
        let newest = history.newest();
        assert_eq!(newest.write_rate, 2 * UNIT);
        assert_eq!(newest.trend, Trend::Falling(Duration::from_secs(4)));
        assert_eq!(newest.state, State::Draining(Duration::from_secs(2)));
    }

    /// With such an interval, no other reading is in the last 5 seconds. The rate
    /// then covers one interval.
    #[test]
    fn an_interval_above_5_seconds_gives_the_rate_of_one_interval() {
        let start = Instant::now();
        let history = history(
            start,
            &[
                (0.0, reading(8, 0)),
                (8.0, reading(8, 100)),
                (16.0, reading(8, 116)),
            ],
        );
        assert_eq!(history.newest().write_rate, 2 * UNIT);
    }

    #[test]
    fn a_failed_reading_keeps_the_last_good_values() {
        let start = Instant::now();
        let mut history = history(start, &[(-1.0, reading(8, 0)), (0.0, reading(7, 1))]);
        assert_eq!(history.error(), None);
        let before = history.newest().clone();

        history.record(after(start, 1.0), Err(failure()));
        assert_eq!(
            history.error(),
            Some(failure().to_string().as_str()),
            "the message of the reader"
        );
        assert_eq!(*history.newest(), before);
        let dirty = history.columns(after(start, 2.0), 10).dirty();
        assert_eq!(dirty.get(8..), Some(&[level(7), Cell::Empty][..]));

        history.record(after(start, 2.0), Ok(reading(3, 2)));
        assert_eq!(history.error(), None);
        assert_eq!(history.newest().dirty, 3 * UNIT);
    }
}

//! What the screen knows of the host and of each disk: the newest good values, the
//! traffic since the start, of the window, and of the spans, the levels of the window, and
//! the errors of the newest reading.
//!
//! This module reads no file and no clock.

use std::time::{Duration, Instant};

use blockdev::Transferred;

use crate::poll::{Counters, Disk, Poll, Reading, Traffic};
use crate::smart::{Fault, Health};

/// The samples that a window holds, approximately. Each frame visits each sample.
/// 4096 is much more than the columns of a wide terminal, and the default window of 15m
/// with the shortest interval of 250ms stays below it.
const MOST_SAMPLES: u32 = 4096;

/// The times whose bytes the live view shows, shortest first. They do not depend on the
/// window.
pub const SPANS: [Duration; 4] = [
    Duration::from_mins(1),
    Duration::from_mins(5),
    Duration::from_mins(15),
    Duration::from_hours(1),
];

/// The length of the history of the spans: the longest span and 1 second.
///
/// A sample leaves a history as soon as its first reading is too old, but its last
/// readings can be inside the longest span then. The readings of one sample are less than
/// 1 second apart, because this length ÷ [`MOST_SAMPLES`] is less than 1 second.
const SPANS_WINDOW: Duration = {
    let [.., longest] = SPANS;
    longest.saturating_add(Duration::from_secs(1))
};

/// The data that a disk moved in one of [`SPANS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// The length of the span.
    pub length: Duration,
    /// The bytes.
    pub bytes: Transferred,
    /// The run is as long as the span. For a shorter run, the bytes are those since its
    /// start, and the disk moved as many bytes or more in the span.
    pub is_whole: bool,
}

/// A source of the newest reading that failed.
#[derive(Debug, Clone, Copy)]
pub enum Problem<'a> {
    /// The counters failed.
    Counters(&'a blockdev::Error),
    /// The SMART values failed, after a reading that gave them.
    Smart(&'a Fault),
}

/// The history of the host and of each disk of one run.
#[derive(Debug)]
pub struct History {
    /// The data that waits for a write to a disk, in bytes.
    dirty: Level,
    /// The data that the kernel writes to a disk now, in bytes.
    writeback: Level,
    /// The disks, in the order of the command line.
    disks: Vec<DiskHistory>,
}

/// The history of one disk.
#[derive(Debug)]
pub struct DiskHistory {
    /// The disk.
    disk: Disk,
    /// The length of the history of the rates.
    window: Duration,
    /// The traffic since the first reading.
    run: Traffic,
    /// The newest counters that did not fail.
    last: Counters,
    /// The rates between the two newest readings that did not fail.
    rate: Transferred,
    /// The traffic of the readings of the window, for the rates. A sample holds the sums of
    /// its bytes and of its times, and the largest of its rates.
    samples: timeseries::History<Traffic>,
    /// The traffic of the readings of [`SPANS_WINDOW`], in samples of the same kind.
    recent: timeseries::History<Traffic>,
    /// The error of the newest reading of the counters, if it failed.
    error: Option<blockdev::Error>,
    /// The reads in flight.
    reads_in_flight: Level,
    /// The writes in flight.
    writes_in_flight: Level,
    /// The SMART values.
    smart: Smart,
}

/// The history of one level: a value that each reading gives as it is, and not as a
/// counter.
#[derive(Debug)]
pub struct Level {
    /// The value of the newest reading, or `None` when that reading has none.
    now: Option<u64>,
    /// The values of the readings of the window. A sample holds the largest of its
    /// values.
    samples: timeseries::History<u64>,
    /// The readings that are less than this time apart share one sample.
    step: Duration,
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
    /// Makes the history from the first two readings of `disks`. The rates and the levels
    /// have the length `window`, and [`SPANS`] have their own lengths.
    ///
    /// # Errors
    ///
    /// Returns the error of the counters of `later`, because one reading gives no rate.
    pub fn new(
        window: Duration,
        disks: &[Disk],
        earlier: Vec<Counters>,
        later: Reading,
    ) -> Result<Self, blockdev::Error> {
        // All histories have this epoch, thus the columns of each row have the same edges.
        let epoch = later.at;
        let level = |value| Level::new(window, epoch, value);
        let disks = disks
            .iter()
            .zip(earlier)
            .zip(later.disks)
            .map(|((disk, earlier), later)| {
                let last = later.counters?;
                let traffic = Traffic::between(&earlier, &last);
                let first_sample = |window| {
                    let mut samples = timeseries::History::new(window, epoch);
                    samples.push(last.at, traffic);
                    samples
                };
                Ok(DiskHistory {
                    disk: disk.clone(),
                    window,
                    run: traffic,
                    rate: traffic.rate,
                    samples: first_sample(window),
                    recent: first_sample(SPANS_WINDOW),
                    last,
                    error: None,
                    reads_in_flight: level(later.in_flight.map(|requests| requests.reads)),
                    writes_in_flight: level(later.in_flight.map(|requests| requests.writes)),
                    smart: Smart {
                        shown: later.health,
                        fault: None,
                    },
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            dirty: level(later.backlog.dirty),
            writeback: level(later.backlog.writeback),
            disks,
        })
    }

    /// Takes one reading, which has the disks in the order of this history.
    ///
    /// A counter and a SMART value that failed keep their last good value, and the error
    /// shows until the next good one. A [`Level`] keeps no old value.
    pub fn record(&mut self, reading: Reading) {
        let Reading { at, backlog, disks } = reading;
        self.dirty.record(at, backlog.dirty);
        self.writeback.record(at, backlog.writeback);
        for (disk, poll) in self.disks.iter_mut().zip(disks) {
            disk.record(at, poll);
        }
    }

    /// The data that waits for a write to a disk, in bytes.
    pub fn dirty(&self) -> &Level {
        &self.dirty
    }

    /// The data that the kernel writes to a disk now, in bytes.
    pub fn writeback(&self) -> &Level {
        &self.writeback
    }

    /// The disks, in the order of the command line.
    pub fn disks(&self) -> &[DiskHistory] {
        &self.disks
    }
}

impl DiskHistory {
    /// Takes one reading of the disk. `at` is the time of its requests in flight.
    fn record(&mut self, at: Instant, poll: Poll) {
        self.reads_in_flight
            .record(at, poll.in_flight.map(|requests| requests.reads));
        self.writes_in_flight
            .record(at, poll.in_flight.map(|requests| requests.writes));
        self.error = match poll.counters {
            Ok(counters) => {
                let traffic = Traffic::between(&self.last, &counters);
                self.rate = traffic.rate;
                self.run.merge(traffic);
                for (samples, window) in [
                    (&mut self.samples, self.window),
                    (&mut self.recent, SPANS_WINDOW),
                ] {
                    let step = window / MOST_SAMPLES;
                    samples.push_merged(counters.at, traffic, step, Traffic::merge);
                }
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

    /// The data that the disk moved from the first reading to the newest good one, and the
    /// time between the two. Its rates are the largest ones.
    pub fn since_start(&self) -> Traffic {
        self.run
    }

    /// The bytes of the last `span` of `samples`, which end at the newest good reading.
    ///
    /// Some samples can start before the span. Such a sample gives only the part of its
    /// bytes that agrees with its time inside the span. That part is an estimate, because
    /// the counters do not tell when in that time the bytes moved.
    fn bytes_of_last(span: Duration, samples: &timeseries::History<Traffic>) -> Transferred {
        // Each sample starts at the end of the one before it. Thus the time that is more
        // than the span is at the start of the oldest samples.
        let total = samples.iter().fold(Duration::ZERO, |total, sample| {
            total.saturating_add(sample.time)
        });
        let mut outside = total.saturating_sub(span);
        samples
            .iter()
            .map(|sample| {
                let inside = sample.time.saturating_sub(outside);
                outside = outside.saturating_sub(sample.time);
                sample.bytes_of_last(inside)
            })
            .sum()
    }

    /// The bytes of each of [`SPANS`], which end at the newest good reading.
    pub fn spans(&self) -> [Span; SPANS.len()] {
        SPANS.map(|length| Span {
            length,
            bytes: Self::bytes_of_last(length, &self.recent),
            is_whole: self.run.time >= length,
        })
    }

    /// The reads in flight.
    pub fn reads_in_flight(&self) -> &Level {
        &self.reads_in_flight
    }

    /// The writes in flight.
    pub fn writes_in_flight(&self) -> &Level {
        &self.writes_in_flight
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

    /// The errors of the newest reading. The SMART values, or the rates, the bytes of the
    /// spans, and the run, are then older on the screen, but a [`Level`] keeps no old value.
    pub fn errors(&self) -> Vec<Problem<'_>> {
        let counters = self.error.as_ref().map(Problem::Counters);
        let smart = self.smart.fault.as_ref().map(Problem::Smart);
        counters.into_iter().chain(smart).collect()
    }
}

impl Level {
    /// The history of the last `window`, with `value` as its first value. `at` is the
    /// time of that value.
    fn new(window: Duration, at: Instant, value: Option<u64>) -> Self {
        let mut level = Self {
            now: None,
            samples: timeseries::History::new(window, at),
            step: window / MOST_SAMPLES,
        };
        level.record(at, value);
        level
    }

    /// Takes the value of the reading at `at`. A reading with no value adds no sample. A
    /// column in which no reading has a value is empty.
    fn record(&mut self, at: Instant, value: Option<u64>) {
        self.now = value;
        if let Some(value) = value {
            let keep_largest = |held: &mut u64, later: u64| *held = later.max(*held);
            self.samples.push_merged(at, value, self.step, keep_largest);
        }
    }

    /// The value of the newest reading, or `None` when that reading has none.
    pub fn now(&self) -> Option<u64> {
        self.now
    }

    /// The largest value of each of `count` columns of the window at `now`, or `None` for
    /// a column with no value.
    pub fn peaks(&self, now: Instant, count: usize) -> Vec<Option<u64>> {
        self.samples
            .columns(now, count)
            .iter()
            .map(|column| column.iter().copied().max())
            .collect()
    }
}

impl Smart {
    /// Takes one reading of the values. The late values of a disk that does not answer
    /// are good values, and its fault stays the fault of the newest reading.
    fn record(&mut self, health: Result<Health, Fault>) {
        if let Err(Fault::NoAnswer { late: Some(late) }) = health {
            self.shown = Ok(late);
        }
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
    use blockdev::InFlight;

    use super::*;
    use crate::fixture::{self, counters, disks, moved, reading, unreadable};
    use crate::poll::Backlog;

    /// The window of the histories here: 10 columns of 1 s.
    const WINDOW: Duration = Duration::from_secs(10);

    /// The disks `nvme0` and `nvme1`.
    fn two_disks() -> Vec<Disk> {
        disks(&[("nvme0", "A model"), ("nvme1", "A model")])
    }

    /// The time `millis` after `start`.
    fn after(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    /// Good SMART values with the temperature `temperature`.
    fn health(temperature: i32) -> Health {
        fixture::health(temperature, 7, 1, 2)
    }

    /// A good reading: the bytes read and written at the time `at`.
    fn good(at: Instant, read: u64, written: u64) -> Poll {
        Poll {
            counters: Ok(counters(at, read, written)),
            in_flight: None,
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
            reading(vec![good(after(start, 1000), 1010, 1100)]),
        )
        .expect("a history")
    }

    /// Gives one reading of `disks` to `history`.
    fn record(history: &mut History, disks: Vec<Poll>) {
        history.record(reading(disks));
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
        assert_eq!(disk.since_start().bytes, moved(10, 100));
        assert_eq!(disk.since_start().time, Duration::from_secs(1));
        assert_eq!(disk.smart().expect("values"), &health(41));
        assert!(disk.errors().is_empty());
    }

    #[test]
    fn a_first_reading_that_fails_gives_no_history() {
        let start = Instant::now();
        let disks = two_disks();
        let poll = Poll {
            counters: Err(unreadable()),
            in_flight: None,
            health: Ok(health(41)),
        };
        let result = History::new(
            WINDOW,
            disks.get(..1).expect("one disk"),
            vec![counters(start, 0, 0)],
            reading(vec![poll]),
        );
        assert!(result.is_err());
    }

    /// The bytes of the last minute of the one disk of `history`.
    fn last_minute(history: &History) -> Transferred {
        let [minute, ..] = bytes_of_spans(history);
        minute
    }

    /// The rate is that of the two newest readings, and a span ends at the newest one. At
    /// 61 s, the time of the first sample is before the last minute. At 62 s, half of the
    /// time of the second sample is before it.
    #[test]
    fn a_span_ends_at_the_newest_reading() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        record(&mut history, vec![good(after(start, 3000), 1010, 1500)]);
        assert_eq!(only(&history).rate(), moved(0, 200));
        assert_eq!(last_minute(&history), moved(10, 500));

        record(&mut history, vec![good(after(start, 61_000), 1010, 1500)]);
        assert_eq!(only(&history).rate(), moved(0, 0));
        assert_eq!(last_minute(&history), moved(0, 400));

        record(&mut history, vec![good(after(start, 62_000), 1012, 1500)]);
        assert_eq!(last_minute(&history), moved(2, 200));
        assert_eq!(only(&history).since_start().bytes, moved(12, 500));
        assert_eq!(only(&history).since_start().time, Duration::from_secs(62));
    }

    /// The counters fail, and the next good reading comes 4 minutes after the last good
    /// one. The last minute is a quarter of that time, thus it has a quarter of its bytes.
    #[test]
    fn a_gap_longer_than_a_span_gives_only_the_bytes_of_the_span() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        record(
            &mut history,
            vec![Poll {
                counters: Err(unreadable()),
                in_flight: None,
                health: Ok(health(41)),
            }],
        );
        record(&mut history, vec![good(after(start, 241_000), 1410, 5100)]);
        assert_eq!(last_minute(&history), moved(100, 1000));
    }

    /// A span of 1.5 intervals of 40 s holds the traffic of 1.5 intervals, and not that of
    /// the 2 readings that are not older than the span.
    #[test]
    fn a_span_that_is_no_multiple_of_the_interval_holds_only_its_time() {
        let start = Instant::now();
        let nth = |count: u64| reading(vec![good(after(start, count * 40_000), 0, count * 600)]);
        let disks = two_disks();
        let earlier = vec![counters(start, 0, 0)];
        let disk = disks.get(..1).expect("one disk");
        let mut history = History::new(WINDOW, disk, earlier, nth(1)).expect("a history");
        for count in 2..=100 {
            history.record(nth(count));
        }
        assert_eq!(
            bytes_of_spans(&history),
            [900, 4500, 13_500, 54_000].map(|written| moved(0, written))
        );
    }

    /// The bytes of each span of the one disk of `history`.
    fn bytes_of_spans(history: &History) -> [Transferred; 4] {
        only(history).spans().map(|span| span.bytes)
    }

    /// A run of 70 minutes with a reading each 5 s. Each minute has a different count of
    /// bytes, thus a span with a wrong start or a wrong end gives a wrong sum.
    #[test]
    fn each_span_has_the_bytes_of_its_own_time_for_each_window() {
        const MINUTES: u64 = 70;
        const READINGS_PER_MINUTE: u64 = 12;
        let written_in = |minute: u64| (minute + 1) * (minute + 1) * READINGS_PER_MINUTE;
        let written_in_last = |minutes: u64| (MINUTES - minutes..MINUTES).map(written_in).sum();
        for window in [1, 15, 120].map(Duration::from_mins) {
            let start = Instant::now();
            let (mut read, mut written) = (0, 0);
            let mut readings = (0..MINUTES * READINGS_PER_MINUTE).map(|count| {
                let minute = count / READINGS_PER_MINUTE;
                read += 3;
                written += written_in(minute) / READINGS_PER_MINUTE;
                reading(vec![good(after(start, (count + 1) * 5000), read, written)])
            });
            let disks = two_disks();
            let mut history = History::new(
                window,
                disks.get(..1).expect("one disk"),
                vec![counters(start, 0, 0)],
                readings.next().expect("a second reading"),
            )
            .expect("a history");
            readings.for_each(|reading| history.record(reading));

            let expected = [1, 5, 15, 60].map(|minutes| Span {
                length: Duration::from_mins(minutes),
                bytes: moved(minutes * READINGS_PER_MINUTE * 3, written_in_last(minutes)),
                is_whole: true,
            });
            assert_eq!(only(&history).spans(), expected, "{window:?}");
        }
    }

    /// The run is one reading shorter than the span, and then exactly as long.
    #[test]
    fn a_span_longer_than_the_run_has_the_bytes_since_the_start_and_says_so() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        let whole = |history: &History| only(history).spans().map(|span| span.is_whole);
        assert_eq!(whole(&history), [false; 4]);
        assert_eq!(bytes_of_spans(&history), [moved(10, 100); 4]);
        let mut written = 1100;
        for (count, span) in SPANS.iter().enumerate() {
            let end = start + *span;
            for (at, complete) in [(end - Duration::from_millis(1), count), (end, count + 1)] {
                written += 7;
                record(&mut history, vec![good(at, 1010, written)]);
                let expected: Vec<bool> = (0..4).map(|index| index < complete).collect();
                assert_eq!(whole(&history).as_slice(), expected, "{span:?}");
                // The run is not longer than this span, thus the span has all of the bytes.
                let bytes = bytes_of_spans(&history);
                assert_eq!(
                    bytes.get(count),
                    Some(&moved(10, written - 1000)),
                    "{span:?}"
                );
            }
        }
    }

    /// Some readings share a sample. The end of the oldest sample is in the span for some
    /// time after its start is not, thus the test looks after each reading of 2 seconds.
    #[test]
    fn a_short_interval_gives_a_limited_count_of_samples_and_loses_no_byte() {
        const PER_SECOND: u64 = 4;
        let start = Instant::now();
        // The disk writes 100 bytes in each interval of 250 ms.
        let nth = |count: u64| reading(vec![good(after(start, count * 250), 0, count * 100)]);
        let disks = two_disks();
        let earlier = vec![counters(start, 0, 0)];
        let disk = disks.get(..1).expect("one disk");
        let mut history = History::new(WINDOW, disk, earlier, nth(1)).expect("a history");
        let of_the_longest_span = 3600 * PER_SECOND;
        for count in 2..=of_the_longest_span + 2 * PER_SECOND {
            history.record(nth(count));
            if count >= of_the_longest_span {
                assert_eq!(
                    bytes_of_spans(&history),
                    [60, 300, 900, 3600].map(|seconds| moved(0, seconds * PER_SECOND * 100)),
                    "{count}"
                );
            }
            let samples = only(&history).recent.iter().count();
            assert!(samples <= 4100, "{samples}");
        }
    }

    /// The first sample holds three readings of 1.5 s together. At 3601 s, 0.5 s of it is
    /// inside the last hour, thus a third of its bytes.
    #[test]
    fn a_merged_sample_at_the_start_of_a_span_gives_the_part_of_its_time() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        for (millis, written) in [(1250, 1200), (1500, 1300), (3_601_000, 1300)] {
            record(
                &mut history,
                vec![good(after(start, millis), 1010, written)],
            );
        }
        assert_eq!(only(&history).recent.iter().count(), 2);
        let [.., hour] = bytes_of_spans(&history);
        assert_eq!(hour, moved(3, 100));
    }

    /// The next good reading covers the time of the failed one, thus no byte is lost.
    #[test]
    fn a_failed_reading_keeps_the_last_good_numbers() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        record(
            &mut history,
            vec![Poll {
                counters: Err(unreadable()),
                in_flight: None,
                health: Ok(health(43)),
            }],
        );
        let disk = only(&history);
        assert_eq!(disk.rate(), moved(10, 100));
        assert_eq!(bytes_of_spans(&history), [moved(10, 100); 4]);
        assert!(matches!(disk.errors()[..], [Problem::Counters(_)]));
        assert_eq!(disk.smart().expect("values"), &health(43));

        record(&mut history, vec![good(after(start, 5000), 1010, 1500)]);
        let disk = only(&history);
        assert_eq!(disk.rate(), moved(0, 100));
        assert_eq!(bytes_of_spans(&history), [moved(10, 500); 4]);
        assert!(disk.errors().is_empty());
    }

    #[test]
    fn a_smart_fault_after_good_values_is_an_error_and_the_values_stay() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        record(
            &mut history,
            vec![Poll {
                health: Err(Fault::NeedsRoot),
                ..good(after(start, 2000), 1010, 1200)
            }],
        );
        let disk = only(&history);
        assert_eq!(disk.smart().expect("the last values"), &health(41));
        assert!(matches!(
            disk.errors()[..],
            [Problem::Smart(Fault::NeedsRoot)]
        ));
        assert_eq!(disk.since_start().bytes, moved(10, 200));

        record(&mut history, vec![good(after(start, 3000), 1010, 1200)]);
        assert!(only(&history).errors().is_empty());
    }

    /// A late answer comes with the fault of its reading: its values are on the screen,
    /// and the fault is above the disks until the next good reading.
    #[test]
    fn late_values_show_together_with_the_problem() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        record(
            &mut history,
            vec![Poll {
                health: Err(Fault::NoAnswer {
                    late: Some(health(43)),
                }),
                ..good(after(start, 2000), 1010, 1200)
            }],
        );
        let disk = only(&history);
        assert_eq!(disk.smart().expect("the late values"), &health(43));
        assert!(matches!(
            disk.errors()[..],
            [Problem::Smart(Fault::NoAnswer { .. })]
        ));

        record(&mut history, vec![good(after(start, 3000), 1010, 1200)]);
        assert!(only(&history).errors().is_empty());
    }

    #[test]
    fn late_values_are_the_first_values_of_a_disk_with_none() {
        let start = Instant::now();
        let no_answer = |poll, late| Poll {
            health: Err(Fault::NoAnswer { late }),
            ..poll
        };
        let disks = two_disks();
        let mut history = History::new(
            WINDOW,
            disks.get(..1).expect("one disk"),
            vec![counters(start, 0, 0)],
            reading(vec![no_answer(good(after(start, 1000), 0, 0), None)]),
        )
        .expect("a history");
        record(
            &mut history,
            vec![no_answer(good(after(start, 2000), 0, 5), Some(health(43)))],
        );
        let disk = only(&history);
        assert_eq!(disk.smart().expect("the late values"), &health(43));
        assert!(matches!(
            disk.errors()[..],
            [Problem::Smart(Fault::NoAnswer { .. })]
        ));

        record(&mut history, vec![good(after(start, 3000), 0, 5)]);
        assert!(only(&history).errors().is_empty());
    }

    #[test]
    fn each_source_that_fails_gives_its_own_kind_of_problem() {
        let start = Instant::now();
        let mut history = history(start, WINDOW);
        record(
            &mut history,
            vec![Poll {
                counters: Err(unreadable()),
                in_flight: None,
                health: Err(Fault::NeedsRoot),
            }],
        );
        assert!(matches!(
            only(&history).errors()[..],
            [
                Problem::Counters(blockdev::Error::ReadFile { .. }),
                Problem::Smart(Fault::NeedsRoot)
            ]
        ));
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
            reading(vec![no_smart(good(after(start, 1000), 0, 0))]),
        )
        .expect("a history");
        record(&mut history, vec![no_smart(good(after(start, 2000), 0, 5))]);
        let disk = only(&history);
        assert!(matches!(disk.smart(), Err(Fault::NeedsRoot)));
        assert!(disk.errors().is_empty());
        assert_eq!(disk.rate(), moved(0, 5));

        // The newest fault takes the place of the older one.
        record(
            &mut history,
            vec![Poll {
                health: Err(Fault::Command {
                    device: "/dev/nvme0".into(),
                    source: std::io::Error::from_raw_os_error(5),
                }),
                ..good(after(start, 2500), 0, 5)
            }],
        );
        let disk = only(&history);
        assert!(matches!(disk.smart(), Err(Fault::Command { .. })));
        assert!(disk.errors().is_empty());

        record(&mut history, vec![good(after(start, 3000), 0, 5)]);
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
            reading(vec![
                good(after(start, 1000), 0, 1),
                good(after(start, 1000), 0, 2),
            ]),
        )
        .expect("a history");
        record(
            &mut history,
            vec![
                Poll {
                    counters: Err(unreadable()),
                    in_flight: None,
                    health: Ok(health(41)),
                },
                good(after(start, 2000), 0, 32),
            ],
        );
        let rates: Vec<Transferred> = history.disks().iter().map(DiskHistory::rate).collect();
        assert_eq!(rates, [moved(0, 1), moved(0, 30)]);
        let errors: Vec<usize> = history
            .disks()
            .iter()
            .map(|disk| disk.errors().len())
            .collect();
        assert_eq!(errors, [1, 0]);
    }

    /// A reading of the two disks at `millis` after `start`. The host has `dirty` bytes
    /// and twice as many bytes in the writeback. The first disk has `requests` reads and
    /// writes in flight, and the second disk has one more of each. The time of the counters
    /// of the disks is 300 ms and 600 ms later.
    fn levels(
        start: Instant,
        millis: u64,
        dirty: Option<u64>,
        requests: Option<(u64, u64)>,
    ) -> Reading {
        let at = after(start, millis);
        let disk = |more: u64| Poll {
            in_flight: requests.map(|(reads, writes)| InFlight {
                reads: reads + more,
                writes: writes + more,
            }),
            ..good(after(at, 300 * (more + 1)), 0, 0)
        };
        Reading {
            at,
            backlog: Backlog {
                dirty,
                writeback: dirty.map(|dirty| dirty * 2),
            },
            disks: vec![disk(0), disk(1)],
        }
    }

    /// The history of the two disks with the window `window`. The time of its first
    /// levels is 1 s after `start`.
    fn history_of_levels(
        start: Instant,
        window: Duration,
        dirty: Option<u64>,
        requests: Option<(u64, u64)>,
    ) -> History {
        let earlier = vec![counters(start, 0, 0); 2];
        let first = levels(start, 1000, dirty, requests);
        History::new(window, &two_disks(), earlier, first).expect("a history")
    }

    /// Each level of `history` through `read`: the dirty bytes, the writeback bytes, and
    /// the reads and the writes in flight of each of the two disks.
    fn each_level<T>(history: &History, read: impl Fn(&Level) -> T) -> [T; 6] {
        let [first, second] = history.disks() else {
            panic!("two disks: {history:?}");
        };
        [
            history.dirty(),
            history.writeback(),
            first.reads_in_flight(),
            first.writes_in_flight(),
            second.reads_in_flight(),
            second.writes_in_flight(),
        ]
        .map(read)
    }

    #[test]
    fn each_level_has_its_value_from_the_first_reading() {
        let start = Instant::now();
        let mut history = history_of_levels(start, WINDOW, Some(500), Some((3, 76)));
        assert_eq!(
            each_level(&history, Level::now),
            [500, 1000, 3, 76, 4, 77].map(Some)
        );
        history.record(levels(start, 2000, Some(20), Some((0, 9))));
        assert_eq!(
            each_level(&history, Level::now),
            [20, 40, 0, 9, 1, 10].map(Some)
        );
    }

    /// An old value looks like a value of now, thus a level keeps none. Its column is
    /// empty, and it is not 0.
    #[test]
    fn a_reading_with_no_level_has_no_value_and_an_empty_column() {
        let start = Instant::now();
        let mut history = history_of_levels(start, WINDOW, Some(500), Some((3, 76)));
        history.record(levels(start, 2000, None, None));
        assert_eq!(each_level(&history, Level::now), [None; 6]);
        history.record(levels(start, 3000, Some(0), Some((0, 0))));
        assert_eq!(history.dirty().now(), Some(0));
        let columns = each_level(&history, |level| level.peaks(after(start, 3500), 10));
        let values = [(500, 0), (1000, 0), (3, 0), (76, 0), (4, 1), (77, 1)];
        for (columns, (first, last)) in columns.iter().zip(values) {
            // The first reading is on the edge at 1 s, and the picture starts at -6 s.
            let expected = [[None; 7].as_slice(), &[Some(first), None, Some(last)]].concat();
            assert_eq!(*columns, expected);
        }
    }

    /// The rates have the edges of the levels, also when their counters come later.
    #[test]
    fn the_rates_and_the_levels_of_a_reading_are_in_the_same_column() {
        let start = Instant::now();
        let mut history = history_of_levels(start, WINDOW, Some(0), None);
        history.record(levels(start, 3000, Some(0), None));
        let now = after(start, 5200);
        for disk in history.disks() {
            let rates = disk.peaks(now, 10).into_iter();
            let written: Vec<_> = rates.map(|rate| Some(rate?.written)).collect();
            assert_eq!(written, history.dirty().peaks(now, 10));
        }
    }

    /// The counters and the levels fail independently.
    #[test]
    fn a_level_continues_when_the_counters_of_its_disk_fail() {
        let start = Instant::now();
        let mut history = history_of_levels(start, WINDOW, Some(500), Some((3, 76)));
        let mut reading = levels(start, 2000, Some(20), Some((5, 9)));
        reading.disks.first_mut().expect("a disk").counters = Err(unreadable());
        history.record(reading);
        assert_eq!(
            each_level(&history, Level::now),
            [20, 40, 5, 9, 6, 10].map(Some)
        );
    }

    /// Four readings are in one column, thus a short peak stays visible.
    #[test]
    fn a_column_shows_the_largest_level_of_its_readings() {
        let start = Instant::now();
        let mut history = history_of_levels(start, WINDOW, Some(0), Some((0, 0)));
        for (millis, dirty, writes) in [(3250, 1, 4), (3500, 9, 2), (3750, 2, 8), (3900, 3, 1)] {
            history.record(levels(start, millis, Some(dirty), Some((0, writes))));
        }
        let peaks = each_level(&history, |level| level.peaks(after(start, 3950), 10).pop());
        assert_eq!(peaks, [9, 18, 0, 8, 1, 9].map(|peak| Some(Some(peak))));
    }

    /// The window of 4096 s puts the readings of 1 s into one sample.
    #[test]
    fn a_long_window_merges_the_levels_and_hides_no_peak() {
        let start = Instant::now();
        let window = Duration::from_secs(4096);
        let mut history = history_of_levels(start, window, Some(1), Some((1, 1)));
        for (millis, value) in [(1250, 7), (1500, 2), (2000, 3)] {
            history.record(levels(start, millis, Some(value), Some((value, value))));
        }
        let counts = each_level(&history, |level| level.samples.iter().count());
        assert_eq!(counts, [2; 6]);
        let peaks = each_level(&history, |level| level.peaks(after(start, 2000), 1));
        assert_eq!(peaks, [7, 14, 7, 7, 8, 8].map(|peak| vec![Some(peak)]));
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
            record(
                &mut history,
                vec![good(after(start, millis), read, written)],
            );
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

    /// The window of 4096 s merges the readings of 1 s. The sample keeps the largest rates.
    #[test]
    fn a_long_window_loses_no_peak() {
        let start = Instant::now();
        let mut history = history(start, Duration::from_secs(4096));
        for (millis, read, written) in [
            (1250, 1010, 1200),
            (1500, 1060, 1200),
            (1750, 1060, 1201),
            (2000, 1060, 1201),
        ] {
            record(
                &mut history,
                vec![good(after(start, millis), read, written)],
            );
        }
        let disk = only(&history);
        assert_eq!(disk.samples.iter().count(), 2);
        assert_eq!(disk.peaks(after(start, 2000), 1), [Some(moved(200, 400))]);
    }
}

//! The estimate: the backlog, its state, and the time that it needs.
//!
//! This module reads no file and no clock. The two readings and the time between
//! them come from the caller.
//!
//! B is the backlog: the dirty bytes and the writeback bytes of the later reading.
//! W is the write rate, summed over the devices. N is the decrease of B in each
//! second.
//!
//! No value of a file causes a panic. A sum and a product stop at the largest count
//! of 64 bits, and a counter that decreases counts as 0.

use std::num::NonZeroU64;
use std::time::Duration;

use crate::reader::{Device, Reading, Timed};
use crate::sources::{Thresholds, Transferred};

/// The nanoseconds of one second.
const NANOS_PER_SECOND: u128 = 1_000_000_000;

/// The state of the backlog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// B is 0.
    Clear,
    /// W is more than 0. The value is B ÷ W: the time to drain if no program writes
    /// more data.
    Draining(Duration),
    /// W is 0, and B is at or below the background limit. The kernel writes these
    /// pages when they expire.
    Held,
    /// W is 0, and B is above the background limit. The disk must write, but it does
    /// not.
    Stalled,
}

/// The direction of the backlog between the two readings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trend {
    /// N is more than 0. The value is B ÷ N.
    Falling(Duration),
    /// N is 0.
    Steady,
    /// N is less than 0.
    Growing,
}

/// What the kernel does with a program that writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writers {
    /// B is at or below the freerun ceiling, thus the program continues.
    Run,
    /// B is above the freerun ceiling, thus the kernel pauses the program. The value
    /// is (B − ceiling) ÷ W, or `None` when W is 0.
    Paused(Option<Duration>),
}

/// The limits of the dirty memory of the whole host, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The kernel starts to write in the background above this limit.
    pub background: u64,
    /// The midpoint of the other two limits. The kernel pauses each program that
    /// writes above it (`dirty_freerun_ceiling` in `mm/page-writeback.c`).
    pub freerun_ceiling: u64,
    /// The limit of the dirty memory.
    pub hard: u64,
}

/// The rates of one device, and its requests in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRates {
    /// The name of the device.
    pub name: String,
    /// The bytes that the device reads in each second.
    pub read: u64,
    /// The bytes that the device writes in each second.
    pub write: u64,
    /// The reads in flight at the later reading.
    pub reads_in_flight: u64,
    /// The writes in flight at the later reading.
    pub writes_in_flight: u64,
}

/// The estimate of two readings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Estimate {
    /// The state of the backlog, with the time to drain.
    pub state: State,
    /// The dirty bytes of the later reading.
    pub dirty: u64,
    /// The writeback bytes of the later reading.
    pub writeback: u64,
    /// B: the sum of the dirty bytes and the writeback bytes.
    pub backlog: u64,
    /// The limits of the later reading.
    pub limits: Limits,
    /// W: the bytes that all of the devices write in each second.
    pub write_rate: u64,
    /// The bytes that all of the devices read in each second.
    pub read_rate: u64,
    /// The direction of the backlog.
    pub trend: Trend,
    /// What the kernel does with a program that writes.
    pub writers: Writers,
    /// The rates of each device, in the order of the later reading.
    pub devices: Vec<DeviceRates>,
}

impl Limits {
    /// The limits of two thresholds in pages of `page_size` bytes.
    fn of(thresholds: Thresholds, page_size: u64) -> Self {
        let Thresholds { background, hard } = thresholds;
        let bytes = |pages: u64| pages.saturating_mul(page_size);
        Self {
            background: bytes(background),
            freerun_ceiling: bytes(background.midpoint(hard)),
            hard: bytes(hard),
        }
    }
}

impl DeviceRates {
    /// The rates of the device `later`. If the reading `earlier` does not hold the
    /// device, each rate is 0, because its start is not known.
    fn between(earlier: &Reading, later: &Device, elapsed: Duration) -> Self {
        let before = earlier
            .devices
            .iter()
            .find(|device| device.name == later.name)
            .map_or(later.transferred, |device| device.transferred);
        let rate = |count: fn(Transferred) -> u64| {
            let moved = count(later.transferred).saturating_sub(count(before));
            per_second(moved, elapsed)
        };
        Self {
            name: later.name.clone(),
            read: rate(|transferred| transferred.read),
            write: rate(|transferred| transferred.written),
            reads_in_flight: later.in_flight.reads,
            writes_in_flight: later.in_flight.writes,
        }
    }
}

impl Trend {
    /// The trend from the backlog `earlier` to the backlog `later`.
    fn between(earlier: u64, later: u64, elapsed: Duration) -> Self {
        match NonZeroU64::new(per_second(earlier.saturating_sub(later), elapsed)) {
            Some(decrease) => Self::Falling(time_for(later, decrease)),
            None if later > earlier => Self::Growing,
            None => Self::Steady,
        }
    }
}

impl Estimate {
    /// The estimate from two readings and the instant of each one.
    pub fn between_timed((start, earlier): &Timed, (end, later): &Timed) -> Self {
        Self::between(earlier, later, end.saturating_duration_since(*start))
    }

    /// The estimate from two readings that are `elapsed` apart.
    ///
    /// Give the measured time and not the interval that the person asked for. A
    /// loaded host sleeps longer.
    pub fn between(earlier: &Reading, later: &Reading, elapsed: Duration) -> Self {
        let backlog = backlog_of(later);
        let limits = Limits::of(later.thresholds, later.page_size);
        let devices: Vec<DeviceRates> = later
            .devices
            .iter()
            .map(|device| DeviceRates::between(earlier, device, elapsed))
            .collect();
        let sum = |rate: fn(&DeviceRates) -> u64| {
            devices
                .iter()
                .map(rate)
                .fold(0, |sum: u64, rate| sum.saturating_add(rate))
        };
        let write_rate = sum(|device| device.write);
        let write_speed = NonZeroU64::new(write_rate);

        let state = match write_speed {
            _ if backlog == 0 => State::Clear,
            Some(speed) => State::Draining(time_for(backlog, speed)),
            None if backlog <= limits.background => State::Held,
            None => State::Stalled,
        };
        let writers = match backlog.saturating_sub(limits.freerun_ceiling) {
            0 => Writers::Run,
            above => Writers::Paused(write_speed.map(|speed| time_for(above, speed))),
        };
        Self {
            state,
            dirty: later.dirty,
            writeback: later.writeback,
            backlog,
            limits,
            write_rate,
            read_rate: sum(|device| device.read),
            trend: Trend::between(backlog_of(earlier), backlog, elapsed),
            writers,
            devices,
        }
    }
}

/// B of one reading. The kernel adds the same two values before it compares them
/// with its limits.
fn backlog_of(reading: &Reading) -> u64 {
    reading.dirty.saturating_add(reading.writeback)
}

/// The rate of `bytes` in the time `elapsed`, for one second.
///
/// The rate rounds up, thus only 0 bytes give a rate of 0. No time counts as 1 ns.
fn per_second(bytes: u64, elapsed: Duration) -> u64 {
    // The product is below 2^94, thus it fits.
    let rate = (u128::from(bytes) * NANOS_PER_SECOND).div_ceil(elapsed.as_nanos().max(1));
    u64::try_from(rate).unwrap_or(u64::MAX)
}

/// The time that `bytes` need at the speed of `speed` bytes in each second.
fn time_for(bytes: u64, speed: NonZeroU64) -> Duration {
    let seconds = bytes / speed;
    // The rest is less than the speed, thus the part is less than one second, and it
    // fits.
    let part = u128::from(bytes % speed) * NANOS_PER_SECOND / u128::from(speed.get());
    Duration::new(seconds, u32::try_from(part).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::Device;
    use crate::sources::{InFlight, Thresholds, Transferred};

    /// One second.
    const SECOND: Duration = Duration::from_secs(1);

    /// The background limit of [`reading`], in bytes: 100 pages.
    const BACKGROUND: u64 = 409_600;

    /// The freerun ceiling of [`reading`], in bytes: 200 pages.
    const CEILING: u64 = 819_200;

    /// A reading with `dirty` bytes and no writeback, and with the counters `written`
    /// of the disks `disk0`, `disk1`, and so on.
    fn reading(dirty: u64, written: &[u64]) -> Reading {
        Reading {
            dirty,
            writeback: 0,
            thresholds: Thresholds {
                background: 100,
                hard: 300,
            },
            page_size: 4096,
            devices: written
                .iter()
                .enumerate()
                .map(|(index, written)| device(&format!("disk{index}"), 0, *written))
                .collect(),
        }
    }

    /// A device with these counters and with 2 reads and 5 writes in flight.
    fn device(name: &str, read: u64, written: u64) -> Device {
        Device {
            name: name.to_owned(),
            transferred: Transferred { read, written },
            in_flight: InFlight {
                reads: 2,
                writes: 5,
            },
        }
    }

    /// The estimate one second after a reading with the backlog `before`, for the
    /// backlog `after` and the write rate `rate`.
    fn estimate(before: u64, after: u64, rate: u64) -> Estimate {
        Estimate::between(&reading(before, &[0]), &reading(after, &[rate]), SECOND)
    }

    #[test]
    fn the_backlog_is_the_sum_of_dirty_and_writeback() {
        let mut later = reading(3000, &[1000]);
        later.writeback = 2000;
        let estimate = Estimate::between(&reading(0, &[0]), &later, SECOND);
        assert_eq!(
            (estimate.dirty, estimate.writeback, estimate.backlog),
            (3000, 2000, 5000)
        );
        assert_eq!(estimate.state, State::Draining(Duration::from_secs(5)));
    }

    #[test]
    fn the_limits_are_pages_and_the_ceiling_is_their_midpoint() {
        let expected = Limits {
            background: BACKGROUND,
            freerun_ceiling: CEILING,
            hard: 1_228_800,
        };
        assert_eq!(estimate(0, 0, 0).limits, expected);

        // The host of the issue: 2 GiB, 5 GiB, and 8 GiB.
        let mut later = reading(0, &[0]);
        later.thresholds = Thresholds {
            background: 524_288,
            hard: 2_097_152,
        };
        let limits = Estimate::between(&later, &later, SECOND).limits;
        assert_eq!(limits.background, 2_147_483_648);
        assert_eq!(limits.freerun_ceiling, 5_368_709_120);
        assert_eq!(limits.hard, 8_589_934_592);
    }

    #[test]
    fn a_host_with_no_backlog_is_clear_also_when_the_disk_writes() {
        assert_eq!(estimate(0, 0, 0).state, State::Clear);
        assert_eq!(estimate(500, 0, 1000).state, State::Clear);
    }

    #[test]
    fn a_disk_that_writes_drains_the_backlog() {
        assert_eq!(
            estimate(0, 1000, 400).state,
            State::Draining(Duration::from_millis(2500))
        );
        // One byte in each second is a write rate too.
        assert_eq!(
            estimate(0, 7, 1).state,
            State::Draining(Duration::from_secs(7))
        );
    }

    #[test]
    fn a_disk_that_does_not_write_holds_the_backlog_up_to_the_background_limit() {
        for backlog in [1, BACKGROUND - 1, BACKGROUND] {
            assert_eq!(estimate(0, backlog, 0).state, State::Held, "{backlog}");
        }
        for backlog in [BACKGROUND + 1, CEILING + 1, u64::MAX] {
            assert_eq!(estimate(0, backlog, 0).state, State::Stalled, "{backlog}");
        }
    }

    #[test]
    fn a_backlog_that_decreases_falls_in_the_backlog_divided_by_the_decrease() {
        // N is 500 bytes in each second, and W has no effect on the trend.
        for rate in [0, 100_000] {
            assert_eq!(
                estimate(1500, 1000, rate).trend,
                Trend::Falling(Duration::from_secs(2))
            );
        }
        assert_eq!(estimate(1500, 0, 0).trend, Trend::Falling(Duration::ZERO));
        assert_eq!(
            estimate(1001, 1000, 0).trend,
            Trend::Falling(Duration::from_secs(1000))
        );
    }

    #[test]
    fn a_backlog_that_stays_is_steady_and_one_that_increases_is_growing() {
        for rate in [0, 100_000] {
            assert_eq!(estimate(1000, 1000, rate).trend, Trend::Steady);
            assert_eq!(estimate(1000, 1001, rate).trend, Trend::Growing);
        }
    }

    #[test]
    fn the_trend_compares_the_sums_of_dirty_and_writeback() {
        let mut earlier = reading(1000, &[0]);
        earlier.writeback = 0;
        let mut later = reading(400, &[0]);
        later.writeback = 600;
        assert_eq!(
            Estimate::between(&earlier, &later, SECOND).trend,
            Trend::Steady
        );
    }

    #[test]
    fn the_smallest_decrease_in_a_long_time_is_not_steady() {
        let day = Duration::from_hours(24);
        let estimate = Estimate::between(&reading(1001, &[0]), &reading(1000, &[0]), day);
        assert!(matches!(estimate.trend, Trend::Falling(_)), "{estimate:?}");
    }

    #[test]
    fn programs_wait_only_above_the_freerun_ceiling() {
        for backlog in [0, BACKGROUND + 1, CEILING - 1, CEILING] {
            assert_eq!(estimate(0, backlog, 100).writers, Writers::Run, "{backlog}");
        }
        assert_eq!(
            estimate(0, CEILING + 1, 1).writers,
            Writers::Paused(Some(SECOND))
        );
        assert_eq!(
            estimate(0, CEILING + 1000, 400).writers,
            Writers::Paused(Some(Duration::from_millis(2500)))
        );
    }

    #[test]
    fn programs_wait_with_no_known_end_when_the_disk_does_not_write() {
        let estimate = estimate(0, CEILING + 1, 0);
        assert_eq!(estimate.writers, Writers::Paused(None));
        assert_eq!(estimate.state, State::Stalled);
    }

    #[test]
    fn the_rates_are_sums_over_the_devices() {
        let mut earlier = reading(0, &[]);
        earlier.devices = vec![device("sda", 100, 1000), device("sdb", 50, 70)];
        let mut later = reading(6000, &[]);
        later.devices = vec![device("sda", 300, 3000), device("sdb", 150, 1070)];
        let estimate = Estimate::between(&earlier, &later, SECOND);
        assert_eq!((estimate.read_rate, estimate.write_rate), (300, 3000));
        assert_eq!(estimate.state, State::Draining(Duration::from_secs(2)));
        assert_eq!(
            estimate.devices,
            [("sda", 200, 2000), ("sdb", 100, 1000)].map(|(name, read, write)| DeviceRates {
                name: name.to_owned(),
                read,
                write,
                reads_in_flight: 2,
                writes_in_flight: 5,
            })
        );
    }

    #[test]
    fn a_device_pairs_with_its_name_and_not_with_its_place() {
        let mut earlier = reading(0, &[]);
        earlier.devices = vec![device("sdb", 0, 70), device("sda", 0, 1000)];
        let mut later = reading(0, &[]);
        later.devices = vec![
            device("sda", 0, 1001),
            device("sdb", 0, 72),
            device("sdc", 9000, 9000),
        ];
        let estimate = Estimate::between(&earlier, &later, SECOND);
        let rates: Vec<u64> = estimate.devices.iter().map(|device| device.write).collect();
        // The first reading holds no `sdc`, thus its rate is not known.
        assert_eq!(rates, [1, 2, 0]);
        assert_eq!(estimate.read_rate, 0);
    }

    #[test]
    fn a_counter_that_decreases_counts_as_0() {
        let earlier = reading(1000, &[5000, 100]);
        let later = reading(1000, &[10, 350]);
        let estimate = Estimate::between(&earlier, &later, SECOND);
        assert_eq!(estimate.write_rate, 250);

        let estimate = Estimate::between(&reading(1000, &[5000]), &reading(1000, &[10]), SECOND);
        assert_eq!(estimate.write_rate, 0);
        assert_eq!(estimate.state, State::Held);
    }

    #[test]
    fn a_rate_uses_the_time_between_the_two_readings() {
        for (elapsed, rate) in [
            (Duration::from_millis(250), 4000),
            (Duration::from_secs(4), 250),
            (Duration::from_millis(1500), 667),
        ] {
            let estimate =
                Estimate::between(&reading(1000, &[0]), &reading(1000, &[1000]), elapsed);
            assert_eq!(estimate.write_rate, rate, "{elapsed:?}");
        }
    }

    /// A rate that rounds down makes a slow disk look like a disk that does not
    /// write.
    #[test]
    fn a_small_write_in_a_long_time_is_not_a_rate_of_0() {
        let estimate = Estimate::between(
            &reading(1000, &[0]),
            &reading(1000, &[512]),
            Duration::from_hours(24),
        );
        assert_eq!(estimate.write_rate, 1);
        assert!(matches!(estimate.state, State::Draining(_)), "{estimate:?}");
    }

    #[test]
    fn no_time_between_the_readings_causes_no_panic() {
        let estimate = Estimate::between(
            &reading(2000, &[0]),
            &reading(1000, &[u64::MAX]),
            Duration::ZERO,
        );
        assert_eq!(estimate.write_rate, u64::MAX);
        assert_eq!(estimate.state, State::Draining(Duration::ZERO));
    }

    #[test]
    fn the_largest_values_cause_no_panic() {
        let mut largest = reading(u64::MAX, &[]);
        largest.writeback = u64::MAX;
        largest.page_size = u64::MAX;
        largest.thresholds = Thresholds {
            background: u64::MAX,
            hard: u64::MAX,
        };
        largest.devices = ["sda", "sdb"]
            .map(|name| Device {
                in_flight: InFlight {
                    reads: u64::MAX,
                    writes: u64::MAX,
                },
                ..device(name, u64::MAX, u64::MAX)
            })
            .to_vec();
        let mut smallest = reading(0, &[]);
        smallest.devices = vec![device("sda", 0, 0), device("sdb", 0, 0)];

        for elapsed in [Duration::ZERO, Duration::from_millis(250), Duration::MAX] {
            for (earlier, later) in [
                (&smallest, &largest),
                (&largest, &smallest),
                (&largest, &largest),
            ] {
                let estimate = Estimate::between(earlier, later, elapsed);
                assert_eq!(estimate.devices.len(), 2);
            }
        }

        let estimate = Estimate::between(&smallest, &largest, Duration::from_millis(250));
        assert_eq!(estimate.backlog, u64::MAX);
        assert_eq!(estimate.write_rate, u64::MAX);
        assert_eq!(estimate.limits.freerun_ceiling, u64::MAX);
        assert_eq!(estimate.writers, Writers::Run);
        assert_eq!(estimate.state, State::Draining(SECOND));

        // The longest time: the largest backlog, and 1 byte in each second.
        let estimate = Estimate::between(&reading(0, &[0]), &reading(u64::MAX, &[1]), SECOND);
        assert_eq!(
            estimate.state,
            State::Draining(Duration::from_secs(u64::MAX))
        );
    }
}

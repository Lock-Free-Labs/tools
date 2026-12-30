//! The report of one estimate: one JSON object for a program, or one value on each
//! line for a person.

use std::time::Duration;

use human_bytes::human_bytes;
use serde::Serialize;

use crate::estimate::{DeviceRates, Estimate, State, Trend, Writers};

/// The JSON object. The order of the fields is the order of the keys.
#[derive(Serialize)]
struct Document<'a> {
    state: &'static str,
    dirty_bytes: u64,
    writeback_bytes: u64,
    backlog_bytes: u64,
    background_limit_bytes: u64,
    hard_limit_bytes: u64,
    freerun_ceiling_bytes: u64,
    write_bytes_per_second: u64,
    read_bytes_per_second: u64,
    drain_seconds: Option<f64>,
    backlog_trend: &'static str,
    trend_drain_seconds: Option<f64>,
    writers_wait: bool,
    seconds_until_writes_resume: Option<f64>,
    devices: Vec<DeviceDocument<'a>>,
}

/// The JSON object of one device.
#[derive(Serialize)]
struct DeviceDocument<'a> {
    name: &'a str,
    inflight_reads: u64,
    inflight_writes: u64,
    read_bytes_per_second: u64,
    write_bytes_per_second: u64,
}

impl<'a> From<&'a DeviceRates> for DeviceDocument<'a> {
    fn from(device: &'a DeviceRates) -> Self {
        Self {
            name: &device.name,
            inflight_reads: device.reads_in_flight,
            inflight_writes: device.writes_in_flight,
            read_bytes_per_second: device.read,
            write_bytes_per_second: device.write,
        }
    }
}

/// The report as one JSON object, with a newline at its end. A time that does not
/// apply is `null`.
///
/// # Errors
///
/// Returns the error of `serde_json`.
pub fn json(estimate: &Estimate) -> serde_json::Result<String> {
    let document = Document {
        state: state_name(estimate.state),
        dirty_bytes: estimate.dirty,
        writeback_bytes: estimate.writeback,
        backlog_bytes: estimate.backlog,
        background_limit_bytes: estimate.limits.background,
        hard_limit_bytes: estimate.limits.hard,
        freerun_ceiling_bytes: estimate.limits.freerun_ceiling,
        write_bytes_per_second: estimate.write_rate,
        read_bytes_per_second: estimate.read_rate,
        drain_seconds: drain_time(estimate.state).map(seconds),
        backlog_trend: trend_name(estimate.trend),
        trend_drain_seconds: trend_time(estimate.trend).map(seconds),
        writers_wait: estimate.writers != Writers::Run,
        seconds_until_writes_resume: resume_time(estimate.writers).map(seconds),
        devices: estimate.devices.iter().map(DeviceDocument::from).collect(),
    };
    let mut text = serde_json::to_string_pretty(&document)?;
    text.push('\n');
    Ok(text)
}

/// The report for a person, with one value on each line. A time that does not apply
/// has no line, but a backlog that does not drain gives the reason.
pub fn text(estimate: &Estimate) -> String {
    let limits = estimate.limits;
    let mut rows = vec![
        ("State".to_owned(), state_name(estimate.state).to_owned()),
        ("Dirty pages".to_owned(), size(estimate.dirty)),
        ("Writeback pages".to_owned(), size(estimate.writeback)),
        ("Backlog".to_owned(), size(estimate.backlog)),
        ("Background limit".to_owned(), size(limits.background)),
        ("Freerun ceiling".to_owned(), size(limits.freerun_ceiling)),
        ("Hard limit".to_owned(), size(limits.hard)),
        ("Write rate".to_owned(), rate(estimate.write_rate)),
        ("Read rate".to_owned(), rate(estimate.read_rate)),
        (
            "Time to drain".to_owned(),
            match drain_time(estimate.state) {
                Some(time) => durations::elapsed(time),
                None if estimate.state == State::Stalled => {
                    "none: the disk must write, but it does not".to_owned()
                }
                None => "none: the kernel writes these pages when they expire".to_owned(),
            },
        ),
        ("Trend".to_owned(), trend_name(estimate.trend).to_owned()),
    ];
    if let Some(time) = trend_time(estimate.trend) {
        rows.push((
            "Time to drain at the trend".to_owned(),
            durations::elapsed(time),
        ));
    }
    let wait = match estimate.writers {
        Writers::Run => "no",
        Writers::Paused(_) => "yes",
    };
    rows.push(("Writers wait".to_owned(), wait.to_owned()));
    if let Some(time) = resume_time(estimate.writers) {
        rows.push((
            "Time until writes resume".to_owned(),
            durations::elapsed(time),
        ));
    }
    for device in &estimate.devices {
        let name = &device.name;
        rows.extend([
            (format!("{name} write rate"), rate(device.write)),
            (format!("{name} read rate"), rate(device.read)),
            (
                format!("{name} writes in flight"),
                device.writes_in_flight.to_string(),
            ),
            (
                format!("{name} reads in flight"),
                device.reads_in_flight.to_string(),
            ),
        ]);
    }

    let width = rows
        .iter()
        .map(|(label, _)| label.chars().count())
        .max()
        .unwrap_or_default();
    // The width of a format counts characters and not bytes.
    rows.iter()
        .map(|(label, value)| format!("{label:<width$}  {value}\n"))
        .collect()
}

/// The name of a state, in both reports and in the live view.
pub fn state_name(state: State) -> &'static str {
    match state {
        State::Clear => "clear",
        State::Draining(_) => "draining",
        State::Held => "held",
        State::Stalled => "stalled",
    }
}

/// The name of a trend, in both reports and in the live view.
pub fn trend_name(trend: Trend) -> &'static str {
    match trend {
        Trend::Falling(_) => "falling",
        Trend::Steady => "steady",
        Trend::Growing => "growing",
    }
}

/// The time to drain, in both reports and in the live view. A backlog that does not
/// drain has none.
pub fn drain_time(state: State) -> Option<Duration> {
    match state {
        State::Clear => Some(Duration::ZERO),
        State::Draining(time) => Some(time),
        State::Held | State::Stalled => None,
    }
}

/// The time to drain at the trend, when the backlog decreases.
fn trend_time(trend: Trend) -> Option<Duration> {
    match trend {
        Trend::Falling(time) => Some(time),
        Trend::Steady | Trend::Growing => None,
    }
}

/// The time until the disk takes writes again, when programs wait and the disk
/// writes.
fn resume_time(writers: Writers) -> Option<Duration> {
    match writers {
        Writers::Paused(time) => time,
        Writers::Run => None,
    }
}

/// The seconds of `time`, with one decimal.
fn seconds(time: Duration) -> f64 {
    (time.as_secs_f64() * 10.0).round() / 10.0
}

/// A size for a person, for example `1.7 GiB`.
#[expect(
    clippy::cast_precision_loss,
    reason = "the text has one decimal, thus the lost digits do not show"
)]
pub fn size(bytes: u64) -> String {
    human_bytes(bytes as f64)
}

/// A rate for a person, for example `138 MiB/s`.
pub fn rate(bytes_per_second: u64) -> String {
    format!("{}/s", size(bytes_per_second))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::estimate::{DeviceRates, Limits, State, Trend, Writers};

    /// The estimate of the example of issue #929.
    fn draining() -> Estimate {
        Estimate {
            state: State::Draining(Duration::from_millis(12_601)),
            dirty: 1_815_085_056,
            writeback: 8_388_608,
            backlog: 1_823_473_664,
            limits: Limits {
                background: 2_147_483_648,
                freerun_ceiling: 5_368_709_120,
                hard: 8_589_934_592,
            },
            write_rate: 144_703_488,
            read_rate: 0,
            trend: Trend::Falling(Duration::from_millis(12_149)),
            writers: Writers::Run,
            devices: vec![DeviceRates {
                name: "nvme0n1".to_owned(),
                read: 0,
                write: 144_703_488,
                reads_in_flight: 0,
                writes_in_flight: 157,
            }],
        }
    }

    /// An estimate with no write rate, for the backlog `backlog`.
    fn no_writes(state: State, backlog: u64) -> Estimate {
        let mut estimate = draining();
        estimate.state = state;
        estimate.dirty = backlog;
        estimate.writeback = 0;
        estimate.backlog = backlog;
        estimate.write_rate = 0;
        for device in &mut estimate.devices {
            device.write = 0;
        }
        estimate
    }

    /// The value of `key` in the JSON report of `estimate`.
    fn value(estimate: &Estimate, key: &str) -> serde_json::Value {
        let text = json(estimate).expect("a report");
        let report: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        report
            .get(key)
            .unwrap_or_else(|| panic!("no key {key} in {text}"))
            .clone()
    }

    #[test]
    fn the_json_report_is_the_example_of_the_issue() {
        assert_eq!(
            json(&draining()).expect("a report"),
            r#"{
  "state": "draining",
  "dirty_bytes": 1815085056,
  "writeback_bytes": 8388608,
  "backlog_bytes": 1823473664,
  "background_limit_bytes": 2147483648,
  "hard_limit_bytes": 8589934592,
  "freerun_ceiling_bytes": 5368709120,
  "write_bytes_per_second": 144703488,
  "read_bytes_per_second": 0,
  "drain_seconds": 12.6,
  "backlog_trend": "falling",
  "trend_drain_seconds": 12.1,
  "writers_wait": false,
  "seconds_until_writes_resume": null,
  "devices": [
    {
      "name": "nvme0n1",
      "inflight_reads": 0,
      "inflight_writes": 157,
      "read_bytes_per_second": 0,
      "write_bytes_per_second": 144703488
    }
  ]
}
"#
        );
    }

    #[test]
    fn the_json_report_names_each_state_and_gives_its_time() {
        for (state, name, seconds) in [
            (State::Clear, "clear", serde_json::json!(0.0)),
            (
                State::Draining(Duration::from_millis(1250)),
                "draining",
                serde_json::json!(1.3),
            ),
            (State::Held, "held", serde_json::Value::Null),
            (State::Stalled, "stalled", serde_json::Value::Null),
        ] {
            let mut estimate = draining();
            estimate.state = state;
            assert_eq!(value(&estimate, "state"), name);
            assert_eq!(value(&estimate, "drain_seconds"), seconds, "{name}");
        }
    }

    #[test]
    fn the_json_report_names_each_trend_and_gives_its_time() {
        for (trend, name, seconds) in [
            (
                Trend::Falling(Duration::from_secs(90)),
                "falling",
                serde_json::json!(90.0),
            ),
            (Trend::Steady, "steady", serde_json::Value::Null),
            (Trend::Growing, "growing", serde_json::Value::Null),
        ] {
            let mut estimate = draining();
            estimate.trend = trend;
            assert_eq!(value(&estimate, "backlog_trend"), name);
            assert_eq!(value(&estimate, "trend_drain_seconds"), seconds, "{name}");
        }
    }

    #[test]
    fn the_json_report_tells_if_programs_wait_and_for_how_long() {
        for (writers, wait, seconds) in [
            (Writers::Run, false, serde_json::Value::Null),
            (Writers::Paused(None), true, serde_json::Value::Null),
            (
                Writers::Paused(Some(Duration::from_millis(3500))),
                true,
                serde_json::json!(3.5),
            ),
        ] {
            let mut estimate = draining();
            estimate.writers = writers;
            assert_eq!(value(&estimate, "writers_wait"), wait);
            assert_eq!(value(&estimate, "seconds_until_writes_resume"), seconds);
        }
    }

    #[test]
    fn the_text_of_a_backlog_that_drains() {
        assert_eq!(
            text(&draining()),
            "\
State                       draining
Dirty pages                 1.7 GiB
Writeback pages             8 MiB
Backlog                     1.7 GiB
Background limit            2 GiB
Freerun ceiling             5 GiB
Hard limit                  8 GiB
Write rate                  138 MiB/s
Read rate                   0 B/s
Time to drain               12s
Trend                       falling
Time to drain at the trend  12s
Writers wait                no
nvme0n1 write rate          138 MiB/s
nvme0n1 read rate           0 B/s
nvme0n1 writes in flight    157
nvme0n1 reads in flight     0
"
        );
    }

    #[test]
    fn the_text_of_a_backlog_that_the_kernel_holds() {
        let mut estimate = no_writes(State::Held, 1_048_576);
        estimate.trend = Trend::Steady;
        assert_eq!(
            text(&estimate),
            "\
State                     held
Dirty pages               1 MiB
Writeback pages           0 B
Backlog                   1 MiB
Background limit          2 GiB
Freerun ceiling           5 GiB
Hard limit                8 GiB
Write rate                0 B/s
Read rate                 0 B/s
Time to drain             none: the kernel writes these pages when they expire
Trend                     steady
Writers wait              no
nvme0n1 write rate        0 B/s
nvme0n1 read rate         0 B/s
nvme0n1 writes in flight  157
nvme0n1 reads in flight   0
"
        );
    }

    #[test]
    fn the_text_of_a_disk_that_must_write_but_does_not() {
        let mut estimate = no_writes(State::Stalled, 6_442_450_944);
        estimate.trend = Trend::Growing;
        estimate.writers = Writers::Paused(None);
        assert_eq!(
            text(&estimate),
            "\
State                     stalled
Dirty pages               6 GiB
Writeback pages           0 B
Backlog                   6 GiB
Background limit          2 GiB
Freerun ceiling           5 GiB
Hard limit                8 GiB
Write rate                0 B/s
Read rate                 0 B/s
Time to drain             none: the disk must write, but it does not
Trend                     growing
Writers wait              yes
nvme0n1 write rate        0 B/s
nvme0n1 read rate         0 B/s
nvme0n1 writes in flight  157
nvme0n1 reads in flight   0
"
        );
    }

    #[test]
    fn the_text_gives_the_time_until_writes_resume() {
        let mut estimate = draining();
        estimate.writers = Writers::Paused(Some(Duration::from_secs(65)));
        let text = text(&estimate);
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| {
                line.contains("rite") && line.contains("resume") || line.contains("wait")
            })
            .collect();
        assert_eq!(
            lines,
            [
                "Writers wait                yes",
                "Time until writes resume    1m 05s",
            ]
        );
    }

    #[test]
    fn the_text_of_a_clear_host_gives_no_time_to_drain() {
        let text = text(&no_writes(State::Clear, 0));
        assert!(
            text.starts_with("State                       clear\n"),
            "{text}"
        );
        assert!(
            text.contains("\nTime to drain               0s\n"),
            "{text}"
        );
    }

    #[test]
    fn a_name_with_multibyte_characters_keeps_the_column() {
        let mut estimate = draining();
        for device in &mut estimate.devices {
            device.name = "disque-é-très-long".to_owned();
        }
        let text = text(&estimate);
        assert!(
            text.contains("\ndisque-é-très-long write rate        138 MiB/s\n"),
            "{text}"
        );
        assert!(
            text.contains("\ndisque-é-très-long writes in flight  157\n"),
            "{text}"
        );
    }
    #[test]
    fn the_largest_size_has_a_text() {
        assert_eq!(size(u64::MAX), "16 EiB");
        assert_eq!(size(1), "1 B");
    }
}

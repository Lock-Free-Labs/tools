//! `dca`, the Draining Cache Analyzer: how much data waits in the RAM of a Linux
//! host for its disks, and how long the disks need to write it.
//!
//! `dca` takes two readings, makes one [`Estimate`] from them, prints one report, and
//! stops. It reads only files, thus it needs no unsafe code and no child process.
//!
//! Each module compiles on each platform. Only [`page_size`] differs, and it stops
//! `dca` on a host that is not a Linux host.

#![forbid(unsafe_code)]

mod estimate;
#[cfg(test)]
mod fixture;
mod reader;
mod report;
mod sources;

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use buildinfo::version_string;
use clap::{Parser, ValueEnum};
use thiserror::Error;

use crate::estimate::Estimate;
use crate::reader::Reader;

/// Tells how much data waits in the RAM of this Linux host for its disks, and how
/// long the disks need to write it.
///
/// The kernel keeps written data in RAM as dirty pages when programs write faster
/// than a disk. dca takes two readings, prints one report, and stops.
#[derive(Debug, Parser)]
#[command(name = "dca", version = version_string!())]
struct Cli {
    #[arg(skip = Duration::ZERO)]
    interval: Duration,

    #[arg(skip)]
    devices: Vec<String>,

    #[arg(skip = Format::Human)]
    format: Format,
}

/// The form of the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    /// One value on each line, for a person.
    Human,
    /// One JSON object, for a program.
    Json,
}

/// The reason why `dca` gives no report.
#[derive(Debug, Error)]
enum Failure {
    /// This host is not a Linux host.
    #[error("")]
    NotLinux,
    /// A file of the kernel gives no reading.
    #[error("")]
    Reader(#[from] reader::Error),
    /// The report does not become JSON.
    #[error("")]
    Json(#[from] serde_json::Error),
}

/// Refuses an interval that is too short.
fn at_least_the_minimum(interval: Duration) -> Result<Duration, String> {
    Ok(interval)
}

/// Takes one reading, waits with `wait`, takes a second reading, and gives the
/// estimate of the two. `clock` gives the time of each reading.
fn observe(
    reader: &Reader,
    _clock: impl FnMut() -> Instant,
    _wait: impl FnOnce(),
) -> Result<Estimate, reader::Error> {
    let reading = reader.read()?;
    Ok(Estimate::between(&reading, &reading, Duration::ZERO))
}

/// The report that `cli` asks for, from the files below `root`.
///
/// `page_size` is `None` on a host that is not a Linux host.
fn run(_cli: &Cli, _root: &Path, _page_size: Option<u64>) -> Result<String, Failure> {
    Ok(String::new())
}

fn main() -> ExitCode {
    let _ = Cli::parse();
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;
    use crate::estimate::{State, Trend};
    use crate::fixture::{Fixture, PAGE_SIZE};

    /// The command line `arguments` after the name of the program.
    fn cli(arguments: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from([&["dca"], arguments].concat())
    }

    /// The text of the usage error of `arguments`, without color.
    fn usage_error(arguments: &[&str]) -> String {
        let error = cli(arguments).expect_err("a usage error");
        testcolor::strip_ansi(&error.render().to_string())
    }

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn the_defaults_are_one_second_and_the_text_for_a_person() {
        let cli = cli(&[]).expect("a command line");
        assert_eq!(cli.interval, Duration::from_secs(1));
        assert_eq!(cli.format, Format::Human);
        assert!(cli.devices.is_empty());
    }

    #[test]
    fn each_flag_has_a_value() {
        let cli = cli(&[
            "--interval",
            "500ms",
            "--device",
            "sda",
            "--device",
            "nvme0n1",
            "--format",
            "json",
        ])
        .expect("a command line");
        assert_eq!(cli.interval, Duration::from_millis(500));
        assert_eq!(cli.format, Format::Json);
        assert_eq!(cli.devices, ["sda", "nvme0n1"]);
    }

    #[test]
    fn an_interval_below_250_ms_is_a_usage_error() {
        let least = cli(&["--interval", "250ms"]).expect("the minimum");
        assert_eq!(least.interval, Duration::from_millis(250));
        let error = usage_error(&["--interval", "249ms"]);
        assert!(
            error.contains(
                "the interval 249ms is below the minimum of 250ms, and a shorter interval gives a \
                 rate with too much noise: give 250ms or more"
            ),
            "{error}"
        );
    }

    #[test]
    fn an_interval_that_is_not_a_duration_is_a_usage_error() {
        let error = usage_error(&["--interval", "2"]);
        assert!(error.contains("`2` has no unit"), "{error}");
    }

    #[test]
    fn a_host_that_is_not_a_linux_host_gets_one_line() {
        // The root does not exist, thus a read of a file gives a different error.
        let root = Path::new("/this/root/does/not/exist");
        let failure = run(&cli(&[]).expect("a command line"), root, None).expect_err("a failure");
        assert_eq!(
            failure.to_string(),
            "dca needs Linux: it reads /proc and /sys/block."
        );
    }

    #[test]
    fn a_failure_of_the_reader_names_the_program() {
        let fixture = Fixture::new();
        let failure = run(
            &cli(&[]).expect("a command line"),
            fixture.root(),
            Some(PAGE_SIZE),
        )
        .expect_err("a host with no disk");
        assert!(
            failure.to_string().starts_with("dca: no entry of "),
            "{failure}"
        );
    }

    #[test]
    fn a_failure_of_the_json_says_that_it_is_a_bug() {
        let error = serde_json::from_str::<bool>("x").expect_err("not JSON");
        let text = Failure::from(error).to_string();
        assert!(
            text.starts_with("dca: cannot write the report as JSON: "),
            "{text}"
        );
        assert!(
            text.ends_with(
                "\n\nThis failure is a bug in dca. No fix is recommended, because the cause needs a \
                 debug session.\nReport the bug with this message and the output of `dca --version`."
            ),
            "{text}"
        );
    }

    /// The rate comes from the measured time. A loaded host sleeps longer than the
    /// interval, and here the wait takes 4 s of the clock of the test.
    #[test]
    fn the_estimate_uses_the_measured_time_between_the_two_readings() {
        let fixture = Fixture::new();
        fixture.memory(1000, 0);
        fixture.disk("sda", 100, 1000);
        let reader = Reader::open(fixture.root(), PAGE_SIZE, &[]).expect("a reader");
        let start = Instant::now();
        let mut times = [start, start + Duration::from_secs(4)].into_iter();
        let estimate = observe(
            &reader,
            || times.next().expect("two looks at the clock"),
            || {
                fixture.memory(600, 0);
                fixture.device("sda", 300, 9000);
            },
        )
        .expect("an estimate");
        assert_eq!(estimate.write_rate, 8000 * 512 / 4);
        assert_eq!(estimate.read_rate, 200 * 512 / 4);
        assert_eq!(estimate.state, State::Draining(Duration::from_millis(600)));
        assert_eq!(estimate.trend, Trend::Falling(Duration::from_secs(6)));
    }

    /// The whole run, on each platform, with a tree in place of the root.
    #[test]
    fn a_run_gives_the_report_in_the_format_of_the_command_line() {
        let fixture = Fixture::new();
        fixture.disk("sda", 100, 1000);
        fixture.device("dm-0", 100, 1000);
        let report = |arguments: &[&str]| {
            let arguments = [&["--interval", "250ms"], arguments].concat();
            let cli = cli(&arguments).expect("a command line");
            run(&cli, fixture.root(), Some(PAGE_SIZE)).expect("a report")
        };

        let text = report(&[]);
        assert!(text.starts_with("State "), "{text}");
        assert!(text.contains("\nsda write rate "), "{text}");
        assert!(!text.contains("dm-0"), "{text}");

        let text = report(&["--format", "json", "--device", "dm-0"]);
        let json: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(json["backlog_bytes"], 1024 * 1024);
        assert_eq!(json["devices"][0]["name"], "dm-0");
        assert_eq!(json["devices"].as_array().map(Vec::len), Some(1));
    }
}

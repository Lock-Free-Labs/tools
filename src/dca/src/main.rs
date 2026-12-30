//! `dca`, the Draining Cache Analyzer: how much data waits in the RAM of a Linux
//! host for its disks, and how long the disks need to write it.
//!
//! On a terminal, `dca` shows a [`live`] view, which takes a reading each interval. In
//! each other place, it takes two readings, makes one [`Estimate`] from them, prints one
//! report, and stops. It reads only files, thus it needs no unsafe code and no child
//! process.
//!
//! Each module compiles on each platform. Only [`page_size`] differs, and it stops
//! `dca` on a host that is not a Linux host.

#![forbid(unsafe_code)]
// A terminal that is gone takes no text, and the print macros panic then. Each
// message goes through a function that drops that fault.
#![deny(clippy::print_stdout, clippy::print_stderr)]

mod estimate;
#[cfg(test)]
mod fixture;
mod frame;
mod history;
mod live;
mod reader;
mod report;
mod sources;

use std::fmt::Display;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use buildinfo::version_string;
use clap::error::ErrorKind;
use clap::{CommandFactory, Parser, ValueEnum};
use liveframe::Mode;
use thiserror::Error;

use crate::estimate::Estimate;
use crate::reader::Reader;

/// The directory that holds `proc` and `sys` on a host.
const ROOT: &str = "/";

/// The shortest time between two readings. A shorter time gives a rate with too
/// much noise.
const MIN_INTERVAL: Duration = Duration::from_millis(250);

/// The length of the history when the command line gives none.
const DEFAULT_WINDOW: Duration = Duration::from_mins(15);

/// The smallest count of intervals in a window. A shorter history has too few
/// readings to show a change.
const MIN_INTERVALS_PER_WINDOW: u32 = 10;

/// The part of the long help about the live view.
const LIVE_VIEW_HELP: &str = "\
The live view:
  dca takes a reading each interval, and draws the rows again. The first two
  readings are 250ms apart. The rates and the trend cover the last 5 seconds,
  or one interval that is longer. Press q, Esc, or Ctrl-C to stop.

  Header         The state: clear, draining, held, or stalled. When writers
                 wait, a red text says so. If the disks write, it also gives
                 the time until writes resume. At the right edge, the local
                 time.
  Dirty          The dirty pages: the data that waits for a write.
  Writeback      The pages that the kernel writes to a disk now.
  Time to drain  The time that the disks need to write both, if no program
                 writes more data. It is none in the states held and stalled.
                 The trend gives the time from the decrease of the backlog.
  <NAME> reads   The read requests in flight at the device <NAME>.
  <NAME> writes  The write requests in flight at the device <NAME>.
  Footer         The write rate, the read rate, the background limit and the
                 hard limit, the level above which writers wait, and the
                 window.

  Each row gives the value of now, and then its history. The newest column is
  at the right edge. A column shows the largest value of its readings.

  ▁ to ▇         The level, from 0 to the largest value of the row.
  Red            In the row Dirty: writers waited.
  ╳              In the row Time to drain: the backlog was above the
                 background limit, but the disks did not write.
  Empty          The column has no reading.

  If a reading fails, its error is above the rows, and the last values stay.";

/// Tells how much data waits in the RAM of this Linux host for its disks, and how
/// long the disks need to write it.
///
/// The kernel keeps written data in RAM as dirty pages when programs write faster
/// than a disk. On a terminal, dca shows a live view. With `--one-shot`, with
/// `--format json`, or when standard output is not a terminal, dca takes two
/// readings, prints one report, and stops.
#[derive(Debug, Parser)]
#[command(name = "dca", version = version_string!(), after_long_help = LIVE_VIEW_HELP)]
struct Cli {
    /// Print one report and stop, also when standard output is a terminal.
    #[arg(long)]
    one_shot: bool,

    /// The time between two readings, for example `500ms` or `1s`. The minimum is
    /// 250ms.
    #[arg(
        long,
        value_name = "DURATION",
        default_value = "1s",
        value_parser = |text: &str| {
            durations::parse(text)
                .map_err(|error| error.to_string())
                .and_then(at_least_the_minimum)
        }
    )]
    interval: Duration,

    /// The length of the history of the live view, for example `15m` or `2h`. The
    /// default is 15m. The minimum is 10 intervals.
    #[arg(long, value_name = "DURATION", value_parser = durations::parse)]
    window: Option<Duration>,

    /// The names of the devices. The default is each physical disk.
    #[arg(long = "device", value_name = "NAME", help = device_help())]
    devices: Vec<String>,

    /// The form of the report. `json` gives the report on a terminal too.
    #[arg(long, value_enum, default_value_t = Format::Human)]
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

/// The reason why `dca` gives no report and no live view.
#[derive(Debug, Error)]
enum Failure {
    /// This host is not a Linux host.
    #[error("dca needs Linux: it reads /proc and {}.", blockdev::PATH)]
    NotLinux,
    /// A file of the kernel gives no reading.
    #[error("dca: {0}")]
    Reader(#[from] reader::Error),
    /// The terminal does not take the live view.
    #[error(
        "dca: cannot show the live view on the terminal: {0}\n\nTo get one report with no live \
         view, run `dca --one-shot`."
    )]
    Terminal(io::Error),
    /// The live view cannot read the keys of the terminal.
    #[error("dca: {0}")]
    Keys(io::Error),
    /// The report does not become JSON.
    #[error(
        "dca: cannot write the report as JSON: {0}\n\nThis failure is a bug in dca. No fix is \
         recommended, because the cause needs a debug session.\nReport the bug with this message \
         and the output of `dca --version`."
    )]
    Json(#[from] serde_json::Error),
}

/// The help of `--device`.
fn device_help() -> String {
    format!(
        "A device of `{}` to read, for example `nvme0n1`. Give the flag again for each more \
         device. The default is each physical disk",
        blockdev::PATH
    )
}

/// Refuses an interval below [`MIN_INTERVAL`].
fn at_least_the_minimum(interval: Duration) -> Result<Duration, String> {
    if interval < MIN_INTERVAL {
        let minimum = durations::write(MIN_INTERVAL);
        return Err(format!(
            "the interval {} is below the minimum of {minimum}, and a shorter interval gives a \
             rate with too much noise: give {minimum} or more",
            durations::write(interval)
        ));
    }
    Ok(interval)
}

/// Tells if the run of `cli` prints one report or shows the live view.
///
/// JSON is for a program, thus it is always one report.
fn mode_of(cli: &Cli, stdout_is_tty: bool) -> Mode {
    liveframe::decide_mode(cli.one_shot || cli.format == Format::Json, stdout_is_tty)
}

/// The length of the history of a run of `cli` in the mode `mode`.
///
/// A window that the person gave must hold [`MIN_INTERVALS_PER_WINDOW`] intervals in
/// each mode. The default window must hold them only for the live view, because the
/// report has no history. Thus `dca --interval 2m --one-shot` needs no `--window`.
///
/// # Errors
///
/// Returns the text of the usage error for a window that is too short.
fn window_of(cli: &Cli, mode: Mode) -> Result<Duration, String> {
    let window = cli.window.unwrap_or(DEFAULT_WINDOW);
    let least = cli.interval.saturating_mul(MIN_INTERVALS_PER_WINDOW);
    let has_effect = cli.window.is_some() || mode == Mode::Live;
    if has_effect && window < least {
        return Err(format!(
            "the window {} is shorter than {MIN_INTERVALS_PER_WINDOW} intervals of {}: give \
             `--window {}` or more, or a shorter `--interval`",
            durations::write(window),
            durations::write(cli.interval),
            durations::write(least)
        ));
    }
    Ok(window)
}

/// The bytes of one page of this host, or `None` when this host is not a Linux host.
#[cfg(target_os = "linux")]
fn page_size() -> Option<u64> {
    Some(procfs::page_size())
}

/// The bytes of one page of this host, or `None` when this host is not a Linux host.
#[cfg(not(target_os = "linux"))]
fn page_size() -> Option<u64> {
    None
}

/// The reader of the devices that `cli` picks, below `root`.
///
/// `page_size` is `None` on a host that is not a Linux host.
fn open(cli: &Cli, root: &Path, page_size: Option<u64>) -> Result<Reader, Failure> {
    let page_size = page_size.ok_or(Failure::NotLinux)?;
    Ok(Reader::open(root, page_size, &cli.devices)?)
}

/// The report that `cli` asks for, from two readings of `reader`. `clock` gives the
/// time of each reading, and `wait` waits between the two.
fn report(
    cli: &Cli,
    reader: &Reader,
    clock: impl FnMut() -> Instant,
    wait: impl FnOnce(),
) -> Result<String, Failure> {
    let (earlier, later) = reader.read_twice(clock, wait)?;
    let estimate = Estimate::between_timed(&earlier, &later);
    Ok(match cli.format {
        Format::Human => report::text(&estimate),
        Format::Json => report::json(&estimate)?,
    })
}

/// Writes `text` and a line end to standard error.
///
/// A terminal that is gone takes no text, and `eprintln!` panics then. Thus the
/// function drops that fault, and the exit status of the run stays.
fn print_error(text: impl Display) {
    let _ = writeln!(io::stderr(), "{text}");
}

/// Writes the report to standard output.
///
/// A reader that closed the pipe, for example `dca | head -1`, took what it wanted,
/// thus a closed pipe is a success. `print!` panics on it.
fn write_output(report: &str) -> ExitCode {
    let mut stdout = io::stdout().lock();
    match stdout
        .write_all(report.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => {
            print_error(format_args!(
                "dca: cannot write the report to standard output: {error}\n\nMake sure that the \
                 target of the output takes more data, for example that its disk is not full."
            ));
            ExitCode::FAILURE
        }
        Ok(()) | Err(_) => ExitCode::SUCCESS,
    }
}

/// Does the work that `cli` asks for.
fn run(cli: &Cli) -> Result<ExitCode, Failure> {
    let mode = mode_of(cli, io::stdout().is_terminal());
    let window = window_of(cli, mode).unwrap_or_else(|error| usage_error(error));
    let reader = open(cli, Path::new(ROOT), page_size())?;
    match mode {
        Mode::Live => live::show(&reader, cli.interval, window).map(|()| ExitCode::SUCCESS),
        Mode::OneShot => {
            let wait = || thread::sleep(cli.interval);
            report(cli, &reader, Instant::now, wait).map(|report| write_output(&report))
        }
    }
}

/// Prints `error` and the usage, and ends the process with the exit status 2.
fn usage_error(error: impl Display) -> ! {
    Cli::command()
        .error(ErrorKind::ValueValidation, error)
        .exit()
}

fn main() -> ExitCode {
    match run(&Cli::parse()) {
        Ok(status) => status,
        // The name comes from the command line.
        Err(Failure::Reader(error @ reader::Error::UnknownDevice { .. })) => usage_error(error),
        Err(failure) => {
            print_error(failure);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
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
    fn the_help_describes_each_row_and_each_glyph_of_the_live_view() {
        let help = testcolor::strip_ansi(&Cli::command().render_long_help().to_string());
        let (_, view) = help
            .split_once("The live view:\n")
            .unwrap_or_else(|| panic!("no live view in {help}"));
        let [lowest, .., highest] = sparkline::GLYPHS;
        for name in [
            "Header",
            frame::DIRTY,
            frame::WRITEBACK,
            frame::TIME_TO_DRAIN,
            "<NAME> reads",
            "<NAME> writes",
            "Footer",
            &format!("{lowest} to {highest}"),
            "Red",
            &frame::STALLED.to_string(),
            "Empty",
        ] {
            let has_entry = view
                .lines()
                .any(|line| line.trim_start().starts_with(&format!("{name}  ")));
            assert!(has_entry, "no entry for {name} in {view}");
        }
        assert!(view.contains("q, Esc, or Ctrl-C"), "{view}");
        let widest = view.lines().map(|line| line.chars().count()).max();
        assert!(widest <= Some(80), "{view}");
    }

    /// The states in which no time applies come from the code, and not from the help.
    #[test]
    fn the_help_names_only_the_states_with_no_time_to_drain() {
        let (_, rest) = LIVE_VIEW_HELP
            .split_once(frame::TIME_TO_DRAIN)
            .expect("the entry of the row");
        let (entry, _) = rest.split_once("<NAME>").expect("the next entry");
        for state in [
            State::Clear,
            State::Draining(Duration::ZERO),
            State::Held,
            State::Stalled,
        ] {
            let name = report::state_name(state);
            assert_eq!(
                entry.contains(name),
                report::drain_time(state).is_none(),
                "{name}: {entry}"
            );
        }
    }

    #[test]
    fn the_defaults_are_one_second_and_the_text_for_a_person() {
        let cli = cli(&[]).expect("a command line");
        assert_eq!(cli.interval, Duration::from_secs(1));
        assert_eq!(cli.format, Format::Human);
        assert_eq!(cli.window, None);
        assert!(!cli.one_shot);
        assert!(cli.devices.is_empty());
    }

    #[test]
    fn each_flag_has_a_value() {
        let cli = cli(&[
            "--one-shot",
            "--interval",
            "500ms",
            "--window",
            "2h",
            "--device",
            "sda",
            "--device",
            "nvme0n1",
            "--format",
            "json",
        ])
        .expect("a command line");
        assert!(cli.one_shot);
        assert_eq!(cli.interval, Duration::from_millis(500));
        assert_eq!(cli.window, Some(Duration::from_hours(2)));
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
    fn only_a_terminal_with_no_other_flag_gets_the_live_view() {
        for (arguments, stdout_is_tty, mode) in [
            (&[][..], true, Mode::Live),
            (&["--format", "human"], true, Mode::Live),
            (&["--one-shot"], true, Mode::OneShot),
            (&["--format", "json"], true, Mode::OneShot),
            (&[], false, Mode::OneShot),
            (&["--one-shot", "--format", "json"], false, Mode::OneShot),
        ] {
            let cli = cli(arguments).expect("a command line");
            assert_eq!(
                mode_of(&cli, stdout_is_tty),
                mode,
                "{arguments:?} with a terminal: {stdout_is_tty}"
            );
        }
    }

    /// The window of `arguments` in the mode `mode`.
    fn window(arguments: &[&str], mode: Mode) -> Result<Duration, String> {
        window_of(&cli(arguments).expect("a command line"), mode)
    }

    #[test]
    fn the_window_is_15_minutes_or_the_window_of_the_command_line() {
        for mode in [Mode::Live, Mode::OneShot] {
            assert_eq!(window(&[], mode), Ok(Duration::from_mins(15)));
            assert_eq!(
                window(&["--window", "10s"], mode),
                Ok(Duration::from_secs(10))
            );
        }
    }

    #[test]
    fn a_window_shorter_than_10_intervals_is_an_error() {
        for mode in [Mode::Live, Mode::OneShot] {
            assert_eq!(
                window(&["--window", "19s", "--interval", "2s"], mode),
                Err(
                    "the window 19s is shorter than 10 intervals of 2s: give `--window 20s` or \
                     more, or a shorter `--interval`"
                        .to_owned()
                )
            );
        }
    }

    /// The report has no history. Thus a long interval needs no `--window` there.
    #[test]
    fn the_default_window_is_too_short_only_for_the_live_view() {
        let interval = ["--interval", "2m"];
        assert_eq!(
            window(&interval, Mode::OneShot),
            Ok(Duration::from_mins(15))
        );
        let error = window(&interval, Mode::Live).expect_err("a window that is too short");
        assert!(
            error.starts_with(
                "the window 15m is shorter than 10 intervals of 2m: give `--window 20m`"
            ),
            "{error}"
        );
    }

    #[test]
    fn the_longest_interval_and_the_longest_window_cause_no_panic() {
        let longest = format!("{}s", u64::MAX);
        let arguments = ["--interval", &longest, "--window", &longest];
        let most = Duration::from_secs(u64::MAX);
        assert_eq!(window(&["--window", &longest], Mode::Live), Ok(most));
        assert!(window(&arguments, Mode::Live).is_err());
    }

    #[test]
    fn a_window_that_is_not_a_duration_is_a_usage_error() {
        let error = usage_error(&["--window", "15"]);
        assert!(error.contains("`15` has no unit"), "{error}");
    }

    #[test]
    fn a_host_that_is_not_a_linux_host_gets_one_line() {
        // The root does not exist, thus a read of a file gives a different error.
        let root = Path::new("/this/root/does/not/exist");
        let failure = open(&cli(&[]).expect("a command line"), root, None).expect_err("a failure");
        assert_eq!(
            failure.to_string(),
            format!("dca needs Linux: it reads /proc and {}.", blockdev::PATH)
        );
    }

    #[test]
    fn a_failure_of_the_reader_names_the_program() {
        let fixture = Fixture::new();
        let failure = open(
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
        let (earlier, later) = reader
            .read_twice(
                || times.next().expect("two looks at the clock"),
                || {
                    fixture.memory(600, 0);
                    fixture.device("sda", 300, 9000);
                },
            )
            .expect("two readings");
        let estimate = Estimate::between_timed(&earlier, &later);
        assert_eq!(estimate.write_rate, 8000 * 512 / 4);
        assert_eq!(estimate.read_rate, 200 * 512 / 4);
        assert_eq!(estimate.state, State::Draining(Duration::from_millis(600)));
        assert_eq!(estimate.trend, Trend::Falling(Duration::from_secs(6)));
    }

    /// The whole report, on each platform, with a tree in place of the root.
    #[test]
    fn the_report_has_the_format_of_the_command_line() {
        let fixture = Fixture::new();
        fixture.disk("sda", 100, 1000);
        fixture.device("dm-0", 100, 1000);
        let report = |arguments: &[&str]| {
            let cli = cli(arguments).expect("a command line");
            let reader = open(&cli, fixture.root(), Some(PAGE_SIZE)).expect("a reader");
            report(&cli, &reader, Instant::now, || ()).expect("a report")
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

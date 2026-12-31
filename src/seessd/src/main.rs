//! `seessd` ("see SSD"): the SMART values, the write rate, and the requests in flight of 1
//! to 3 NVMe disks of a Linux host, and the data that waits in RAM for its disks.
//!
//! On a terminal, `seessd` shows a [`live`] view, which takes a reading each interval. In
//! each other place, it takes two readings, prints one [`mod@frame`], and stops. It starts no
//! child process.
//!
//! Each module but `admin` compiles on each platform. That module holds the one `ioctl`,
//! and [`run`] stops `seessd` on a host that is not a Linux host.

#![deny(unsafe_code)]
// A terminal that is gone takes no text, and the print macros panic then. Each
// message goes through a function that drops that fault.
#![deny(clippy::print_stdout, clippy::print_stderr)]
// A value from outside the program must not cause a panic.
#![deny(clippy::indexing_slicing)]

#[cfg(target_os = "linux")]
mod admin;
mod disks;
#[cfg(test)]
mod fixture;
mod frame;
mod history;
mod live;
mod poll;
mod smart;
mod units;
mod workers;

use std::fmt::Display;
use std::fs::File;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use buildinfo::version_string;
use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use liveframe::Mode;
use thiserror::Error;

use crate::disks::Controller;
use crate::frame::{frame, Form, Size, Style};
use crate::history::History;
use crate::poll::{Reader, Reading};
use crate::smart::Health;
use crate::units::Units;
use crate::workers::{Workers, PATIENCE};

/// The root directory of a host.
const ROOT: &str = "/";

/// The shortest time between two readings. A shorter time gives a rate with too
/// much noise.
const MIN_INTERVAL: Duration = Duration::from_millis(250);

// A reading that waits longer than the interval delays the charts and the keys.
const _: () = assert!(
    PATIENCE.as_millis() < MIN_INTERVAL.as_millis(),
    "PATIENCE must be shorter than MIN_INTERVAL"
);

/// The length of the history when the command line gives none.
const DEFAULT_WINDOW: Duration = Duration::from_mins(15);

/// The smallest count of intervals in a window. A shorter history has too few
/// readings to show a change.
const MIN_INTERVALS_PER_WINDOW: u32 = 10;

/// The part of the long help about the blocks of a frame.
const BLOCK_HELP: &str = "\
The block of the host is above the disks:
  host              The data in RAM that waits for all of the disks of the host.
  Dirty             The dirty pages: the data that waits for a write.
  Writeback         The pages that the kernel writes to a disk now.
  n/a               The host does not give this value, here or below.

The block of each disk:
  Title             The disk, its model, its temperature, the spare blocks that
                    stay and the threshold below which the disk reports a fault,
                    and the part of the rated life that the disk used, which can
                    be above 100 %.
  read              The bytes that the host read in the life of the disk.
  written           The bytes that the host wrote in the life of the disk.
  write             The write rate: its history and its value of now. One frame
                    has no history, and it gives the bytes between its two
                    readings.
  read              The same for the reads.
  written 1m        The bytes that the host wrote in the last 1m, 5m, 15m, and
                    1h. ≥ marks a time that is longer than the run: the bytes
                    are then those since the start of seessd. The last field of
                    the row is the time since the start of seessd, with the
                    bytes of that time. One frame has no such row.
  read 1m           The same for the reads.
  writes in flight  The write requests that the disk did not complete.
  reads in flight   The same for the reads.

  The newest column of a history is at the right edge. A column shows the
  largest value of its readings, from 0 to the largest value of the row. The two
  rates of a disk have one scale. An empty column has no value.

  The history has the length of --window. The screen does not name this length.

  A low terminal first hides the requests in flight, then the bytes of the last
  1m, 5m, 15m, and 1h together with those since the start, and then whole
  disks.

  The SMART values need root. Without root, the other values continue, and the
  block gives the command for root. If a reading of the counters or of the SMART
  values of a disk fails, its error and a command are above the disks. The last
  SMART values and rates stay, and so do the bytes of the last 1m, 5m, 15m, and
  1h, and since the start. Until a disk gives its first SMART values, their
  error is in its block.

  Press q, Esc, or Ctrl-C to stop.";

/// Shows the SMART values, the write rate, and the requests in flight of 1 to 3 NVMe
/// disks, and the write backlog of this Linux host.
///
/// The write backlog is the data that waits in RAM for the disks of the host. On a
/// terminal, seessd shows a live view with a history of the rates, of the requests in
/// flight, and of the backlog, and with the bytes of the last 1m, 5m, 15m, and 1h, and
/// since the start. With `--one-shot`, or when standard output is not a terminal, seessd
/// takes two readings, prints one frame with no history, and stops.
#[derive(Debug, Parser)]
#[command(name = "seessd", version = version_string!(), after_long_help = BLOCK_HELP)]
struct Cli {
    /// The disks, 3 at most, for example `nvme0`, `/dev/nvme0`, or `nvme0n1`. The
    /// default is each NVMe disk.
    #[arg(value_name = "DISK")]
    disks: Vec<String>,

    /// Print one frame and stop, also when standard output is a terminal.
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

    /// The length of the history in the charts of the live view, for example `15m` or
    /// `2h`. The default is 15m. The minimum is 10 intervals. The bytes of the last 1m, 5m,
    /// 15m, and 1h, and since the start, do not depend on it.
    #[arg(long, value_name = "DURATION", value_parser = durations::parse)]
    window: Option<Duration>,

    /// The units of the scaled values.
    #[arg(long, value_enum, default_value_t = Units::Iec)]
    units: Units,
}

/// The reason why `seessd` shows nothing.
#[derive(Debug, Error)]
enum Failure {
    /// This host is not a Linux host.
    #[error(
        "seessd needs Linux: it reads {} and asks the NVMe driver of Linux.",
        blockdev::PATH
    )]
    NotLinux,
    /// The host gives no reading.
    #[error("seessd: {0}")]
    Reader(#[from] poll::Error),
    /// The terminal does not take the live view.
    #[error(
        "seessd: cannot show the live view on the terminal: {0}\n\nTo get one frame with no live \
         view, run `seessd --one-shot`."
    )]
    Terminal(io::Error),
    /// The live view cannot read the keys of the terminal.
    #[error("seessd: {0}")]
    Keys(io::Error),
    /// A thread that reads the SMART values does not start.
    #[error(
        "seessd: cannot start the thread that reads the SMART values: {0}\n\nTo get one frame, \
         run `seessd --one-shot`, which needs no such thread."
    )]
    Thread(io::Error),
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

/// The length of the history of a run of `cli` in the mode `mode`.
///
/// A window that the person gave must hold [`MIN_INTERVALS_PER_WINDOW`] intervals in
/// each mode. The default window must hold them only for the live view, because one
/// frame has no history. Thus `seessd --interval 2m --one-shot` needs no `--window`.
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

/// The history from two readings of `reader`. Its charts have the length `window`. `clock`
/// gives the time of each reading, `wait` waits between the two, and `health` gives the
/// SMART values.
fn first_history(
    reader: &Reader,
    window: Duration,
    mut clock: impl FnMut() -> Instant,
    wait: impl FnOnce(),
    health: impl FnMut(Controller) -> Result<Health, smart::Fault>,
) -> Result<History, Failure> {
    let earlier = reader.counters(&mut clock).map_err(poll::Error::from)?;
    wait();
    let later = reader.poll(clock, health);
    History::new(window, reader.disks(), earlier, later)
        .map_err(|error| Failure::Reader(error.into()))
}

/// The readings of the live view of `reader`: the first history, and the function that
/// takes each next reading.
///
/// `read` gives the SMART values of a disk on a thread of that disk, because a disk that
/// hangs must not stop the keys and the other disks. Each reading waits `patience` at most
/// for all of these threads together. `wait` gets the time between the first two readings.
///
/// # Errors
///
/// Returns [`Failure::Thread`] for a thread that does not start, and the errors of
/// [`first_history`].
fn live_readings<'a>(
    reader: &'a Reader,
    window: Duration,
    patience: Duration,
    wait: impl FnOnce(Duration),
    read: impl Fn(Controller) -> Result<Health, smart::Fault> + Clone + Send + 'static,
) -> Result<(History, impl FnMut() -> Reading + 'a), Failure> {
    let disks = reader.disks().iter().map(|disk| disk.controller);
    let mut workers = Workers::start(disks, read).map_err(Failure::Thread)?;
    let history = first_history(
        reader,
        window,
        Instant::now,
        || wait(MIN_INTERVAL),
        workers.ask(Instant::now, patience),
    )?;
    let poll = move || reader.poll(Instant::now, workers.ask(Instant::now, patience));
    Ok((history, poll))
}

/// The SMART values of `controller` of this host.
fn health(controller: Controller) -> Result<Health, smart::Fault> {
    let device = controller.device_file(Path::new(ROOT));
    smart::read(
        &device,
        |device| File::open(device),
        |device| smart_log_page(device).map(Vec::from),
    )
}

#[cfg(target_os = "linux")]
use admin::smart_log_page;

/// [`run`] stops before this call on a host that is not a Linux host.
#[cfg(not(target_os = "linux"))]
fn smart_log_page(_: &File) -> io::Result<[u8; smart::LOG_PAGE_LEN]> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Writes `text` and a line end to standard error.
///
/// A terminal that is gone takes no text, and `eprintln!` panics then. Thus the
/// function drops that fault, and the exit status of the run stays.
fn print_error(text: impl Display) {
    let _ = writeln!(io::stderr(), "{text}");
}

/// Writes `frame` and a line end to `out`, which is standard output.
///
/// A reader that closed the pipe, for example `seessd | head -1`, took what it wanted,
/// thus a closed pipe is a success. `println!` panics on it.
fn write_output(mut out: impl Write, frame: &str) -> ExitCode {
    match writeln!(out, "{frame}").and_then(|()| out.flush()) {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => {
            print_error(format_args!(
                "seessd: cannot write the frame to standard output: {error}\n\nMake sure that the \
                 target of the output takes more data, for example that its disk is not full."
            ));
            ExitCode::FAILURE
        }
        Ok(()) | Err(_) => ExitCode::SUCCESS,
    }
}

/// Does the work that `cli` asks for.
fn run(cli: &Cli) -> Result<ExitCode, Failure> {
    let mode = liveframe::decide_mode(cli.one_shot, io::stdout().is_terminal());
    let window = window_of(cli, mode).unwrap_or_else(|error| usage_error(error));
    if !cfg!(target_os = "linux") {
        return Err(Failure::NotLinux);
    }
    let reader = Reader::open(Path::new(ROOT), &cli.disks)?;
    let units = cli.units;
    match mode {
        Mode::Live => {
            let style = Style {
                units,
                form: Form::Live,
            };
            let (history, poll) = live_readings(&reader, window, PATIENCE, thread::sleep, health)?;
            live::show(history, cli.interval, style, poll).map(|()| ExitCode::SUCCESS)
        }
        Mode::OneShot => {
            // One frame has no keys and no chart, thus it waits for each disk.
            let wait = || thread::sleep(cli.interval);
            let history = first_history(&reader, window, Instant::now, wait, health)?;
            let width = termsize::stdout_columns().map_or(usize::MAX, usize::from);
            let frame = one_frame(&history, cli.interval, units, width);
            Ok(write_output(io::stdout().lock(), &frame))
        }
    }
}

/// The frame of `history` that stays: with no sparkline, and with each disk.
///
/// `width` is the width of the terminal. In a pipe, no line is too long.
fn one_frame(history: &History, interval: Duration, units: Units, width: usize) -> String {
    let style = Style {
        units,
        form: Form::Once { interval },
    };
    let size = Size {
        width,
        height: usize::MAX,
    };
    frame(history, Instant::now(), style, size)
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
        // The names come from the command line.
        Err(Failure::Reader(poll::Error::Pick(error))) => usage_error(error),
        Err(failure) => {
            print_error(failure);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex, PoisonError};

    use blockdev::testing::Tree;

    use super::*;
    use crate::fixture;

    /// The command line `arguments` after the name of the program.
    fn cli(arguments: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from([&["seessd"], arguments].concat())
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
    fn the_help_fits_in_80_columns_and_names_the_quit_keys() {
        let help = testcolor::strip_ansi(&Cli::command().render_long_help().to_string());
        assert!(help.contains(BLOCK_HELP), "{help}");
        assert!(BLOCK_HELP.contains("q, Esc, or Ctrl-C"));
        let widest = BLOCK_HELP.lines().map(|line| line.chars().count()).max();
        assert!(widest <= Some(80), "{widest:?}");
    }

    /// `-h` gives only the first paragraph of the description, thus that paragraph names
    /// each kind of value.
    #[test]
    fn the_short_help_names_each_kind_of_value() {
        let help = testcolor::strip_ansi(&Cli::command().render_help().to_string());
        let (description, _) = help.split_once("\n\n").expect("a description");
        for value in [
            "SMART values",
            "write rate",
            "requests in flight",
            "backlog",
        ] {
            assert!(
                description.contains(value),
                "no {value:?} in {description:?}"
            );
        }
    }

    /// The labels come from a frame of a host that gives no backlog, and not from the help.
    #[test]
    fn the_help_describes_each_row_of_a_frame() {
        let tree = tree_with(&["nvme0"]);
        tree.remove(meminfo::PATH.trim_start_matches('/'));
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        let values = |_| Ok(fixture::health(41, 7, 1, 2));
        let history = first_history(&reader, Duration::MAX, Instant::now, || (), values);
        let history = history.expect("a history");
        let frame = one_frame(&history, Duration::from_secs(1), Units::Iec, usize::MAX);
        let mut labels = vec!["host", "n/a"];
        for line in frame.lines().filter(|line| !line.starts_with("nvme0 ")) {
            let row = line.strip_prefix("host").unwrap_or(line).trim_start();
            labels.extend(row.split("  ").next().filter(|label| !label.is_empty()));
        }
        assert_eq!(labels.len(), 2 + 2 + 6, "{labels:?}");
        for label in labels {
            let has_entry = BLOCK_HELP
                .lines()
                .any(|line| line.trim_start().starts_with(&format!("{label}  ")));
            assert!(has_entry, "no entry for {label:?} in {BLOCK_HELP}");
        }
    }

    /// The rows of the spans have the labels of the two totals, thus an entry for a total
    /// does not describe them. The help also says that `--window` does not change them.
    #[test]
    fn the_help_describes_the_spans_and_the_length_of_the_charts() {
        let names = history::SPANS.map(durations::write);
        let [first, ..] = &names;
        for label in ["written", "read"] {
            let entry = format!("  {label} {first} ");
            let has_entry = BLOCK_HELP.lines().any(|line| line.starts_with(&entry));
            assert!(has_entry, "no entry {entry:?} in {BLOCK_HELP}");
        }
        assert!(BLOCK_HELP.contains('≥'), "{BLOCK_HELP}");

        let command = Cli::command();
        let window = command
            .get_arguments()
            .find(|flag| flag.get_id() == "window");
        let window = window.and_then(clap::Arg::get_help).expect("a help text");
        let spans = list_of_spans();
        for text in [BLOCK_HELP, &window.to_string()] {
            let text = on_one_line(text);
            assert!(text.contains(&spans), "no {spans:?} in {text}");
        }
    }

    /// The field of the run is in the rows of the spans, and it has no label of its own. Its
    /// name is a time, thus the entry of these rows describes it.
    #[test]
    fn the_help_describes_the_time_and_the_bytes_of_the_run() {
        let help = on_one_line(BLOCK_HELP);
        let spans = list_of_spans();
        for text in [
            "The last field of the row is the time since the start of seessd, with the bytes of \
             that time.",
            &format!(
                "then the bytes of the last {spans} together with those since the start, and then \
                 whole disks."
            ),
        ] {
            assert!(help.contains(text), "no {text:?} in {help}");
        }

        let command = Cli::command();
        let window = command
            .get_arguments()
            .find(|flag| flag.get_id() == "window");
        let window = window.and_then(clap::Arg::get_help).expect("a help text");
        let window = on_one_line(&window.to_string());
        let text =
            format!("The bytes of the last {spans}, and since the start, do not depend on it");
        assert!(window.contains(&text), "no {text:?} in {window}");
    }

    /// The names of the spans, as a sentence of the help gives them.
    fn list_of_spans() -> String {
        let [first, second, third, last] = history::SPANS.map(durations::write);
        format!("{first}, {second}, {third}, and {last}")
    }

    /// The text `text` with one space between two words.
    fn on_one_line(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The requests in flight have no error above the disks, and they keep no old value. A
    /// disk that never gave SMART values has their error in the place of the values.
    #[test]
    fn the_help_tells_which_readings_give_an_error_and_which_values_stay() {
        let help = on_one_line(BLOCK_HELP);
        let spans = list_of_spans();
        for text in [
            "If a reading of the counters or of the SMART values of a disk fails, its error",
            &format!(
                "The last SMART values and rates stay, and so do the bytes of the last {spans}, \
                 and since the start."
            ),
            "Until a disk gives its first SMART values, their error is in its block.",
        ] {
            assert!(help.contains(text), "no {text:?} in {help}");
        }
    }

    #[test]
    fn the_defaults_are_each_disk_and_one_second_and_the_iec_units() {
        let cli = cli(&[]).expect("a command line");
        assert!(cli.disks.is_empty());
        assert_eq!(cli.interval, Duration::from_secs(1));
        assert_eq!(cli.window, None);
        assert_eq!(cli.units, Units::Iec);
        assert!(!cli.one_shot);
    }

    #[test]
    fn each_argument_has_a_value() {
        let cli = cli(&[
            "nvme1",
            "--one-shot",
            "--interval",
            "500ms",
            "--window",
            "2h",
            "--units",
            "si",
            "/dev/nvme0",
        ])
        .expect("a command line");
        assert_eq!(cli.disks, ["nvme1", "/dev/nvme0"]);
        assert_eq!(cli.interval, Duration::from_millis(500));
        assert_eq!(cli.window, Some(Duration::from_hours(2)));
        assert_eq!(cli.units, Units::Si);
        assert!(cli.one_shot);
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
    fn a_time_that_is_not_a_duration_is_a_usage_error() {
        for flag in ["--interval", "--window"] {
            let error = usage_error(&[flag, "15"]);
            assert!(error.contains("`15` has no unit"), "{error}");
        }
    }

    /// The window of `arguments` in the mode `mode`.
    fn window(arguments: &[&str], mode: Mode) -> Result<Duration, String> {
        window_of(&cli(arguments).expect("a command line"), mode)
    }

    #[test]
    fn the_window_is_15_minutes_or_the_window_of_the_command_line() {
        assert_eq!(window(&[], Mode::Live), Ok(Duration::from_mins(15)));
        assert_eq!(
            window(&["--window", "10s"], Mode::Live),
            Ok(Duration::from_secs(10))
        );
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

    /// One frame has no history. Thus a long interval needs no `--window` there.
    #[test]
    fn the_default_window_is_too_short_only_for_the_live_view() {
        let interval = ["--interval", "2m"];
        assert_eq!(window(&interval, Mode::OneShot), Ok(DEFAULT_WINDOW));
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

    /// The tree of a host with a backlog and the disks `names`, whose counters are 0.
    fn tree_with(names: &[&str]) -> Tree {
        let tree = Tree::new();
        let memory = "Dirty: 1153434 kB\nWriteback: 10240 kB\n";
        tree.write(meminfo::PATH.trim_start_matches('/'), memory);
        for name in names {
            tree.write(&format!("sys/class/nvme/{name}/model"), "A model\n");
            tree.disk(&format!("{name}n1"), 0, 0);
        }
        tree
    }

    /// The history of one frame of a host with the disks `nvme0` and `nvme1`, which the
    /// command line names in the reverse order. Between the two readings, `wait` passes
    /// on the clock of the test, and `nvme1` reads and writes the sectors `read` and
    /// `written`. The interval is the default of 1 s.
    fn history_of_one_frame(wait: Duration, read: u64, written: u64) -> History {
        let tree = tree_with(&["nvme0", "nvme1"]);
        let reader =
            Reader::open(tree.root(), &["nvme1".to_owned(), "nvme0".to_owned()]).expect("a reader");
        let start = Instant::now();
        let second = start + wait;
        let mut times = [start, start, second, second, second].into_iter();
        first_history(
            &reader,
            window(&[], Mode::OneShot).expect("a window"),
            || {
                times
                    .next()
                    .expect("a look at the clock that the test expects")
            },
            || tree.device("nvme1n1", read, written),
            |controller| match controller.to_string().as_str() {
                "nvme1" => Ok(fixture::health(41, 7, 1000, 2_000_000)),
                _ => Err(smart::Fault::NeedsRoot),
            },
        )
        .expect("a history")
    }

    /// The whole one-shot frame of a fixture. The wait takes 2 s of the clock of the
    /// test, but the interval is 1 s. Thus the rate comes from the measured time, the
    /// bytes are all those between the two readings, and the text names the measured
    /// time. The test gives the width, thus the terminal of the test run has no effect.
    #[test]
    fn one_frame_has_the_true_rates_and_the_bytes_between_its_two_readings() {
        let history = history_of_one_frame(Duration::from_secs(2), 2048, 1024 * 1024);
        let frame = one_frame(&history, Duration::from_secs(1), Units::Iec, usize::MAX);
        assert_eq!(
            frame.lines().collect::<Vec<_>>(),
            [
                "host   Dirty        1.10 GiB",
                "       Writeback   10.00 MiB",
                "",
                "nvme1  A model   41 °C   spare 100 % (threshold 10 %)   used 7 %",
                "  read           512,000,000 B   488.28 MiB",
                "  written  1,024,000,000,000 B   953.67 GiB",
                "  write   256.0 MiB/s  512.00 MiB in 2s",
                "  read    512.0 KiB/s    1.00 MiB in 2s",
                "  writes in flight  157",
                "  reads in flight     3",
                "",
                "nvme0  A model   SMART data needs root. Run: sudo \"$(command -v seessd)\" nvme1 \
                 nvme0",
                "  write         0 B/s         0 B in 2s",
                "  read          0 B/s         0 B in 2s",
                "  writes in flight  157",
                "  reads in flight     3",
            ]
        );
        let narrow = one_frame(&history, Duration::from_secs(1), Units::Iec, 80);
        let reason = "\n  SMART data needs root. Run: sudo \"$(command -v seessd)\" nvme1 nvme0\n";
        assert!(narrow.contains(reason), "{narrow}");
    }

    /// A sleep always takes longer than the interval. The frame loses no byte then.
    #[test]
    fn a_wait_that_is_a_little_long_loses_no_byte() {
        let wait = Duration::from_secs(1) + Duration::from_micros(100);
        let history = history_of_one_frame(wait, 0, 1);
        let frame = one_frame(&history, Duration::from_secs(1), Units::Iec, usize::MAX);
        let row = frame.lines().find(|line| line.starts_with("  write "));
        assert!(
            row.is_some_and(|row| row.ends_with(" 512 B in 1s")),
            "{frame}"
        );
    }

    /// The interval is longer than each span of the live view and than the default window.
    #[test]
    fn one_frame_with_an_interval_above_1_hour_loses_no_byte() {
        let interval = Duration::from_hours(2);
        let history = history_of_one_frame(interval, 2 * 7200, 2 * 7200 * 1024);
        let frame = one_frame(&history, interval, Units::Iec, usize::MAX);
        let mut rates = frame.lines().skip(6);
        assert_eq!(
            [rates.next(), rates.next()],
            [
                Some("  write     1.0 MiB/s    7.03 GiB in 2h"),
                Some("  read      1.0 KiB/s    7.03 MiB in 2h"),
            ],
            "{frame}"
        );
    }

    /// An empty slice takes no byte.
    #[test]
    fn a_closed_pipe_is_a_success_and_an_output_with_no_space_is_a_failure() {
        let (reader, closed) = io::pipe().expect("a pipe");
        drop(reader);
        assert_eq!(write_output(closed, "a frame"), ExitCode::SUCCESS);
        assert_eq!(write_output(&mut [][..], "a frame"), ExitCode::FAILURE);
    }

    /// Each read waits for the test, as the command of a disk that hangs does. A read on
    /// the thread of the test ends only at its limit, and then it gives a different fault.
    #[test]
    fn the_readings_of_the_live_view_wait_for_no_disk() {
        let tree = tree_with(&["nvme0", "nvme1"]);
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        // One channel for each disk, thus no read waits for the lock of the other one.
        let (_release_first, released_first) = mpsc::channel::<()>();
        let (_release_second, released_second) = mpsc::channel::<()>();
        let released_first = Arc::new(Mutex::new(released_first));
        let released_second = Arc::new(Mutex::new(released_second));
        let read = move |controller: Controller| {
            let released = if controller.to_string() == "nvme0" {
                &released_first
            } else {
                &released_second
            };
            let released = released.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = released.recv_timeout(testwait::EVENT_BOUND);
            Err(smart::Fault::NeedsRoot)
        };
        let mut waits = Vec::new();
        let (history, mut poll) = live_readings(
            &reader,
            DEFAULT_WINDOW,
            PATIENCE,
            |time| {
                waits.push(time);
                tree.device("nvme1n1", 2048, 4096);
            },
            read,
        )
        .expect("the readings");

        for disk in history.disks() {
            let smart = disk.smart();
            assert!(
                matches!(smart, Err(smart::Fault::NoAnswer { late: None })),
                "{smart:?}"
            );
        }
        assert_eq!(
            history
                .disks()
                .iter()
                .map(|disk| disk.since_start().bytes)
                .collect::<Vec<_>>(),
            [fixture::moved(0, 0), fixture::moved(2048 * 512, 4096 * 512)]
        );

        let reading = poll();
        assert_eq!(reading.disks.len(), 2);
        for disk in &reading.disks {
            assert!(disk.counters.is_ok(), "{reading:?}");
            assert!(
                matches!(disk.health, Err(smart::Fault::NoAnswer { late: None })),
                "{reading:?}"
            );
        }
        drop(poll);
        assert_eq!(waits, [MIN_INTERVAL]);
    }

    /// A healthy disk is no disk that hangs: each reading of the live view waits for its
    /// answer. The disk takes a moment for it, thus a reading with no patience gets none.
    /// The moment is no limit: a longer one fails nothing.
    #[test]
    fn the_readings_of_the_live_view_have_the_values_of_a_disk_that_answers() {
        let tree = tree_with(&["nvme0"]);
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        let values = || fixture::health(41, 7, 1, 2);
        let (history, mut poll) = live_readings(
            &reader,
            DEFAULT_WINDOW,
            testwait::EVENT_BOUND,
            |_| (),
            move |_| {
                thread::sleep(Duration::from_millis(20));
                Ok(values())
            },
        )
        .expect("the readings");
        let smart = history.disks().first().map(|disk| disk.smart().ok());
        assert_eq!(smart, Some(Some(&values())));
        let reading = poll();
        let health = reading.disks.first().map(|disk| disk.health.as_ref().ok());
        assert_eq!(health, Some(Some(&values())));
    }

    #[test]
    fn a_first_reading_that_fails_ends_the_run_with_its_error() {
        let tree = tree_with(&["nvme0"]);
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        let failure = first_history(
            &reader,
            Duration::from_secs(1),
            Instant::now,
            || tree.remove(&blockdev::testing::path_of("nvme0n1", "stat")),
            |_| Err(smart::Fault::NeedsRoot),
        )
        .expect_err("no history");
        assert!(
            failure.to_string().starts_with("seessd: cannot read "),
            "{failure}"
        );
    }
}

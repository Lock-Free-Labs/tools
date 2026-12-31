//! One frame, as text.
//!
//! [`frame`] is a pure function: the history, the time, and the size of the terminal
//! come from the caller.
//!
//! ```text
//! host   Dirty        1.10 GiB  (sparkline)
//!        Writeback   10.00 MiB  (sparkline)
//!
//! nvme0  Samsung SSD 990 PRO 4TB   41 °C   spare 100 % (threshold 10 %)   used 7 %
//!   read      95,132,873,178,112 B    86.52 TiB
//!   written  100,606,314,412,544 B    91.50 TiB
//!   write  (sparkline)   312.4 MiB/s
//!   read   (sparkline)     3.1 MiB/s
//!   written  1m    18.24 GiB  5m    88.10 GiB  15m  ≥120.51 GiB  1h  ≥120.51 GiB  6m 52s    120.51 GiB
//!   read     1m   180.00 MiB  5m   901.12 MiB  15m    ≥1.21 GiB  1h    ≥1.21 GiB  6m 52s      1.21 GiB
//!   writes in flight  (sparkline)   76
//!   reads in flight   (sparkline)    0
//! ```
//!
//! The `≥` marks a span that is longer than the run. The last field of these two rows is
//! the time of the run and all of its bytes. In a frame with fewer than 100 columns, that
//! field is on a line below. A [`Form::Once`] has neither a span nor that field, and it
//! gives the bytes between its two readings after each rate.
//!
//! An error is a sentence with the fact, and then `Run:` with one command. It is above
//! the disks, or in the block of its disk when the disk never gave the value.
//!
//! Each sparkline has the same width, and the width does not change with a value.
//! Thus each column covers the same time in each row, and it stays in place from one
//! frame to the next.

use std::time::{Duration, Instant};

use blockdev::Transferred;
use colored::Colorize;
use meminfo::Key;
use sparkline::Scale;
use textfit::{pad_right, truncate_to_budget};
use unicode_width::UnicodeWidthStr;

use crate::disks::Controller;
use crate::history::{DiskHistory, History, Level, Problem};
use crate::poll;
use crate::smart::{DataUnits, Fault, Health, DRIVER_MESSAGES};
use crate::units::{exact, Units};

/// The space before each line of a disk but its title.
const INDENT: &str = "  ";

/// The space between two parts of a title, and before a scaled total.
const GAP: &str = "   ";

/// The title of the block of the host.
const HOST: &str = "host";

/// The columns of the title of the host and the space after it. The labels of the host
/// start in the column of the model of a disk such as `nvme0`.
const HOST_WIDTH: usize = 7;

/// The columns of the longer label of the host.
const HOST_LABEL_WIDTH: usize = Key::Writeback.name().len();

/// The text of a value that the host does not give.
const NOT_AVAILABLE: &str = "n/a";

/// The columns of the longer label of a total.
const TOTAL_LABEL_WIDTH: usize = 7;

/// The columns of a usual scaled total, `105.37 TiB`.
const TOTAL_WIDTH: usize = 10;

/// The columns of the longer label of a rate.
const RATE_LABEL_WIDTH: usize = 5;

/// The columns of the widest rate, `1023.9 MiB/s`, and the space before it.
const RATE_WIDTH: usize = 14;

/// The columns of the widest count of bytes, `1023.99 GiB`, and the space before it.
const BYTES_WIDTH: usize = 12;

/// The columns of the longer label of the requests in flight, `writes in flight`.
const REQUESTS_LABEL_WIDTH: usize = 16;

/// The columns of a usual count of requests in flight, and of [`NOT_AVAILABLE`].
const REQUESTS_WIDTH: usize = 3;

/// The mark of the bytes of a span that is longer than the run.
const AT_LEAST: &str = "≥";

/// The columns of the widest count of bytes of a span, `≥1023.99 GiB`, and the space
/// before it.
const SPAN_WIDTH: usize = BYTES_WIDTH + 1;

/// The columns of the longest text of [`durations::elapsed`], for example `12m 03s`.
const RUN_TIME_WIDTH: usize = 7;

/// One frame names its interval when the measured time differs from the interval by
/// less than 1 part in this count, which is 1 %. A sleep always takes a little longer
/// than the interval, and a text such as `1001ms` helps no person.
const INTERVAL_TOLERANCE_PARTS: u32 = 100;

/// The smallest count of columns of a sparkline. A shorter one shows no shape.
const MIN_SPARKLINE_WIDTH: usize = 8;

/// Why the block of a disk with no block device has no rates.
const NO_BLOCK_DEVICE: &str = "No rates: the disk has no block device.";

/// The glyph of a column with no reading.
const NO_READING: char = ' ';

/// The form of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// The units of the scaled values.
    pub units: Units,
    /// The kind of the frame.
    pub form: Form,
}

/// The kind of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// A frame of the live view. It has a sparkline for each rate, and the bytes of each
    /// span and of the run.
    Live,
    /// One frame that stays. It has no sparkline, because two readings are no history.
    /// Its bytes are those between the two readings.
    Once {
        /// The time that the command line gives between the two readings. The measured
        /// time is longer.
        interval: Duration,
    },
}

/// The size of the area that a frame can use, in cells of the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// The count of the columns.
    pub width: usize,
    /// The count of the rows.
    pub height: usize,
}

/// What each row of a frame needs from the frame.
#[derive(Debug, Clone, Copy)]
struct Layout {
    /// The time of the frame.
    now: Instant,
    /// The form of the frame.
    style: Style,
    /// The count of the columns of the terminal.
    width: usize,
    /// The count of the columns of each sparkline, or `None` for a frame with no
    /// sparkline.
    sparkline: Option<usize>,
}

impl Layout {
    /// The layout of a frame at `now`.
    ///
    /// A frame has no sparkline when it is [`Form::Once`], or when the terminal has no
    /// space for one. The kind of row with the widest labels and numbers gives the width,
    /// thus the sparkline fits in each row.
    fn new(now: Instant, style: Style, width: usize) -> Self {
        let gaps = 2 * INDENT.width();
        let widest = [
            HOST_WIDTH + HOST_LABEL_WIDTH + BYTES_WIDTH + INDENT.width(),
            gaps + RATE_LABEL_WIDTH + RATE_WIDTH,
            gaps + REQUESTS_LABEL_WIDTH + INDENT.width() + REQUESTS_WIDTH,
        ]
        .into_iter()
        .max();
        let sparkline = width
            .checked_sub(widest.unwrap_or_default())
            .filter(|count| style.form == Form::Live && *count >= MIN_SPARKLINE_WIDTH);
        Self {
            now,
            style,
            width,
            sparkline,
        }
    }

    /// The sparkline of `level` after an indent, or no text in a frame with no sparkline.
    ///
    /// The scale goes from 0 to the largest value of this row. A scale from the smallest
    /// value makes a steady level with small changes look like large changes.
    fn chart(self, level: &Level) -> String {
        let Some(count) = self.sparkline else {
            return String::new();
        };
        let values = row_values(&level.peaks(self.now, count), |peak| *peak);
        format!("{INDENT}{}", sparkline(&values, &Scale::from_zero(&values)))
    }
}

/// The lines of one disk.
#[derive(Debug)]
struct Block {
    /// The lines that stay when the terminal is low.
    lines: Vec<String>,
    /// The parts below these lines: the rows of the spans and of the run, and then those of
    /// the requests in flight. A low terminal loses the last part first, and it loses each
    /// part before it loses a disk.
    parts: [Vec<String>; 2],
}

impl Block {
    /// The lines of the disk with the first `count` of its parts.
    fn lines(&self, count: usize) -> Vec<String> {
        let parts = self.parts.iter().take(count).flatten();
        self.lines.iter().chain(parts).cloned().collect()
    }
}

/// The frame of `history` at `now`: the block of the host, and then one block for each
/// disk, in the order of the history.
///
/// No line is wider than the terminal, and the frame is not higher than it. The last
/// line has no newline, because a newline there moves the screen of a full terminal.
/// [`fit`] gives the blocks that a low terminal loses.
pub fn frame(history: &History, now: Instant, style: Style, size: Size) -> String {
    let names: Vec<Controller> = history
        .disks()
        .iter()
        .map(|disk| disk.disk().controller)
        .collect();
    let banner = history
        .disks()
        .iter()
        .flat_map(|disk| {
            let controller = disk.disk().controller;
            disk.errors()
                .into_iter()
                .map(move |problem| (controller, problem))
        })
        .flat_map(|(controller, problem)| banner_lines(controller, problem, &names, size.width))
        .collect();
    let layout = Layout::new(now, style, size.width);
    let disks: Vec<Block> = history
        .disks()
        .iter()
        .map(|disk| block(disk, &names, layout))
        .collect();
    fit(banner, &host(history, layout), &disks, size).join("\n")
}

/// The red lines of the banner for `problem` of the disk `controller`. They break
/// between words, because the end of an error holds its cause. A part that is wider than
/// the terminal loses its end.
///
/// `disks` holds each disk of the frame, for the command that starts `seessd` as root.
fn banner_lines(
    controller: Controller,
    problem: Problem<'_>,
    disks: &[Controller],
    width: usize,
) -> Vec<String> {
    let (error, command) = match problem {
        Problem::Counters(error) => (error.to_string(), poll::command_for(error)),
        Problem::Smart(fault) => (fault.to_string(), fault.command(disks)),
    };
    let parts = with_command(&format!("{controller}: {error}."), &command);
    let lines = match parts.split_first() {
        Some((first, others)) => flow(first.clone(), others, " ", width),
        None => Vec::new(),
    };
    lines
        .iter()
        .map(|line| truncate_to_budget(line, width).red().to_string())
        .collect()
}

/// The lines of a frame in a terminal of the size `size`: the errors, the block of the
/// host, and the blocks of the disks, with an empty line between two of them.
///
/// A low terminal first loses the requests in flight of each disk, and then the spans and
/// the run of each disk. Then it loses whole disks from the bottom, and one line gives their
/// count. If the first disk does not fit, then the empty lines go away. The banner keeps the
/// lines that fit above the host and that disk, and at least its first line. An error can
/// thus lose its end. The disk then loses its last lines.
///
/// Thus the first line of the banner, the host, and the count of the hidden disks stay
/// before the first disk. If the terminal is too low for them too, it shows the first
/// ones of them.
fn fit(mut banner: Vec<String>, host: &[String], disks: &[Block], size: Size) -> Vec<String> {
    let more = |hidden: usize| {
        let noun = if hidden == 1 { "disk" } else { "disks" };
        (hidden > 0).then(|| truncate_to_budget(&format!("+{hidden} more {noun}"), size.width))
    };
    let with_parts = [2, 1].map(|parts| (disks.len(), parts));
    let without_parts = (1..=disks.len()).rev().map(|shown| (shown, 0));
    for (shown, count) in with_parts.into_iter().chain(without_parts) {
        let mut parts: Vec<Vec<String>> = Vec::new();
        parts.extend((!banner.is_empty()).then(|| banner.clone()));
        parts.push(host.to_vec());
        parts.extend(disks.iter().take(shown).map(|disk| disk.lines(count)));
        parts.extend(more(disks.len() - shown).map(|line| vec![line]));
        let lines = parts.join(&String::new());
        if lines.len() <= size.height {
            return lines;
        }
    }
    let first = disks.first().map_or(&[][..], |disk| &disk.lines);
    let others = disks.len().saturating_sub(1);
    // The rows above the line with the count.
    let height = size.height.saturating_sub(usize::from(others > 0));
    banner.truncate(height.saturating_sub(host.len() + first.len()).max(1));
    let mut lines = banner;
    lines.extend_from_slice(host);
    let room = height.saturating_sub(lines.len());
    lines.extend(first.iter().take(room).cloned());
    // With no line of the first disk, that disk is hidden too.
    lines.extend(more(if room == 0 { disks.len() } else { others }));
    lines.truncate(size.height);
    lines
}

/// The two rows of the backlog of the host: the value of now and the sparkline.
fn host(history: &History, layout: Layout) -> [String; 2] {
    [
        (HOST, Key::Dirty, history.dirty()),
        ("", Key::Writeback, history.writeback()),
    ]
    .map(|(title, key, level)| {
        let title = pad_right(title, HOST_WIDTH);
        let label = pad_right(key.name(), HOST_LABEL_WIDTH);
        let value = level.now().map_or_else(
            || NOT_AVAILABLE.to_owned(),
            |bytes| layout.style.units.size(u128::from(bytes)),
        );
        let row = format!("{title}{label}{value:>BYTES_WIDTH$}{}", layout.chart(level));
        truncate_to_budget(&row, layout.width)
    })
}

/// The lines of one disk: its summary, its rates, its spans with its run, and its requests in
/// flight. A disk with no block device has a text in the place of all but its summary, and
/// [`Form::Once`] has no spans and no run.
///
/// `disks` holds each disk of the frame, for the command that starts `seessd` as root.
fn block(disk: &DiskHistory, disks: &[Controller], layout: Layout) -> Block {
    let width = layout.width;
    let title = format!("{}  {}", disk.disk().controller, disk.disk().model);
    let mut lines = match disk.smart() {
        Ok(health) => summary(title, health, layout.style.units, width),
        Err(fault) => without_smart(title, fault, disks, width),
    };
    let mut parts = [Vec::new(), Vec::new()];
    if disk.disk().has_block_device() {
        lines.extend(rates(disk, layout));
        let spans = match layout.style.form {
            Form::Live => spans(disk, layout),
            Form::Once { .. } => Vec::new(),
        };
        parts = [spans, requests(disk, layout).into()];
    } else {
        lines.extend(indented(
            &with_command(NO_BLOCK_DEVICE, DRIVER_MESSAGES),
            width,
        ));
    }
    let cut = |lines: Vec<String>| {
        let lines = lines.iter().map(|line| truncate_to_budget(line, width));
        lines.collect()
    };
    Block {
        lines: cut(lines),
        parts: parts.map(cut),
    }
}

/// The title with the values of `health`, and the two totals.
fn summary(title: String, health: &Health, units: Units, width: usize) -> Vec<String> {
    let parts = [
        format!("{} °C", health.temperature),
        format!(
            "spare {} % (threshold {} %)",
            health.spare, health.spare_threshold
        ),
        format!("used {} %", health.used),
    ];
    let mut lines = flow(title, &parts, GAP, width);
    lines.extend(totals(health, units));
    lines
}

/// The title with the reason why the disk gives no SMART values, and a command.
///
/// The reason starts on a line of its own when it does not fit after the title. A person
/// copies the command, thus a line break is never inside it.
fn without_smart(title: String, fault: &Fault, disks: &[Controller], width: usize) -> Vec<String> {
    let sentence = match fault {
        Fault::NeedsRoot => format!("{fault}."),
        Fault::Open { .. }
        | Fault::Command { .. }
        | Fault::Page { .. }
        | Fault::NoAnswer { .. } => {
            format!("No SMART data: {fault}.")
        }
    };
    let parts = with_command(&sentence, &fault.command(disks));
    let whole = format!("{title}{GAP}{}", parts.join(" "));
    if whole.width() <= width {
        return vec![whole];
    }
    let mut lines = vec![title];
    lines.extend(indented(&parts, width));
    lines
}

/// The parts for [`flow`] of `sentence` and of the command that a person runs next.
/// Each word of the sentence is one part. The command is one part, because a person
/// copies it.
fn with_command(sentence: &str, command: &str) -> Vec<String> {
    sentence
        .split(' ')
        .map(str::to_owned)
        .chain([format!("Run: {command}")])
        .collect()
}

/// The lines of `parts` with one space between them, each line with the indent.
fn indented(parts: &[String], width: usize) -> Vec<String> {
    match parts.split_first() {
        Some((first, others)) => flow(format!("{INDENT}{first}"), others, " ", width),
        None => Vec::new(),
    }
}

/// `start` and `parts` with `separator` between them. A part that does not fit in
/// `width` starts a new line.
fn flow(start: String, parts: &[String], separator: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = start;
    for part in parts {
        let longer = format!("{line}{separator}{part}");
        if longer.width() <= width {
            line = longer;
        } else {
            lines.push(line);
            line = format!("{INDENT}{part}");
        }
    }
    lines.push(line);
    lines
}

/// The exact and the scaled total of the reads and of the writes. A total that has no
/// count of bytes shows its error.
fn totals(health: &Health, units: Units) -> Vec<String> {
    let rows = [("read", health.read), ("written", health.written)]
        .map(|(label, total)| (label, texts_of(total, units)));
    let widest = |text: fn(&(String, String)) -> &str| {
        let texts = rows.iter().filter_map(|(_, texts)| texts.as_ref().ok());
        texts.map(|texts| text(texts).width()).max()
    };
    let exact_width = widest(|(exact, _)| exact).unwrap_or_default();
    let scaled_width = widest(|(_, scaled)| scaled)
        .unwrap_or_default()
        .max(TOTAL_WIDTH);
    rows.iter()
        .map(|(label, texts)| {
            let label = pad_right(label, TOTAL_LABEL_WIDTH);
            match texts {
                Ok((exact, scaled)) => {
                    format!("{INDENT}{label}  {exact:>exact_width$}{GAP}{scaled:>scaled_width$}")
                }
                Err(error) => format!("{INDENT}{label}  {error}"),
            }
        })
        .collect()
}

/// The exact and the scaled text of `total`, or the text of its error.
fn texts_of(total: DataUnits, units: Units) -> Result<(String, String), String> {
    let bytes = total.bytes().map_err(|error| error.to_string())?;
    Ok((exact(bytes), units.size(bytes)))
}

/// The row of the writes and the row of the reads: the sparkline and the rate of now.
/// [`Form::Once`] has no sparkline, and the bytes between its two readings and their time
/// come after the rate.
///
/// The two sparklines have one scale, thus their heights compare. The scale starts at 0,
/// because half of a rate must look like half of it. A terminal with no space for a
/// sparkline gets only the numbers.
fn rates(disk: &DiskHistory, layout: Layout) -> [String; 2] {
    let units = layout.style.units;
    let peaks = layout.sparkline.map(|count| disk.peaks(layout.now, count));
    let written = row_values(peaks.as_deref().unwrap_or_default(), |peak| peak.written);
    let read = row_values(peaks.as_deref().unwrap_or_default(), |peak| peak.read);
    let scale = Scale::from_zero(&[&written[..], &read[..]].concat());

    let (rate, run) = (disk.rate(), disk.since_start());
    [
        ("write", written, rate.written, run.bytes.written),
        ("read", read, rate.read, run.bytes.read),
    ]
    .map(|(label, values, rate, bytes)| {
        let label = pad_right(label, RATE_LABEL_WIDTH);
        let chart = if peaks.is_some() {
            format!("{INDENT}{}", sparkline(&values, &scale))
        } else {
            String::new()
        };
        let rate = units.rate(rate);
        let bytes = match layout.style.form {
            Form::Live => String::new(),
            Form::Once { interval } => {
                let bytes = units.size(u128::from(bytes));
                let time = time_between(run.time, interval);
                format!("{bytes:>BYTES_WIDTH$} in {time}")
            }
        };
        format!("{INDENT}{label}{chart}{rate:>RATE_WIDTH$}{bytes}")
    })
}

/// The bytes that the disk wrote in each span and in the run, and the bytes that it read. A
/// field that does not fit in the width starts a new line.
///
/// Each time and each value has a fixed width, thus the columns of the two agree, and they
/// do not move when the run gets longer. The run has no mark, because its bytes are all of
/// the bytes of its time.
fn spans(disk: &DiskHistory, layout: Layout) -> Vec<String> {
    let (spans, run) = (disk.spans(), disk.since_start());
    let row = |label, bytes: fn(Transferred) -> u64| {
        let field = |time: &str, mark: &str, moved| {
            let size = layout.style.units.size(u128::from(bytes(moved)));
            let value = format!("{mark}{size}");
            format!("{time}{value:>SPAN_WIDTH$}")
        };
        let time = pad_right(&durations::elapsed(run.time), RUN_TIME_WIDTH);
        let mut fields = spans
            .map(|span| {
                let mark = if span.is_whole { "" } else { AT_LEAST };
                field(&durations::write(span.length), mark, span.bytes)
            })
            .to_vec();
        fields.push(field(&time, "", run.bytes));
        let label = pad_right(label, TOTAL_LABEL_WIDTH);
        flow(format!("{INDENT}{label}"), &fields, INDENT, layout.width)
    };
    let written = row("written", |bytes| bytes.written);
    let read = row("read", |bytes| bytes.read);
    [written, read].concat()
}

/// The row of the writes in flight and the row of the reads in flight: the sparkline, and
/// the count of now. The count is after the sparkline, thus a count with more digits moves
/// no column. The width of the sparkline leaves 8 columns for the count.
fn requests(disk: &DiskHistory, layout: Layout) -> [String; 2] {
    let rows = [
        ("writes in flight", disk.writes_in_flight()),
        ("reads in flight", disk.reads_in_flight()),
    ]
    .map(|(label, level)| {
        let count = level
            .now()
            .map_or_else(|| NOT_AVAILABLE.to_owned(), |count| count.to_string());
        (label, layout.chart(level), count)
    });
    let widest = rows.iter().map(|(_, _, count)| count.width()).max();
    let count_width = widest.unwrap_or_default().max(REQUESTS_WIDTH);
    rows.map(|(label, chart, count)| {
        let label = pad_right(label, REQUESTS_LABEL_WIDTH);
        format!("{INDENT}{label}{chart}{INDENT}{count:>count_width$}")
    })
}

/// The text of the time between the two readings of one frame: `interval` when the
/// `measured` time is within [`INTERVAL_TOLERANCE_PARTS`] of it, and else the measured time.
fn time_between(measured: Duration, interval: Duration) -> String {
    if measured.abs_diff(interval) < interval / INTERVAL_TOLERANCE_PARTS {
        durations::write(interval)
    } else {
        durations::write(measured)
    }
}

/// One value for each column of `peaks`, or [`f64::NAN`] for a column with no reading.
fn row_values<T>(peaks: &[Option<T>], value: fn(&T) -> u64) -> Vec<f64> {
    peaks
        .iter()
        .map(|peak| peak.as_ref().map_or(f64::NAN, |peak| value(peak) as f64))
        .collect()
}

/// One glyph for each of `values`.
fn sparkline(values: &[f64], scale: &Scale) -> String {
    values
        .iter()
        .map(|value| {
            if value.is_nan() {
                NO_READING
            } else {
                scale.glyph(*value)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use blockdev::InFlight;
    use unicode_width::UnicodeWidthStr;

    use super::*;
    use crate::fixture::{
        counters, disks, disks_without_block_device, health, reading, unreadable,
    };
    use crate::poll::{Backlog, Counters, Poll, Reading};
    use crate::smart::{Fault, Health};

    /// The bytes of 1 MiB.
    const MIB: u64 = 1 << 20;

    /// The start of the codes of red text.
    const RED: &str = "\x1b[31m";

    /// The time between two readings of a view.
    const STEP: Duration = Duration::from_secs(10);

    /// A height that fits each frame here.
    const TALL: usize = 60;

    /// The form of the live view.
    const LIVE: Style = Style {
        units: Units::Iec,
        form: Form::Live,
    };

    /// The form of one frame that stays.
    const ONE_SHOT: Style = Style {
        units: Units::Iec,
        form: Form::Once {
            interval: Duration::from_secs(34),
        },
    };

    /// One disk of a test.
    struct Load {
        /// The name of the controller.
        name: &'static str,
        /// The model name.
        model: &'static str,
        /// The SMART values of each reading.
        smart: fn() -> Result<Health, Fault>,
        /// The MiB for each second that the disk read and wrote before each reading.
        mebibytes: Vec<(u64, u64)>,
        /// The disk has a block device. A disk with none has no counter.
        block_device: bool,
        /// The requests in flight at each reading, from 1.
        in_flight: fn(usize) -> Option<InFlight>,
    }

    /// A history, and the time at which its frame is drawn.
    struct View {
        history: History,
        now: Instant,
    }

    /// The backlog of the host at the reading `nth`, from 1. It rises, and then it
    /// decreases.
    fn backlog(nth: usize) -> Backlog {
        let of_the_reading = |mebibytes: [u64; 8], last: u64| {
            let level = mebibytes.get((nth - 1) / 4).copied().unwrap_or(last);
            Some(level * MIB)
        };
        Backlog {
            dirty: of_the_reading([512, 1500, 2500, 3500, 4500, 5500, 6500, 7000], 1127),
            writeback: of_the_reading([0, 15, 25, 35, 45, 55, 72, 45], 10),
        }
    }

    impl View {
        /// The view of `loads` on a host with the backlog of [`backlog`].
        fn of(loads: &[Load]) -> Self {
            Self::with_backlog(loads, backlog)
        }

        /// The view of `loads` on a host with the backlog `backlog`, with one reading each
        /// [`STEP`].
        fn with_backlog(loads: &[Load], backlog: impl Fn(usize) -> Backlog) -> Self {
            Self::every(STEP, loads, backlog)
        }

        /// The view of `loads`, with one reading each `step`. The window has one step for
        /// each reading but the first. Thus a sparkline with as many columns shows one
        /// reading in each column. `backlog` gives the backlog of each reading.
        fn every(step: Duration, loads: &[Load], backlog: impl Fn(usize) -> Backlog) -> Self {
            let start = Instant::now();
            let names: Vec<_> = loads.iter().map(|load| (load.name, load.model)).collect();
            let count = loads.first().expect("a disk").mebibytes.len();
            let after = |nth: usize| step * u32::try_from(nth).expect("a short history");
            let window = after(count);
            let earlier: Vec<Counters> = loads
                .iter()
                .map(|load| load.counters(start, 0, step))
                .collect();
            let without: Vec<_> = loads
                .iter()
                .filter(|load| !load.block_device)
                .map(|load| load.name)
                .collect();
            let mut readings = (1..=count).map(|nth| {
                let at = start + after(nth);
                Reading {
                    at,
                    backlog: backlog(nth),
                    disks: loads.iter().map(|load| load.poll(at, nth, step)).collect(),
                }
            });
            let later = readings.next().expect("a second reading");
            let disks = disks_without_block_device(&names, &without);
            let mut history = History::new(window, &disks, earlier, later).expect("a history");
            readings.for_each(|reading| history.record(reading));
            Self {
                history,
                now: start + window + step / 2,
            }
        }

        /// The same view after a reading that failed for each disk.
        fn after_a_failure(mut self) -> Self {
            let polls = self
                .history
                .disks()
                .iter()
                .map(|_| Poll {
                    counters: Err(unreadable()),
                    in_flight: Some(InFlight::default()),
                    health: Ok(health(43, 9, 0, 0)),
                })
                .collect();
            self.history.record(Reading {
                at: self.now,
                backlog: backlog(50),
                disks: polls,
            });
            self
        }

        /// The same view after a reading whose SMART values failed for each disk with
        /// `fault`. Its counters are good.
        fn after_a_smart_fault(mut self, fault: fn() -> Fault) -> Self {
            let polls = self
                .history
                .disks()
                .iter()
                .map(|_| Poll {
                    counters: Ok(counters(self.now, 0, 0)),
                    in_flight: Some(InFlight::default()),
                    health: Err(fault()),
                })
                .collect();
            self.history.record(Reading {
                at: self.now,
                backlog: backlog(50),
                disks: polls,
            });
            self
        }

        /// The frame without its colors.
        fn glyphs(&self, style: Style, width: usize, height: usize) -> String {
            testcolor::strip_ansi(&self.painted(style, width, height))
        }

        /// The frame without its colors and without the block of the host.
        fn disks(&self, style: Style, width: usize, height: usize) -> String {
            let glyphs = self.glyphs(style, width, height);
            let mut lines = lines(&glyphs);
            let host = lines.iter().position(|line| line.starts_with("host "));
            let host = host.unwrap_or_else(|| panic!("no host in {glyphs}"));
            lines.drain(host..host + 2);
            if lines.get(host) == Some(&"") {
                lines.remove(host);
            }
            lines.join("\n")
        }

        /// The frame with its colors.
        fn painted(&self, style: Style, width: usize, height: usize) -> String {
            testcolor::with_forced_ansi(|| {
                frame(&self.history, self.now, style, Size { width, height })
            })
        }
    }

    impl Load {
        /// The same disk with only its first `count` readings.
        fn first(mut self, count: usize) -> Self {
            self.mebibytes.truncate(count);
            self
        }

        /// The reading `nth`, from 1, which is at the time `at`. The readings are `step`
        /// apart.
        fn poll(&self, at: Instant, nth: usize, step: Duration) -> Poll {
            Poll {
                counters: Ok(self.counters(at, nth, step)),
                in_flight: (self.in_flight)(nth).filter(|_| self.block_device),
                health: (self.smart)(),
            }
        }

        /// The counters of the reading `nth`, which is at the time `at`.
        fn counters(&self, at: Instant, nth: usize, step: Duration) -> Counters {
            if !self.block_device {
                return Counters {
                    at,
                    namespaces: Vec::new(),
                };
            }
            let sum = |bytes: fn(&(u64, u64)) -> u64| {
                let rates: u64 = self.mebibytes.iter().take(nth).map(bytes).sum();
                rates * step.as_secs() * MIB
            };
            counters(at, sum(|moved| moved.0), sum(|moved| moved.1))
        }
    }

    /// The disk `nvme0` of the fixtures, with writes that rise and one short read.
    fn busy() -> Load {
        let mut mebibytes: Vec<(u64, u64)> = [50, 150, 250, 350, 450, 550, 650, 700]
            .into_iter()
            .flat_map(|written| [(3, written); 4])
            .chain([(3, 312); 18])
            .collect();
        mebibytes.get_mut(9).expect("50 readings").0 = 150;
        Load {
            name: "nvme0",
            model: "Samsung SSD 990 PRO 4TB",
            smart: || Ok(health(43, 3, 188_751_535, 204_796_126)),
            mebibytes,
            block_device: true,
            in_flight: |nth| {
                let writes = [1, 10, 20, 30, 40, 50, 60, 80];
                Some(InFlight {
                    reads: u64::from(nth == 10),
                    writes: writes.get((nth - 1) / 4).copied().unwrap_or(76),
                })
            },
        }
    }

    /// The disk `nvme1` of the fixtures, with no traffic.
    fn quiet() -> Load {
        Load {
            name: "nvme1",
            model: "T-FORCE TM8FGQ004T",
            smart: || Ok(health(50, 0, 75_259_328, 60_750_708)),
            mebibytes: vec![(0, 0); 50],
            block_device: true,
            in_flight: |_| Some(InFlight::default()),
        }
    }

    /// A disk that a run with no root sees.
    fn without_root(name: &'static str) -> Load {
        Load {
            name,
            model: "A third disk",
            smart: || Err(Fault::NeedsRoot),
            ..quiet()
        }
    }

    /// The disk `nvme3`, whose controller has no block device.
    fn without_block_device() -> Load {
        Load {
            name: "nvme3",
            block_device: false,
            ..quiet()
        }
    }

    /// The file of the counters of a disk, with a short root.
    fn counter_file() -> std::path::PathBuf {
        std::path::Path::new("/x").join(blockdev::testing::path_of("nvme0n1", "stat"))
    }

    /// A SMART fault whose text is longer than one line of 80 columns.
    fn refused_command() -> Fault {
        Fault::Command {
            device: "/dev/nvme0".into(),
            source: std::io::Error::other(
                "the controller refused the command with the NVMe status 0x4002",
            ),
        }
    }

    /// The view of a disk after a run of the time `run`, at its newest reading, with charts
    /// of the length `window`. The disk wrote 3 MiB and read 1 MiB in each second.
    fn view_of_a_run(run: Duration, window: Duration) -> View {
        const READINGS: u32 = 45;
        let start = Instant::now();
        let mut readings = (1..=READINGS).map(|nth| reading_of_a_run(start, run * nth / READINGS));
        let later = readings.next().expect("a second reading");
        let disks = disks(&[("nvme0", "A model")]);
        let earlier = vec![counters(start, 0, 0)];
        let mut history = History::new(window, &disks, earlier, later).expect("a history");
        readings.for_each(|reading| history.record(reading));
        View {
            history,
            now: start + run,
        }
    }

    /// The reading of the disk of [`view_of_a_run`] at the time `time` after `start`.
    fn reading_of_a_run(start: Instant, time: Duration) -> Reading {
        let read = time.as_secs() * MIB;
        reading(vec![Poll {
            counters: Ok(counters(start + time, read, 3 * read)),
            in_flight: None,
            health: Ok(health(1, 1, 1, 1)),
        }])
    }

    /// The rows of the spans of the one disk of `view`, the writes first, in a frame of
    /// `width` columns that has space for each field on one line.
    fn rows_of_the_spans(view: &View, width: usize) -> [String; 2] {
        let glyphs = view.disks(LIVE, width, TALL);
        ["  written  1m ", "  read     1m "].map(|start| {
            let row = glyphs.lines().find(|line| line.starts_with(start));
            row.unwrap_or_else(|| panic!("no {start:?} in {glyphs}"))
                .to_owned()
        })
    }

    /// The lines of `text`.
    fn lines(text: &str) -> Vec<&str> {
        text.lines().collect()
    }

    /// The block of the host with [`backlog`] at the width 80.
    fn host_rows() -> [&'static str; 2] {
        [
            "host   Dirty        1.10 GiB  ▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▇▇▇▇▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂",
            "       Writeback   10.00 MiB  ▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▅▅▅▅▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁",
        ]
    }

    /// The block of [`busy`] at the width 80, 8 minutes and 20 seconds after the start.
    fn busy_block() -> [&'static str; 11] {
        [
            "nvme0  Samsung SSD 990 PRO 4TB   43 °C   spare 100 % (threshold 10 %)   used 3 %",
            "  read      96,640,785,920,000 B    87.89 TiB",
            "  written  104,855,616,512,000 B    95.36 TiB",
            "  write  ▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▇▇▇▇▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄   312.0 MiB/s",
            "  read   ▁▁▁▁▁▁▁▁▁▂▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁     3.0 MiB/s",
            "  written  1m    18.28 GiB  5m   129.06 GiB  15m  ≥177.89 GiB  1h  ≥177.89 GiB",
            "  8m 20s    177.89 GiB",
            "  read     1m   180.00 MiB  5m   900.00 MiB  15m    ≥2.90 GiB  1h    ≥2.90 GiB",
            "  8m 20s      2.90 GiB",
            "  writes in flight  ▁▁▁▁▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇   76",
            "  reads in flight   ▁▁▁▁▁▁▁▁▁▇▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁    0",
        ]
    }

    /// The block of [`quiet`] at the width 80.
    fn quiet_block() -> [&'static str; 11] {
        [
            "nvme1  T-FORCE TM8FGQ004T   50 °C   spare 100 % (threshold 10 %)   used 0 %",
            "  read     38,532,775,936,000 B    35.04 TiB",
            "  written  31,104,362,496,000 B    28.28 TiB",
            "  write  ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁         0 B/s",
            "  read   ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁         0 B/s",
            "  written  1m          0 B  5m          0 B  15m         ≥0 B  1h         ≥0 B",
            "  8m 20s           0 B",
            "  read     1m          0 B  5m          0 B  15m         ≥0 B  1h         ≥0 B",
            "  8m 20s           0 B",
            "  writes in flight  ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁    0",
            "  reads in flight   ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁    0",
        ]
    }

    /// The kernel gives no backlog of a disk, thus the host has one block for all disks.
    #[test]
    fn one_block_of_the_host_is_above_each_count_of_disks() {
        for disks in [
            &[busy()][..],
            &[busy(), quiet()],
            &[busy(), quiet(), without_root("nvme2")],
        ] {
            let view = View::of(disks);
            let glyphs = view.glyphs(LIVE, 80, TALL);
            let blocks = view.disks(LIVE, 80, TALL);
            assert_eq!(
                lines(&glyphs),
                [&host_rows()[..], &[""], &lines(&blocks)].concat()
            );
            assert_eq!(lines(&blocks).first(), Some(&busy_block()[0]));
            for label in ["Dirty", "Writeback"] {
                assert_eq!(glyphs.matches(label).count(), 1, "{glyphs}");
            }
        }
    }

    /// The value goes away, and the history stays. The column of the reading is empty.
    #[test]
    fn a_backlog_that_the_host_does_not_give_is_not_available() {
        let no_dirty = |nth| Backlog {
            dirty: None,
            ..backlog(nth)
        };
        let [dirty, writeback] = host_rows();
        let glyphs = View::with_backlog(&[busy()], no_dirty).glyphs(LIVE, 80, TALL);
        let absent = format!("host   Dirty             n/a  {}", " ".repeat(50));
        assert_eq!(lines(&glyphs).get(..2), Some(&[&*absent, writeback][..]));

        let no_last = |nth| match nth {
            50 => Backlog::default(),
            _ => backlog(nth),
        };
        let glyphs = View::with_backlog(&[busy()], no_last).glyphs(LIVE, 80, TALL);
        let ends = [(dirty, "1.10 GiB", '▂'), (writeback, "10.00 MiB", '▁')];
        let rows = ends.map(|(row, value, last)| {
            let value_width = value.len();
            let row = row.replace(value, &format!("{:>value_width$}", "n/a"));
            format!("{} ", row.strip_suffix(last).expect("the last column"))
        });
        assert_eq!(lines(&glyphs).get(..2), Some(&[&*rows[0], &rows[1]][..]));
    }

    /// A scale from the smallest value makes a change of 1 MiB as high as the row.
    #[test]
    fn a_steady_backlog_with_small_changes_draws_bars_of_one_height() {
        let steady = |nth: usize| {
            let level = Some((1024 + nth as u64 % 2) * MIB);
            Backlog {
                dirty: level,
                writeback: level,
            }
        };
        let glyphs = View::with_backlog(&[busy()], steady).glyphs(LIVE, 80, TALL);
        let bars = "▇".repeat(50);
        assert_eq!(
            lines(&glyphs).get(..2),
            Some(
                &[
                    &*format!("host   Dirty        1.00 GiB  {bars}"),
                    &format!("       Writeback    1.00 GiB  {bars}"),
                ][..]
            )
        );
    }

    /// Each sparkline has as many columns as the sparkline of a rate, thus a column covers
    /// the same time in each row.
    #[test]
    fn the_host_has_a_sparkline_when_the_rates_have_one() {
        let view = View::of(&[busy()]);
        let numbers = [
            "host   Dirty        1.10 GiB",
            "       Writeback   10.00 MiB",
        ];
        for (style, width) in [(ONE_SHOT, usize::MAX), (LIVE, 37)] {
            let glyphs = view.glyphs(style, width, TALL);
            assert_eq!(lines(&glyphs).get(..2), Some(&numbers[..]), "{width}");
        }
        for width in [38, 80, 200] {
            let glyphs = view.glyphs(LIVE, width, TALL);
            // The window has fewer readings than a wide sparkline has columns.
            let cells = |line: &&str| line.width() - 28 - INDENT.width();
            let counts: Vec<usize> = lines(&glyphs).iter().take(2).map(cells).collect();
            assert_eq!(counts, [width - 30; 2], "{glyphs}");
        }
    }

    /// The two charts of one disk have one scale, thus the read of 150 MiB/s is low. The
    /// bytes of the spans are directly below them.
    #[test]
    fn one_disk_has_a_summary_and_two_charts_and_the_bytes_of_the_spans() {
        let glyphs = View::of(&[busy()]).disks(LIVE, 80, TALL);
        assert_eq!(lines(&glyphs), busy_block());
    }

    #[test]
    fn two_disks_stack_in_the_order_of_the_arguments() {
        let glyphs = View::of(&[quiet(), busy()]).disks(LIVE, 80, TALL);
        assert_eq!(
            lines(&glyphs),
            [&quiet_block()[..], &[""], &busy_block()].concat()
        );
    }

    /// Such a disk has no counter, thus a rate of 0 is not true. The other disk does not
    /// change.
    #[test]
    fn a_disk_with_no_block_device_says_so_in_the_place_of_its_rates() {
        let view = View::of(&[busy(), without_block_device()]);
        let [_, read, written, ..] = quiet_block();
        let block = [
            "nvme3  T-FORCE TM8FGQ004T   50 °C   spare 100 % (threshold 10 %)   used 0 %",
            read,
            written,
            "  No rates: the disk has no block device. Run: sudo dmesg",
        ];
        assert_eq!(
            lines(&view.disks(LIVE, 80, TALL)),
            [&busy_block()[..], &[""], &block].concat()
        );
    }

    /// The other disk keeps its values.
    #[test]
    fn a_disk_that_does_not_give_its_requests_in_flight_shows_that_they_are_absent() {
        let view = View::of(&[
            Load {
                in_flight: |nth| (nth < 50).then(InFlight::default),
                ..quiet()
            },
            busy(),
        ]);
        let bars = "▁".repeat(49);
        let absent = ["writes in flight ", "reads in flight  "]
            .map(|label| format!("  {label} {bars}   n/a"));
        let block = [&quiet_block()[..9], &[&absent[0], &absent[1]]].concat();
        assert_eq!(
            lines(&view.disks(LIVE, 80, TALL)),
            [&block[..], &[""], &busy_block()].concat()
        );
        assert!(view
            .glyphs(ONE_SHOT, 80, TALL)
            .contains("\n  writes in flight  n/a\n  reads in flight   n/a\n"));
    }

    /// The value is after the sparkline, and the two values have one right edge. A count
    /// of 8 digits is more than a kernel can have in flight for one disk.
    #[test]
    fn a_count_of_requests_with_many_digits_moves_no_column() {
        let view = View::of(&[Load {
            in_flight: |_| {
                Some(InFlight {
                    reads: 0,
                    writes: 99_999_999,
                })
            },
            ..quiet()
        }]);
        let glyphs = view.disks(LIVE, 80, TALL);
        let (highest, lowest) = ("▇".repeat(50), "▁".repeat(50));
        assert_eq!(
            lines(&glyphs)[9..].join("\n"),
            format!(
                "  writes in flight  {highest}  99999999\n  reads in flight   {lowest}         0"
            )
        );
    }

    /// A person copies the command, thus it stays in one piece.
    #[test]
    fn the_text_of_no_block_device_breaks_only_outside_the_command() {
        let view = View::of(&[without_block_device()]);
        for style in [LIVE, ONE_SHOT] {
            let text = |width| {
                let glyphs = view.disks(style, width, TALL);
                glyphs
                    .lines()
                    .skip_while(|line| !line.starts_with("  No rates"))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                text(50),
                [
                    "  No rates: the disk has no block device.",
                    "  Run: sudo dmesg"
                ]
            );
            assert_eq!(
                text(40),
                [
                    "  No rates: the disk has no block",
                    "  device. Run: sudo dmesg"
                ]
            );
        }
    }

    /// The command names each disk of the screen, because each of them needs root.
    #[test]
    fn three_disks_stack_and_a_disk_that_needs_root_says_so() {
        let view = View::of(&[busy(), without_root("nvme7"), quiet()]);
        let needs_root = [
            "nvme7  A third disk",
            "  SMART data needs root. Run: sudo \"$(command -v seessd)\" nvme0 nvme7 nvme1",
        ];
        let needs_root = [&needs_root[..], &quiet_block()[3..]].concat();
        assert_eq!(
            lines(&view.disks(LIVE, 80, TALL)),
            [&busy_block()[..], &[""], &needs_root, &[""], &quiet_block()].concat()
        );
    }

    /// A person copies the command, thus it stays in one piece.
    #[test]
    fn the_command_for_root_is_never_in_two_lines() {
        let view = View::of(&[without_root("nvme0")]);
        let command = "Run: sudo \"$(command -v seessd)\" nvme0";
        let title = |width| {
            let glyphs = view.disks(ONE_SHOT, width, TALL);
            let mut title: Vec<String> = glyphs.lines().map(str::to_owned).collect();
            title.truncate(title.len() - 4);
            title
        };
        assert_eq!(
            title(100),
            [format!(
                "nvme0  A third disk   SMART data needs root. {command}"
            )]
        );
        assert_eq!(
            title(70),
            [
                "nvme0  A third disk".to_owned(),
                format!("  SMART data needs root. {command}")
            ]
        );
        assert_eq!(
            title(45),
            [
                "nvme0  A third disk".to_owned(),
                "  SMART data needs root.".to_owned(),
                format!("  {command}")
            ]
        );
    }

    /// The error of the system is at the end of the text, thus a cut loses it.
    #[test]
    fn a_smart_fault_shows_each_word_of_the_error_of_the_system() {
        let view = View::of(&[Load {
            smart: || {
                Err(Fault::Command {
                    device: "/dev/nvme1".into(),
                    source: std::io::Error::from_raw_os_error(5),
                })
            },
            ..quiet()
        }]);
        assert_eq!(
            lines(&view.disks(LIVE, 80, TALL)),
            [
                &[
                "nvme1  T-FORCE TM8FGQ004T",
                "  No SMART data: cannot read the log page of /dev/nvme1: Input/output error (os",
                "  error 5). Run: sudo dmesg",
                ][..],
                &quiet_block()[3..],
            ]
            .concat()
        );
    }

    #[test]
    fn a_device_file_that_does_not_open_gives_the_command_that_shows_it() {
        let view = View::of(&[Load {
            smart: || {
                Err(Fault::Open {
                    device: "/dev/nvme1".into(),
                    source: std::io::Error::from_raw_os_error(2),
                })
            },
            ..quiet()
        }]);
        assert_eq!(
            lines(&view.disks(LIVE, 80, TALL)),
            [
                &[
                "nvme1  T-FORCE TM8FGQ004T",
                "  No SMART data: cannot open /dev/nvme1: No such file or directory (os error 2).",
                "  Run: ls -l '/dev/nvme1'",
                ][..],
                &quiet_block()[3..],
            ]
            .concat()
        );
    }

    #[test]
    fn a_disk_that_does_not_answer_says_so_and_keeps_its_rates() {
        let view = View::of(&[Load {
            smart: || Err(Fault::NoAnswer { late: None }),
            ..quiet()
        }]);
        assert_eq!(
            lines(&view.disks(LIVE, 80, TALL)),
            [
                &[
                    "nvme1  T-FORCE TM8FGQ004T",
                    "  No SMART data: the disk does not answer the command for its log page.",
                    "  Run: sudo dmesg",
                ][..],
                &quiet_block()[3..],
            ]
            .concat()
        );
    }

    #[test]
    fn a_total_that_does_not_fit_is_an_error_in_its_row() {
        let view = View::of(&[Load {
            smart: || Ok(health(50, 255, u128::MAX, 60_750_708)),
            ..quiet()
        }]);
        let glyphs = view.disks(LIVE, 120, TALL);
        let [title, read, written, ..] = lines(&glyphs)[..] else {
            panic!("{glyphs}");
        };
        assert!(title.ends_with("used 255 %"), "{title}");
        assert_eq!(
            read,
            "  read     340282366920938463463374607431768211455 data units are too many for a count \
             of bytes"
        );
        assert_eq!(written, "  written  31,104,362,496,000 B    28.28 TiB");
    }

    #[test]
    fn a_narrow_terminal_moves_the_end_of_the_title_to_the_next_line() {
        let glyphs = View::of(&[busy()]).disks(LIVE, 79, TALL);
        assert_eq!(
            lines(&glyphs).get(..2),
            Some(
                &[
                    "nvme0  Samsung SSD 990 PRO 4TB   43 °C   spare 100 % (threshold 10 %)",
                    "  used 3 %",
                ][..]
            )
        );
        let glyphs = View::of(&[busy()]).disks(LIVE, 40, TALL);
        assert_eq!(
            lines(&glyphs).get(..3),
            Some(
                &[
                    "nvme0  Samsung SSD 990 PRO 4TB   43 °C",
                    "  spare 100 % (threshold 10 %)",
                    "  used 3 %",
                ][..]
            )
        );
    }

    #[test]
    fn one_frame_that_stays_has_no_sparkline() {
        let view = View::every(Duration::from_secs(1), &[busy().first(34)], backlog);
        let glyphs = view.disks(ONE_SHOT, usize::MAX, usize::MAX);
        let [title, read, written, ..] = busy_block();
        assert_eq!(
            lines(&glyphs),
            [
                title,
                read,
                written,
                "  write   312.0 MiB/s   12.91 GiB in 34s",
                "  read      3.0 MiB/s  249.00 MiB in 34s",
                "  writes in flight   76",
                "  reads in flight     0",
            ]
        );
    }

    /// The rows of the host need the most columns besides the sparkline.
    #[test]
    fn a_terminal_with_no_space_for_a_sparkline_shows_the_numbers() {
        let view = View::of(&[busy()]);
        let bars = |line: &str| line.chars().filter(|glyph| is_bar(*glyph)).count();
        let charts = |width| {
            let glyphs = view.glyphs(LIVE, width, TALL);
            let mut counts: Vec<usize> = glyphs.lines().map(bars).collect();
            counts.retain(|count| *count > 0);
            counts
        };
        assert_eq!(charts(38), [8; 6]);
        assert!(charts(37).is_empty());
        let glyphs = view.disks(LIVE, 37, TALL);
        for row in [
            "  write   312.0 MiB/s",
            "  read      3.0 MiB/s",
            "  writes in flight   76",
            "  reads in flight     0",
        ] {
            assert!(lines(&glyphs).contains(&row), "no {row:?} in {glyphs}");
        }
    }

    /// The two rows break at the same field, thus their columns agree. The field of the run
    /// is the last one, thus it goes to the next line first.
    #[test]
    fn a_narrow_terminal_moves_the_fields_that_do_not_fit_to_the_next_line() {
        let spans = |width| {
            let glyphs = View::of(&[busy()]).disks(LIVE, width, TALL);
            glyphs
                .lines()
                .skip_while(|line| !line.starts_with("  written  1m"))
                .take_while(|line| !line.contains("in flight"))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            spans(100),
            [
                "  written  1m    18.28 GiB  5m   129.06 GiB  15m  ≥177.89 GiB  1h  ≥177.89 GiB  \
                 8m 20s    177.89 GiB",
                "  read     1m   180.00 MiB  5m   900.00 MiB  15m    ≥2.90 GiB  1h    ≥2.90 GiB  \
                 8m 20s      2.90 GiB",
            ]
        );
        for width in [99, 80, 78] {
            assert_eq!(spans(width), busy_block()[5..9], "{width}");
        }
        assert_eq!(
            spans(77),
            [
                "  written  1m    18.28 GiB  5m   129.06 GiB  15m  ≥177.89 GiB",
                "  1h  ≥177.89 GiB  8m 20s    177.89 GiB",
                "  read     1m   180.00 MiB  5m   900.00 MiB  15m    ≥2.90 GiB",
                "  1h    ≥2.90 GiB  8m 20s      2.90 GiB",
            ]
        );
        assert_eq!(
            spans(40),
            [
                "  written  1m    18.28 GiB",
                "  5m   129.06 GiB  15m  ≥177.89 GiB",
                "  1h  ≥177.89 GiB  8m 20s    177.89 GiB",
                "  read     1m   180.00 MiB",
                "  5m   900.00 MiB  15m    ≥2.90 GiB",
                "  1h    ≥2.90 GiB  8m 20s      2.90 GiB",
            ]
        );
    }

    /// The newest reading is the largest one of each chart. A row that is too wide for the
    /// terminal loses this column.
    #[test]
    fn each_width_shows_each_span_and_the_run_and_the_newest_column_of_each_chart() {
        /// More readings than the widest sparkline has columns.
        const READINGS: usize = 130;
        let load = |name| Load {
            name,
            mebibytes: [vec![(1, 1); READINGS - 1], vec![(500, 500)]].concat(),
            in_flight: |nth| {
                let requests = if nth == READINGS { 900 } else { 1 };
                Some(InFlight {
                    reads: requests,
                    writes: requests,
                })
            },
            ..quiet()
        };
        let backlog = |nth| {
            // The widest value, `1023.99 GiB`, and the lowest one.
            let level = Some(if nth == READINGS { (1 << 40) - 1 } else { 0 });
            Backlog {
                dirty: level,
                writeback: level,
            }
        };
        for loads in [&[load("nvme0")][..], &[load("nvme0"), load("nvme1")]] {
            let mut view = View::with_backlog(loads, backlog);
            // The newest reading is in the newest column.
            view.now -= STEP / 2;
            for width in 40..=120 {
                let glyphs = view.glyphs(LIVE, width, TALL);
                let bars = |line: &str| line.chars().filter(|glyph| is_bar(*glyph)).collect();
                let mut charts: Vec<String> = glyphs.lines().map(bars).collect();
                charts.retain(|bars| !bars.is_empty());
                let chart = format!("{}▇", "▁".repeat(width - 31));
                assert_eq!(
                    charts,
                    vec![chart; 2 + 4 * loads.len()],
                    "{width}: {glyphs}"
                );
                for span in [
                    "1m     4.93 GiB",
                    "5m     5.16 GiB",
                    "15m     5.75 GiB",
                    "1h    ≥6.14 GiB",
                    "21m 40s     6.14 GiB",
                ] {
                    let count = glyphs.matches(&format!("  {span}")).count();
                    assert_eq!(count, 2 * loads.len(), "{width}: {span:?} in {glyphs}");
                }
            }
        }
    }

    /// Tells if `glyph` is a glyph of a sparkline.
    fn is_bar(glyph: char) -> bool {
        sparkline::GLYPHS.contains(&glyph)
    }

    #[test]
    fn the_units_of_the_command_line_are_those_of_each_value() {
        let style = Style {
            units: Units::Si,
            ..LIVE
        };
        let glyphs = View::of(&[busy()]).glyphs(style, 80, TALL);
        for text in [
            "Dirty         1.18 GB  ",
            "Writeback    10.48 MB  ",
            "96.64 TB\n",
            "104.85 TB\n",
            "327.1 MB/s\n",
            "1m     19.62 GB  ",
            "1h   ≥191.00 GB\n",
            "8m 20s     191.00 GB\n",
        ] {
            assert!(glyphs.contains(text), "no {text:?} in {glyphs}");
        }
        assert!(!glyphs.contains("iB"), "{glyphs}");
    }

    /// The frame of the form `form` with `width` columns, of a disk that wrote `written`
    /// bytes between two readings that are `measured` apart.
    fn frame_of_two_readings(measured: Duration, written: u64, form: Form, width: usize) -> String {
        let start = Instant::now();
        let at = start + measured;
        let poll = Poll {
            counters: Ok(counters(at, 0, written)),
            in_flight: None,
            health: Ok(health(1, 1, 1, 1)),
        };
        let history = History::new(
            Duration::from_mins(15),
            &disks(&[("nvme0", "A model")]),
            vec![counters(start, 0, 0)],
            reading(vec![poll]),
        );
        let size = Size {
            width,
            height: TALL,
        };
        let style = Style { form, ..LIVE };
        frame(&history.expect("a history"), at, style, size)
    }

    /// The row of the bytes that a disk wrote in each span, in the live view.
    fn written_in_the_spans(measured: Duration, written: u64) -> String {
        let text = frame_of_two_readings(measured, written, Form::Live, 80);
        let row = text.lines().find(|line| line.starts_with("  written  1m"));
        row.unwrap_or_else(|| panic!("no span in {text}"))
            .to_owned()
    }

    /// Until the run is as long as a span, the bytes of the span are those since the start.
    #[test]
    fn a_span_has_a_mark_until_the_run_is_as_long() {
        for (millis, row) in [
            (
                59_999,
                "  written  1m    ≥5.00 GiB  5m    ≥5.00 GiB  15m    ≥5.00 GiB  1h    ≥5.00 GiB",
            ),
            (
                60_000,
                "  written  1m     5.00 GiB  5m    ≥5.00 GiB  15m    ≥5.00 GiB  1h    ≥5.00 GiB",
            ),
            (
                3_599_999,
                "  written  1m    85.33 MiB  5m   426.66 MiB  15m     1.25 GiB  1h    ≥5.00 GiB",
            ),
            (
                3_600_000,
                "  written  1m    85.33 MiB  5m   426.66 MiB  15m     1.25 GiB  1h     5.00 GiB",
            ),
        ] {
            let run = Duration::from_millis(millis);
            assert_eq!(written_in_the_spans(run, 5 << 30), row, "{run:?}");
        }
    }

    /// `--window` does not change the last field. Its bytes are all of the bytes of its time,
    /// thus it has no mark, also when the run is shorter than each span.
    #[test]
    fn the_last_field_is_the_time_of_the_run_with_all_of_its_bytes() {
        let cases = [
            (45, "  45s       135.00 MiB", "  45s        45.00 MiB"),
            (723, "  12m 03s     2.11 GiB", "  12m 03s   723.00 MiB"),
            (13_500, "  3h 45m     39.55 GiB", "  3h 45m     13.18 GiB"),
            (273_600, "  3d 04h    801.56 GiB", "  3d 04h    267.18 GiB"),
        ];
        for window in [1, 15, 120].map(Duration::from_mins) {
            for (seconds, written, read) in cases {
                let view = view_of_a_run(Duration::from_secs(seconds), window);
                let rows = rows_of_the_spans(&view, 100);
                for (row, field) in rows.iter().zip([written, read]) {
                    assert!(row.ends_with(field), "{window:?}: no {field:?} in {row:?}");
                }
            }
        }
    }

    /// The time of a run ends at the newest good reading, as its bytes do. The clock of the
    /// frame continues after a reading that failed.
    #[test]
    fn a_failed_reading_keeps_the_time_and_the_bytes_of_the_run() {
        let assert_fields = |view: &View, fields: [&str; 2]| {
            let rows = rows_of_the_spans(view, 100);
            for (row, field) in rows.iter().zip(fields) {
                assert!(row.ends_with(field), "no {field:?} in {row:?}");
            }
        };
        let run = Duration::from_mins(10);
        let mut view = view_of_a_run(run, Duration::from_mins(15));
        let start = view.now - run;
        let fields = ["  10m 00s     1.75 GiB", "  10m 00s   600.00 MiB"];
        assert_fields(&view, fields);

        view.now += Duration::from_mins(1);
        view.history.record(reading(vec![Poll {
            counters: Err(unreadable()),
            in_flight: None,
            health: Ok(health(1, 1, 1, 1)),
        }]));
        assert_fields(&view, fields);

        let run = Duration::from_secs(723);
        view.now = start + run;
        view.history.record(reading_of_a_run(start, run));
        assert_fields(&view, ["  12m 03s     2.11 GiB", "  12m 03s   723.00 MiB"]);
    }

    /// The widest value of a span moves no column, and its row fits in 80 columns.
    #[test]
    fn a_row_of_the_spans_has_the_same_width_for_each_value() {
        let row = |written| written_in_the_spans(Duration::from_secs(1), written);
        assert_eq!(
            row((1 << 40) - 1),
            "  written  1m ≥1023.99 GiB  5m ≥1023.99 GiB  15m ≥1023.99 GiB  1h ≥1023.99 GiB"
        );
        for written in [0, 1023, 1 << 20, (1 << 40) - 1, 1 << 40, u64::MAX] {
            assert_eq!(row(written).width(), 78, "{written}");
        }
    }

    /// A row with each field has 100 columns, for each length of the time of the run and for
    /// each value.
    #[test]
    fn a_row_with_the_field_of_the_run_has_the_same_width_for_each_time_and_each_value() {
        const DAY: u64 = 24 * 3600;
        for seconds in [1, 45, 60, 723, 3599, 13_500, 273_600, 100 * DAY, 9999 * DAY] {
            let run = Duration::from_secs(seconds);
            for written in [0, 1023, 1 << 20, (1 << 40) - 1, 1 << 40, u64::MAX] {
                let text = frame_of_two_readings(run, written, LIVE.form, 100);
                let row = text.lines().find(|line| line.starts_with("  written  1m"));
                let row = row.unwrap_or_else(|| panic!("no span in {text}"));
                assert_eq!(row.width(), 100, "{run:?} {written}: {row:?}");
            }
        }
    }

    /// One frame names its interval when the measured time differs from it by less
    /// than 1 %, and the measured time in each other condition.
    #[test]
    fn one_frame_names_its_interval_or_the_measured_time() {
        let millis = Duration::from_millis;
        let micros = Duration::from_micros;
        let cases = [
            (millis(1000), micros(1_000_100), "1s"),
            (millis(1000), millis(1009), "1s"),
            (millis(1000), millis(1010), "1010ms"),
            (millis(500), micros(500_100), "500ms"),
            (millis(1500), micros(1_500_900), "1500ms"),
            (millis(60_000), millis(60_300), "1m"),
            (millis(1000), millis(2000), "2s"),
        ];
        for (interval, measured, text) in cases {
            let frame = frame_of_two_readings(measured, 0, Form::Once { interval }, 80);
            let (_, time) = frame.rsplit_once(" B in ").expect("a time");
            assert_eq!(time.lines().next(), Some(text), "{interval:?} {measured:?}");
        }
    }

    /// An empty column has no value, and a column with the lowest glyph has one.
    #[test]
    fn a_column_with_no_reading_is_empty() {
        let mut view = View::of(&[quiet()]);
        view.now += 10 * STEP;
        let glyphs = view.disks(LIVE, 80, TALL);
        let chart = format!("{}{}", "▁".repeat(40), " ".repeat(10));
        for row in [
            format!("  write  {chart}         0 B/s"),
            format!("  read   {chart}         0 B/s"),
            format!("  writes in flight  {chart}    0"),
            format!("  reads in flight   {chart}    0"),
        ] {
            assert!(lines(&glyphs).contains(&&*row), "no {row:?} in {glyphs}");
        }
    }

    /// The error is above the disks, and it names its disk. The values stay.
    #[test]
    fn a_reading_that_fails_shows_a_red_error_and_the_last_numbers() {
        let view = View::of(&[busy()]).after_a_failure();
        let glyphs = view.disks(LIVE, 120, TALL);
        let blockdev::Error::ReadFile { path, .. } = unreadable() else {
            panic!("the error of a file");
        };
        let error = format!("nvme0: {}. Run: cat '{}'", unreadable(), path.display());
        let banner = glyphs.split("\n\n").next().expect("a banner");
        assert_eq!(banner.replace("\n  ", " "), error);
        assert!(glyphs.contains("   312.0 MiB/s\n"), "{glyphs}");
        let glyphs = view.disks(LIVE, 80, TALL);
        for row in &busy_block()[5..9] {
            assert!(lines(&glyphs).contains(row), "no {row:?} in {glyphs}");
        }
        let painted = view.painted(LIVE, 120, TALL);
        assert!(
            painted.starts_with(&format!("{RED}nvme0: cannot read ")),
            "{painted:?}"
        );
    }

    /// The status of the disk is at the end of the text, thus a cut loses it.
    #[test]
    fn the_banner_breaks_a_long_error_between_words_and_each_line_is_red() {
        let view = View::of(&[busy()]).after_a_smart_fault(refused_command);
        let banner = [
            "nvme0: cannot read the log page of /dev/nvme0: the controller refused the",
            "  command with the NVMe status 0x4002. Run: sudo dmesg",
        ];
        let glyphs = view.disks(LIVE, 80, TALL);
        assert_eq!(
            lines(&glyphs).get(..3),
            Some(&[banner[0], banner[1], ""][..])
        );
        let painted = view.painted(LIVE, 80, TALL);
        for (line, glyphs) in painted.lines().zip(banner) {
            assert!(line.starts_with(&format!("{RED}{glyphs}")), "{line:?}");
        }
    }

    #[test]
    fn a_counter_that_fails_gives_its_command_in_one_piece() {
        let mut view = View::of(&[busy()]);
        view.history.record(reading(vec![Poll {
            counters: Err(blockdev::Error::ReadFile {
                path: counter_file(),
                source: std::io::Error::from_raw_os_error(2),
            }),
            in_flight: None,
            health: Ok(health(43, 3, 0, 0)),
        }]));
        let file = counter_file();
        let file = file.display();
        let banner = |width| {
            let glyphs = view.disks(LIVE, width, TALL);
            glyphs
                .lines()
                .take_while(|line| !line.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            banner(80),
            [
                format!("nvme0: cannot read {file}: No such file or directory (os"),
                format!("  error 2). Run: cat '{file}'"),
            ]
        );
        // `Run: cat` fits after the sentence, and the whole command does not.
        assert_eq!(
            banner(60),
            [
                format!("nvme0: cannot read {file}: No such file"),
                "  or directory (os error 2).".to_owned(),
                format!("  Run: cat '{file}'"),
            ]
        );
    }

    /// The command names each disk of the screen, also after good values.
    #[test]
    fn a_disk_that_needs_root_after_good_values_names_each_disk() {
        let view = View::of(&[busy(), quiet()]).after_a_smart_fault(|| Fault::NeedsRoot);
        let glyphs = view.disks(LIVE, 80, TALL);
        let command = "Run: sudo \"$(command -v seessd)\" nvme0 nvme1";
        assert_eq!(
            lines(&glyphs).get(..3),
            Some(
                &[
                    format!("nvme0: SMART data needs root. {command}").as_str(),
                    &format!("nvme1: SMART data needs root. {command}"),
                    "",
                ][..]
            )
        );
    }

    /// The frame loses one kind of row at a time, and each disk loses it. While each disk
    /// is on the screen, no line gives the count of the rows that go away.
    ///
    /// At 80 columns, the field of the run is on a line of its own. At 100 columns, it is on
    /// the line of the spans, and the disk that needs root has one line less.
    #[test]
    fn a_low_terminal_loses_the_requests_in_flight_and_then_the_spans_and_then_disks() {
        let view = View::of(&[busy(), quiet(), without_root("nvme2")]);
        let is_of_requests = |line: &&str| line.contains(" in flight ");
        let is_of_spans = |line: &&str| line.contains("  15m ");
        let is_of_the_run = |line: &&str| line.contains("  8m 20s ");
        // The rows of the frame with all of its rows, with no requests in flight, and also
        // with no spans.
        for (width, [all, no_requests, no_spans]) in [(80, [37, 31, 19]), (100, [30, 24, 18])] {
            let tall = view.glyphs(LIVE, width, TALL);
            let mut rows = lines(&tall);
            assert_eq!(rows.len(), all, "{tall}");
            for height in (0..=all).rev() {
                let glyphs = view.glyphs(LIVE, width, height);
                let count = |is_of_kind: &dyn Fn(&&str) -> bool| {
                    glyphs.lines().filter(|line| is_of_kind(line)).count()
                };
                let shown = [
                    count(&is_of_requests),
                    count(&is_of_spans),
                    count(&is_of_the_run),
                    count(&|line| line.starts_with("nvme")),
                ];
                let expected = match height {
                    _ if height >= all => [6, 6, 6, 3],
                    _ if height >= no_requests => [0, 6, 6, 3],
                    _ if height >= no_spans => [0, 0, 0, 3],
                    16.. => [0, 0, 0, 2],
                    4.. => [0, 0, 0, 1],
                    _ => [0, 0, 0, 0],
                };
                assert_eq!(shown, expected, "{width}x{height}: {glyphs}");
                assert!(
                    glyphs.lines().count() <= height,
                    "{width}x{height}: {glyphs}"
                );
                // Each other row stays as it is.
                if height + 1 == all {
                    rows.retain(|line| !is_of_requests(line));
                }
                if height + 1 == no_requests {
                    rows.retain(|line| !is_of_spans(line) && !is_of_the_run(line));
                }
                if height >= no_spans {
                    assert_eq!(lines(&glyphs), rows, "{width}x{height}");
                }
            }
        }
    }

    /// A low terminal then loses whole disks from the bottom, and one line gives their
    /// count. The rows that went away before do not come back.
    #[test]
    fn a_low_terminal_loses_whole_disks_from_the_bottom() {
        let view = View::of(&[busy(), quiet(), without_root("nvme2")]);
        let (first, second) = (&busy_block()[..5], &quiet_block()[..5]);
        let all = view.disks(LIVE, 80, 19);
        assert_eq!(lines(&all).len(), 16);
        assert!(!all.contains("more disk"), "{all}");

        let two = [first, &[""], second, &["", "+1 more disk"]].concat();
        for height in [16, 18] {
            assert_eq!(lines(&view.disks(LIVE, 80, height)), two, "{height}");
        }
        let one = [first, &["", "+2 more disks"]].concat();
        for height in [10, 15] {
            assert_eq!(lines(&view.disks(LIVE, 80, height)), one, "{height}");
        }
    }

    /// The host and the count of the hidden disks stay before the end of the first disk.
    /// With no line of the first disk, it is one of the hidden disks.
    #[test]
    fn a_terminal_lower_than_one_disk_shows_the_start_of_the_first_disk() {
        let view = View::of(&[busy(), quiet()]);
        let [title, read, written, write, bottom, ..] = busy_block();
        let [dirty, writeback] = host_rows();
        let block = [title, read, written, write, bottom];
        for (height, rows) in [(8, 5), (5, 2), (4, 1)] {
            assert_eq!(
                lines(&view.glyphs(LIVE, 80, height)),
                [&[dirty, writeback], &block[..rows], &["+1 more disk"]].concat()
            );
        }
        assert_eq!(
            lines(&view.glyphs(LIVE, 80, 3)),
            [dirty, writeback, "+2 more disks"]
        );
        assert_eq!(lines(&view.glyphs(LIVE, 80, 2)), [dirty, writeback]);
        assert_eq!(view.glyphs(LIVE, 80, 1), dirty);
        assert_eq!(view.glyphs(LIVE, 80, 0), "");

        let one = View::of(&[busy()]);
        assert_eq!(lines(&one.glyphs(LIVE, 80, 3)), [dirty, writeback, title]);
        assert_eq!(lines(&one.glyphs(LIVE, 80, 2)), [dirty, writeback]);
    }

    /// The first line of the banner is the most important line of a very low terminal.
    #[test]
    fn a_very_low_terminal_with_an_error_keeps_the_error_and_then_the_host() {
        let view = View::of(&[busy(), quiet()]).after_a_failure();
        let starts = |height| {
            let glyphs = view.glyphs(LIVE, 80, height);
            let start = |line: &str| line.trim_start().chars().take(9).collect();
            glyphs.lines().map(start).collect::<Vec<String>>()
        };
        let frame = [
            "nvme0: ca",
            "host   Di",
            "Writeback",
            "nvme0  Sa",
            "read     ",
        ];
        assert_eq!(starts(6), [&frame[..], &["+1 more d"]].concat());
        assert_eq!(starts(5), [&frame[..4], &["+1 more d"]].concat());
        assert_eq!(starts(4), [&frame[..3], &["+2 more d"]].concat());
        for height in [3, 2, 1] {
            assert_eq!(starts(height), frame[..height]);
        }
    }

    /// The empty lines go away first. The banner then keeps each line that fits above
    /// the first block and the count of the hidden disks.
    #[test]
    fn a_low_terminal_keeps_each_line_of_the_banner_that_fits() {
        let first = [
            "nvme0: cannot read the log page of /dev/nvme0: the controller refused the",
            "  command with the NVMe status 0x4002. Run: sudo dmesg",
        ];
        let second = [
            "nvme1: cannot read the log page of /dev/nvme0: the controller refused the",
            "  command with the NVMe status 0x4002. Run: sudo dmesg",
        ];

        let view = View::of(&[busy()]).after_a_smart_fault(refused_command);
        let tall = view.disks(LIVE, 80, TALL);
        // The two lines of the banner and the empty line are before the block.
        let block: Vec<&str> = tall.lines().skip(3).take(5).collect();
        assert_eq!(tall.lines().count(), 3 + 11, "{tall}");
        assert_eq!(
            lines(&view.disks(LIVE, 80, 9)),
            [&first[..], &block].concat()
        );
        assert_eq!(
            lines(&view.disks(LIVE, 80, 8)),
            [&first[..1], &block].concat()
        );

        let view = View::of(&[busy(), quiet()]).after_a_smart_fault(refused_command);
        let tall = view.disks(LIVE, 80, TALL);
        // The four lines of the banner and the empty line are before the first block.
        let block: Vec<&str> = tall.lines().skip(5).take(5).collect();
        assert_eq!(
            lines(&view.disks(LIVE, 80, 13)),
            [&first[..], &second, &block, &["+1 more disk"]].concat()
        );
        // The count of the hidden disks takes a row from the banner, not from the block.
        assert_eq!(
            lines(&view.disks(LIVE, 80, 11)),
            [&first[..], &second[..1], &block, &["+1 more disk"]].concat()
        );
    }

    #[test]
    fn no_frame_is_larger_than_the_terminal() {
        let views = [
            View::of(&[busy(), quiet(), without_root("nvme2")]),
            View::of(&[busy(), quiet()]).after_a_failure(),
            View::of(&[without_block_device(), busy()]),
            View::of(&[busy(), quiet()]).after_a_smart_fault(|| Fault::NeedsRoot),
        ];
        for view in views {
            for (width, height) in (0..130).flat_map(|width| [(width, TALL), (width, width / 5)]) {
                let glyphs = view.glyphs(LIVE, width, height);
                let widest = glyphs.lines().map(UnicodeWidthStr::width).max();
                assert!(widest.unwrap_or_default() <= width, "{width}: {glyphs}");
                assert!(glyphs.lines().count() <= height, "{height}: {glyphs}");
            }
        }
    }

    /// A value with more digits moves no column.
    #[test]
    fn the_sparkline_has_the_same_width_for_each_value() {
        let width_with = |mebibytes: u64| {
            let glyphs = View::of(&[Load {
                mebibytes: vec![(mebibytes, 1); 40],
                ..quiet()
            }])
            .disks(LIVE, 100, TALL);
            let counts: Vec<usize> = glyphs
                .lines()
                .map(|line| line.chars().filter(|glyph| is_bar(*glyph)).count())
                .filter(|count| *count > 0)
                .collect();
            let widest = glyphs.lines().map(UnicodeWidthStr::width).max();
            (counts, widest)
        };
        assert_eq!(width_with(0).0.len(), 4);
        for mebibytes in [1, 1023, 1024 * 1023 + 1023, 1 << 32] {
            assert_eq!(width_with(mebibytes), width_with(0), "{mebibytes}");
        }
    }
}

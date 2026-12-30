//! The frame of the live view, as text.
//!
//! [`frame`] is a pure function: the history, the time, and the size of the terminal
//! come from the caller.
//!
//! ```text
//! dca · draining                             1:32:23 PM
//!
//!  Dirty             512 MiB  (sparkline)
//!  Writeback          10 MiB  (sparkline)
//!  Time to drain          3s  (sparkline)  trend 2s
//!  nvme0n1 reads           0  (sparkline)
//!  nvme0n1 writes         16  (sparkline)
//!
//!  write 138 MiB/s · read 0 B/s · limits 2 GiB and 8 GiB · ...
//! ```
//!
//! Each sparkline has the same width, and the width does not change with a value.
//! Thus each column covers the same time in each row, and it stays in place from one
//! frame to the next.

use std::time::{Duration, Instant};

use colored::Colorize;
use sparkline::Scale;
use textfit::{pad_right, truncate_to_budget};
use unicode_width::UnicodeWidthStr;

use crate::estimate::{Estimate, Trend, Writers};
use crate::history::{Cell, Columns, History};
use crate::report::{drain_time, rate, size, state_name, trend_name};

/// The label of the row of the dirty bytes.
pub const DIRTY: &str = meminfo::Key::Dirty.name();

/// The label of the row of the writeback bytes.
pub const WRITEBACK: &str = meminfo::Key::Writeback.name();

/// The label of the row of the time to drain.
pub const TIME_TO_DRAIN: &str = "Time to drain";

/// The text between two parts of the header or of the footer.
const SEPARATOR: &str = " · ";

/// The text between the value, the sparkline, and the trend of a row.
const GAP: &str = "  ";

/// The columns of the widest value that is usual, `1023.9 MiB`.
const VALUE_WIDTH: usize = 10;

/// The columns of the widest trend: `trend growing`, and also `trend 23h 59m`.
const NOTE_WIDTH: usize = 13;

/// The smallest count of columns of a sparkline. A shorter one shows no shape.
const MIN_SPARKLINE_WIDTH: usize = 8;

/// The rows of the frame for one device: its reads and its writes.
const ROWS_PER_DEVICE: usize = 2;

/// The glyph of a column with no reading.
const NO_READING: char = ' ';

/// The glyph of a column in which the disk had to write, but did not. It is not a
/// bar, as the mark of a lost probe in `krt`.
pub const STALLED: char = '╳';

/// The size of the area that a frame can use, in cells of the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// The count of the columns.
    pub width: usize,
    /// The count of the rows.
    pub height: usize,
}

/// The frame of `history` at `now`, with the local time `clock` at the right edge of
/// its header.
///
/// No line is wider than the terminal, and the frame is not higher than it. The
/// last line has no newline, because a newline there moves the screen of a full
/// terminal. [`fit`] gives the rows that a low terminal loses.
pub fn frame(history: &History, now: Instant, clock: &str, size: Size) -> String {
    let width = size.width;
    let estimate = history.newest();
    let mut rows = rows(history, now, width).into_iter();
    let parts = Parts {
        header: header(estimate, clock, width),
        banner: history
            .error()
            .map(|error| banner(error, width))
            .unwrap_or_default(),
        host: rows.by_ref().take(3).collect(),
        devices: rows.collect(),
        footer: footer(estimate, history.window(), width),
    };
    fit(parts, size).join("\n")
}

/// The parts of a frame, each one as its lines.
struct Parts {
    /// The state and the local time.
    header: String,
    /// The error of the last reading, or no line.
    banner: Vec<String>,
    /// The rows of the whole host.
    host: Vec<String>,
    /// The rows of the devices, [`ROWS_PER_DEVICE`] for each one.
    devices: Vec<String>,
    /// The rates, the limits, and the window.
    footer: Vec<String>,
}

/// The lines of a frame in a terminal of the size `terminal`.
///
/// A low terminal loses the rows of the last devices first, and one line gives their
/// count. If no row stays for that line, the footer, the empty lines, and all but the
/// first line of the banner go away too. If the header and the rows of the host then
/// need each row, the banner goes away. Below that, the terminal shows the first lines.
fn fit(parts: Parts, terminal: Size) -> Vec<String> {
    let Size { width, height } = terminal;
    let Parts {
        header,
        mut banner,
        host,
        devices,
        footer,
    } = parts;
    let empty_lines = if banner.is_empty() { 2 } else { 3 };
    let without_devices = 1 + banner.len() + host.len() + footer.len() + empty_lines;

    let mut lines = vec![header];
    let mut bottom = Vec::new();
    if height > without_devices {
        lines.push(String::new());
        if !banner.is_empty() {
            banner.push(String::new());
        }
        bottom.push(String::new());
        bottom.extend(footer);
    } else if height > 1 + host.len() {
        banner.truncate(1);
    } else {
        banner.clear();
    }
    lines.extend(banner);
    lines.extend(host);
    let room = height.saturating_sub(lines.len() + bottom.len());
    lines.extend(device_lines(devices, room, width));
    lines.extend(bottom);
    lines.truncate(height);
    lines
}

/// The rows of the devices that fit in `room` lines, and the count of the others.
fn device_lines(mut rows: Vec<String>, room: usize, width: usize) -> Vec<String> {
    if rows.len() <= room {
        return rows;
    }
    let shown = room.saturating_sub(1) / ROWS_PER_DEVICE;
    let hidden = rows.len() / ROWS_PER_DEVICE - shown;
    rows.truncate(shown * ROWS_PER_DEVICE);
    let noun = if hidden == 1 { "device" } else { "devices" };
    rows.push(truncate_to_budget(
        &format!(" +{hidden} more {noun}"),
        width,
    ));
    rows
}

/// The state on the left, and `clock` on the right. When writers wait, a red text
/// after the state says so. A narrow terminal loses the clock first.
fn header(estimate: &Estimate, clock: &str, width: usize) -> String {
    let warning = match estimate.writers {
        Writers::Run => None,
        Writers::Paused(None) => Some("writers wait".to_owned()),
        Writers::Paused(Some(time)) => Some(format!(
            "writers wait{SEPARATOR}{} until writes resume",
            durations::elapsed(time)
        )),
    };
    let state = format!("dca{SEPARATOR}{}", state_name(estimate.state));
    let mut plain = truncate_to_budget(&state, width);
    let mut painted = plain.clone();
    if let Some(warning) = warning {
        let warning = truncate_to_budget(
            &warning,
            width.saturating_sub(plain.width() + SEPARATOR.width()),
        );
        if !warning.is_empty() {
            painted = format!("{plain}{SEPARATOR}{}", warning.red());
            plain = format!("{plain}{SEPARATOR}{warning}");
        }
    }
    let used = plain.width() + clock.width();
    if used + GAP.width() <= width {
        painted.push_str(&" ".repeat(width - used));
        painted.push_str(clock);
    }
    painted
}

/// The lines of `error` that hold text, in red.
fn banner(error: &str, width: usize) -> Vec<String> {
    error
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            truncate_to_budget(&format!(" {line}"), width)
                .red()
                .to_string()
        })
        .collect()
}

/// The rates, the limits, and the length of the window. A narrow terminal gets them
/// on more than one line, thus it loses none of them.
fn footer(estimate: &Estimate, window: Duration, width: usize) -> Vec<String> {
    let limits = estimate.limits;
    let parts = [
        format!("write {}", rate(estimate.write_rate)),
        format!("read {}", rate(estimate.read_rate)),
        format!(
            "limits {} and {}",
            size(limits.background),
            size(limits.hard)
        ),
        format!("writers wait above {}", size(limits.freerun_ceiling)),
        durations::write(window),
    ];
    let mut lines: Vec<String> = Vec::new();
    for part in parts {
        let longer = lines
            .last()
            .map(|line| format!("{line}{SEPARATOR}{part}"))
            .filter(|line| line.width() <= width);
        if let Some(longer) = longer {
            lines.pop();
            lines.push(longer);
        } else {
            lines.push(format!(" {part}"));
        }
    }
    lines
        .iter()
        .map(|line| truncate_to_budget(line, width))
        .collect()
}

/// The label, the value of now, and the trend of one row.
struct Row {
    label: String,
    value: String,
    note: String,
}

impl Row {
    /// A row with no trend.
    fn new(label: impl Into<String>, value: String) -> Self {
        Self {
            label: label.into(),
            value,
            note: String::new(),
        }
    }
}

/// The three rows of the host, and then the rows of each device.
fn rows(history: &History, now: Instant, width: usize) -> Vec<String> {
    let estimate = history.newest();
    let mut rows = vec![
        Row::new(DIRTY, size(estimate.dirty)),
        Row::new(WRITEBACK, size(estimate.writeback)),
        Row {
            note: format!("trend {}", trend(estimate.trend)),
            ..Row::new(
                TIME_TO_DRAIN,
                drain_time(estimate.state).map_or_else(|| "none".to_owned(), durations::elapsed),
            )
        },
    ];
    for device in &estimate.devices {
        let name = &device.name;
        rows.push(Row::new(
            format!("{name} reads"),
            device.reads_in_flight.to_string(),
        ));
        rows.push(Row::new(
            format!("{name} writes"),
            device.writes_in_flight.to_string(),
        ));
    }

    let widest = |text: fn(&Row) -> &str| rows.iter().map(|row| text(row).width()).max();
    let label_width = widest(|row| &row.label).unwrap_or_default();
    let value_width = widest(|row| &row.value)
        .unwrap_or_default()
        .max(VALUE_WIDTH);
    // The two single columns are the space before the label and the space after it.
    let numbers_width = 1 + label_width + 1 + value_width;
    let sparkline_width = width
        .checked_sub(numbers_width + GAP.width() + GAP.width() + NOTE_WIDTH)
        .filter(|width| *width >= MIN_SPARKLINE_WIDTH);
    let cells = sparkline_width.map(|count| {
        let columns = history.columns(now, count);
        cells_of_each_row(&columns, estimate.devices.len())
    });

    let mut pictures = cells.unwrap_or_default().into_iter();
    rows.iter()
        .map(|row| {
            let label = pad_right(&row.label, label_width);
            let numbers = format!(" {label} {:>value_width$}", row.value);
            let note = if row.note.is_empty() {
                String::new()
            } else {
                format!("{GAP}{}", row.note)
            };
            match pictures.next() {
                Some(cells) => format!("{numbers}{GAP}{}{note}", sparkline(&cells)),
                None => truncate_to_budget(&format!("{numbers}{note}"), width),
            }
        })
        .collect()
}

/// The cells of each row, in the order of [`rows`].
fn cells_of_each_row(columns: &Columns<'_>, devices: usize) -> Vec<Vec<Cell>> {
    let mut cells = vec![
        columns.dirty(),
        columns.writeback(),
        columns.time_to_drain(),
    ];
    for index in 0..devices {
        cells.push(columns.reads(index));
        cells.push(columns.writes(index));
    }
    cells
}

/// The time to drain at the trend, or the name of a trend that has no such time.
fn trend(trend: Trend) -> String {
    match trend {
        Trend::Falling(time) => durations::elapsed(time),
        Trend::Steady | Trend::Growing => trend_name(trend).to_owned(),
    }
}

/// The sparkline of `cells`, with one glyph for each cell.
///
/// The scale starts at 0. A scale from the smallest value makes a steady backlog
/// with small changes look like large changes.
fn sparkline(cells: &[Cell]) -> String {
    let values: Vec<f64> = cells
        .iter()
        .map(|cell| match cell {
            Cell::Level(value) | Cell::AboveCeiling(value) => *value,
            Cell::Empty | Cell::Stalled => f64::NAN,
        })
        .collect();
    let scale = Scale::from_zero(&values);
    let is_red = |cell: &Cell| matches!(cell, Cell::AboveCeiling(_));
    cells
        .chunk_by(|left, right| is_red(left) == is_red(right))
        .map(|run| {
            let glyphs: String = run
                .iter()
                .map(|cell| match cell {
                    Cell::Empty => NO_READING,
                    Cell::Stalled => STALLED,
                    Cell::Level(value) | Cell::AboveCeiling(value) => scale.glyph(*value),
                })
                .collect();
            if run.iter().any(is_red) {
                glyphs.red().to_string()
            } else {
                glyphs
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use blockdev::{InFlight, Transferred};

    use super::*;
    use crate::reader::{self, Device, Reading};
    use crate::sources::Thresholds;

    /// The bytes of one page of the readings here.
    const PAGE: u64 = 4096;

    /// The bytes of 1 MiB.
    const MIB: u64 = 1 << 20;

    /// The bytes of 1 GiB.
    const GIB: u64 = 1 << 30;

    /// The local time of each frame here.
    const CLOCK: &str = "1:32:23 PM";

    /// The start of the codes of red text.
    const RED: &str = "\x1b[31m";

    /// The end of the codes of each text.
    const RESET: &str = "\x1b[0m";

    /// The file that the failed readings here name.
    fn stat_path() -> String {
        format!("{}/sda/stat", blockdev::PATH)
    }

    /// The first line of the error of such a reading.
    fn unreadable() -> String {
        format!("cannot read {}: the disk went away", stat_path())
    }

    /// A height that fits each frame here.
    const TALL: usize = 60;

    /// One reading of the disks `names`. The limits are 2 GiB and 8 GiB, thus the
    /// freerun ceiling is 5 GiB.
    #[derive(Clone, Copy)]
    struct Moment {
        /// The dirty bytes.
        dirty: u64,
        /// The writeback bytes.
        writeback: u64,
        /// The bytes that each disk wrote since its start.
        written: u64,
        /// The writes in flight of each disk.
        writes: u64,
    }

    impl Moment {
        /// The reading of this moment.
        fn reading(self, names: &[&str]) -> Reading {
            Reading {
                dirty: self.dirty,
                writeback: self.writeback,
                thresholds: Thresholds {
                    background: 2 * GIB / PAGE,
                    hard: 8 * GIB / PAGE,
                },
                page_size: PAGE,
                devices: names
                    .iter()
                    .map(|name| Device {
                        name: (*name).to_owned(),
                        transferred: Transferred {
                            read: 0,
                            written: self.written,
                        },
                        in_flight: InFlight {
                            reads: 0,
                            writes: self.writes,
                        },
                    })
                    .collect(),
            }
        }
    }

    /// A history, and the time at which its frame is drawn.
    struct View {
        history: History,
        now: Instant,
    }

    impl View {
        /// The view of `moments`, which are 1 s apart. The first one gives only the
        /// start of the rates. The window has one second for each other moment, thus
        /// a sparkline with as many columns shows one moment in each column.
        fn of(names: &[&str], moments: &[Moment]) -> Self {
            let start = Instant::now();
            let mut timed = (0..)
                .map(|second| start + Duration::from_secs(second))
                .zip(moments.iter().map(|moment| moment.reading(names)));
            let seconds = u64::try_from(moments.len()).expect("a small count") - 1;
            let window = Duration::from_secs(seconds);
            let first = timed.next().expect("a first moment");
            let second = timed.next().expect("a second moment");
            let mut history = History::new(window, first, second);
            for (at, reading) in timed {
                history.record(at, Ok(reading));
            }
            Self {
                history,
                now: start + window + Duration::from_millis(500),
            }
        }

        /// The view of a host with the disks `names` and no backlog.
        fn quiet(names: &[&str]) -> Self {
            Self::of(names, &[moment(0, 0); 11])
        }

        /// The same view after a reading that failed.
        fn with_error(mut self) -> Self {
            let error = reader::Error::Read {
                path: stat_path().into(),
                program: "cat",
                source: std::io::Error::other("the disk went away"),
            };
            self.history.record(self.now, Err(error));
            self
        }

        /// The frame with its colors.
        fn painted(&self, width: usize, height: usize) -> String {
            testcolor::with_forced_ansi(|| {
                frame(&self.history, self.now, CLOCK, Size { width, height })
            })
        }

        /// The frame without its colors.
        fn glyphs(&self, width: usize, height: usize) -> String {
            testcolor::strip_ansi(&self.painted(width, height))
        }
    }

    /// A moment with `dirty` bytes, `written` bytes for each disk, and no request.
    fn moment(dirty: u64, written: u64) -> Moment {
        Moment {
            dirty,
            writeback: 0,
            written,
            writes: 0,
        }
    }

    /// A backlog that goes to 2 GiB and then decreases, on a disk that writes 138 MiB
    /// each second.
    fn draining() -> View {
        let mut moments = vec![moment(0, 0)];
        for (second, dirty) in (1..).zip([256, 512, 1024, 2048, 1792, 1536, 1280, 1024, 768, 512]) {
            moments.push(Moment {
                dirty: dirty * MIB,
                writeback: 10 * MIB,
                written: second * 138 * MIB,
                writes: dirty / 32,
            });
        }
        View::of(&["nvme0n1"], &moments)
    }

    /// A backlog that goes above the freerun ceiling, on two disks that each write
    /// 512 MiB each second. Each count of GiB stays for 3 s.
    fn writers_that_wait() -> View {
        let mut moments = vec![moment(0, 0)];
        let gibibytes = [1, 2, 3, 6, 5, 4, 3, 4, 5, 6, 7];
        for (second, dirty) in (1..).zip(gibibytes.iter().flat_map(|dirty| [dirty; 3])) {
            moments.push(Moment {
                writes: *dirty,
                ..moment(dirty * GIB, second * 512 * MIB)
            });
        }
        View::of(&["sda", "sdb"], &moments)
    }

    /// The text of `painted` that is red.
    fn red(painted: &str) -> Vec<&str> {
        painted
            .split(RED)
            .skip(1)
            .map(|rest| rest.split(RESET).next().unwrap_or_default())
            .collect()
    }

    #[test]
    fn the_frame_of_a_backlog_that_drains() {
        const COLUMNS: usize = 53;
        assert_eq!(
            draining().glyphs(COLUMNS, TALL),
            "\
dca · draining                             1:32:23 PM

 Dirty             512 MiB  ▁▂▄▇▇▆▅▄▃▂
 Writeback          10 MiB  ▇▇▇▇▇▇▇▇▇▇
 Time to drain          3s  ▁▂▄▇▇▆▅▄▃▂  trend 2s
 nvme0n1 reads           0  ▁▁▁▁▁▁▁▁▁▁
 nvme0n1 writes         16  ▁▂▄▇▇▆▅▄▃▂

 write 138 MiB/s · read 0 B/s
 limits 2 GiB and 8 GiB · writers wait above 5 GiB
 10s"
        );
    }

    #[test]
    fn the_frame_of_two_devices_and_writers_that_wait() {
        const COLUMNS: usize = 75;
        assert_eq!(
            writers_that_wait().glyphs(COLUMNS, TALL),
            "\
dca · draining · writers wait · 2s until writes resume           1:32:23 PM

 Dirty              7 GiB  ▂▂▂▃▃▃▄▄▄▇▇▇▆▆▆▅▅▅▄▄▄▅▅▅▆▆▆▇▇▇▇▇▇
 Writeback            0 B  ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁
 Time to drain         7s  ▂▂▂▃▃▃▄▄▄▇▇▇▆▆▆▅▅▅▄▄▄▅▅▅▆▆▆▇▇▇▇▇▇  trend growing
 sda reads              0  ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁
 sda writes             7  ▂▂▂▃▃▃▄▄▄▇▇▇▆▆▆▅▅▅▄▄▄▅▅▅▆▆▆▇▇▇▇▇▇
 sdb reads              0  ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁
 sdb writes             7  ▂▂▂▃▃▃▄▄▄▇▇▇▆▆▆▅▅▅▄▄▄▅▅▅▆▆▆▇▇▇▇▇▇

 write 1 GiB/s · read 0 B/s · limits 2 GiB and 8 GiB
 writers wait above 5 GiB · 33s"
        );
    }

    #[test]
    fn the_frame_of_a_host_with_no_backlog() {
        const COLUMNS: usize = 52;
        assert_eq!(
            View::quiet(&["sda"]).glyphs(COLUMNS, TALL),
            "\
dca · clear                               1:32:23 PM

 Dirty                0 B  ▁▁▁▁▁▁▁▁▁▁
 Writeback            0 B  ▁▁▁▁▁▁▁▁▁▁
 Time to drain         0s  ▁▁▁▁▁▁▁▁▁▁  trend steady
 sda reads              0  ▁▁▁▁▁▁▁▁▁▁
 sda writes             0  ▁▁▁▁▁▁▁▁▁▁

 write 0 B/s · read 0 B/s · limits 2 GiB and 8 GiB
 writers wait above 5 GiB · 10s"
        );
    }

    #[test]
    fn the_frame_of_a_backlog_that_the_kernel_holds() {
        const COLUMNS: usize = 52;
        assert_eq!(
            View::of(&["sda"], &[moment(MIB, 0); 11]).glyphs(COLUMNS, TALL),
            "\
dca · held                                1:32:23 PM

 Dirty              1 MiB  ▇▇▇▇▇▇▇▇▇▇
 Writeback            0 B  ▁▁▁▁▁▁▁▁▁▁
 Time to drain       none  ▁▁▁▁▁▁▁▁▁▁  trend steady
 sda reads              0  ▁▁▁▁▁▁▁▁▁▁
 sda writes             0  ▁▁▁▁▁▁▁▁▁▁

 write 0 B/s · read 0 B/s · limits 2 GiB and 8 GiB
 writers wait above 5 GiB · 10s"
        );
    }

    /// The disk writes nothing. The kernel holds 1 GiB, but it must write 3 GiB.
    fn stalled() -> View {
        let moments = [1, 1, 1, 1, 1, 3, 3, 3, 6, 6, 6].map(|dirty| moment(dirty * GIB, 0));
        View::of(&["sda"], &moments)
    }

    #[test]
    fn the_frame_of_a_disk_that_must_write_but_does_not() {
        const COLUMNS: usize = 52;
        assert_eq!(
            stalled().glyphs(COLUMNS, TALL),
            "\
dca · stalled · writers wait              1:32:23 PM

 Dirty              6 GiB  ▂▂▂▂▄▄▄▇▇▇
 Writeback            0 B  ▁▁▁▁▁▁▁▁▁▁
 Time to drain       none  ▁▁▁▁╳╳╳╳╳╳  trend growing
 sda reads              0  ▁▁▁▁▁▁▁▁▁▁
 sda writes             0  ▁▁▁▁▁▁▁▁▁▁

 write 0 B/s · read 0 B/s · limits 2 GiB and 8 GiB
 writers wait above 5 GiB · 10s"
        );
    }

    #[test]
    fn a_wide_terminal_gives_the_footer_one_line() {
        const COLUMNS: usize = 100;
        let frame = draining().glyphs(COLUMNS, TALL);
        assert_eq!(
            frame.lines().last(),
            Some(
                " write 138 MiB/s · read 0 B/s · limits 2 GiB and 8 GiB · writers wait above 5 GiB \
                 · 10s"
            )
        );
        assert_eq!(frame.lines().count(), 9, "{frame}");
        assert!(!frame.ends_with('\n'), "a last newline moves the screen");
    }

    #[test]
    fn only_the_warning_and_the_columns_above_the_ceiling_are_red() {
        let painted = writers_that_wait().painted(75, TALL);
        assert_eq!(
            red(&painted),
            ["writers wait · 2s until writes resume", "▇▇▇", "▇▇▇▇▇▇"],
            "{painted:?}"
        );
        for line in ["▇▇▇\x1b[0m▆▆▆", "▆▆▆\x1b[31m▇▇▇▇▇▇\x1b[0m\n"] {
            assert!(painted.contains(line), "no {line:?} in {painted:?}");
        }
        assert_eq!(red(&draining().painted(53, TALL)), [""; 0]);
    }

    #[test]
    fn a_failed_reading_shows_a_banner_above_the_last_good_rows() {
        let good = draining().glyphs(80, TALL);
        let view = draining().with_error();
        let failed = view.glyphs(80, TALL);
        let banner = [
            &format!(" {}", unreadable()),
            " Make sure that /proc and /sys are mounted, and that this command works:",
            &format!(" cat '{}'", stat_path()),
            " If a disk went away during the run, run dca again.",
        ]
        .join("\n");
        let (header, rows) = good.split_once("\n\n").expect("a header");
        assert_eq!(failed, format!("{header}\n\n{banner}\n\n{rows}"));

        let painted = view.painted(80, TALL);
        let red = red(&painted);
        assert_eq!(red.len(), 4, "{painted:?}");
        assert_eq!(
            red.first().copied(),
            Some(format!(" {}", unreadable()).as_str())
        );
    }

    /// The lines of the frame of `view` in a wide terminal with `height` rows.
    fn lines(view: &View, height: usize) -> Vec<String> {
        view.glyphs(100, height)
            .lines()
            .map(ToOwned::to_owned)
            .collect()
    }

    /// The first word or the first two words of each line of `lines`, without the
    /// values.
    fn labels(lines: &[String]) -> Vec<&str> {
        lines
            .iter()
            .map(|line| line.split("  ").next().unwrap_or_default().trim())
            .collect()
    }

    /// Four disks need 15 rows: a header, 3 rows, 8 rows of the disks, a footer, and
    /// 2 empty rows.
    #[test]
    fn a_low_terminal_loses_the_rows_of_the_last_devices() {
        let view = View::quiet(&["sda", "sdb", "sdc", "sdd"]);
        let all = lines(&view, 15);
        assert_eq!(all.len(), 15);
        assert_eq!(lines(&view, TALL), all);

        let label = |height: usize| {
            let lines = lines(&view, height);
            assert!(lines.len() <= height, "{height}: {lines:?}");
            // The footer stays complete.
            assert_eq!(lines.last(), all.last());
            labels(lines.get(5..).unwrap_or_default())
                .into_iter()
                .take_while(|label| !label.is_empty())
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        };
        let sda = ["sda reads", "sda writes"];
        let sdb = ["sdb reads", "sdb writes"];
        let sdc = ["sdc reads", "sdc writes"];
        assert_eq!(
            label(14),
            [&sda[..], &sdb, &sdc, &["+1 more device"]].concat()
        );
        assert_eq!(label(13), [&sda[..], &sdb, &["+2 more devices"]].concat());
        assert_eq!(label(12), [&sda[..], &sdb, &["+2 more devices"]].concat());
        assert_eq!(label(10), [&sda[..], &["+3 more devices"]].concat());
        assert_eq!(label(9), ["+4 more devices"]);
        assert_eq!(label(8), ["+4 more devices"]);
    }

    /// Below 8 rows, no row stays for the devices. The footer and the empty rows then
    /// go away, because the header and the first three rows must stay.
    #[test]
    fn a_very_low_terminal_keeps_the_header_and_the_first_three_rows() {
        let view = View::quiet(&["sda", "sdb", "sdc", "sdd"]);
        let first = ["dca · clear", "Dirty", "Writeback", "Time to drain"];
        let label = |height: usize| {
            labels(&lines(&view, height))
                .into_iter()
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            label(7),
            [&first[..], &["sda reads", "sda writes", "+3 more devices"]].concat()
        );
        assert_eq!(label(5), [&first[..], &["+4 more devices"]].concat());
        assert_eq!(label(4), first);
        assert_eq!(label(2), ["dca · clear", "Dirty"]);
        assert_eq!(label(0), [""; 0]);
    }

    /// The banner takes its rows from the devices, and then it keeps only the error.
    #[test]
    fn a_banner_in_a_low_terminal_keeps_the_first_three_rows() {
        let view = View::quiet(&["sda", "sdb"]).with_error();
        // A header, 4 rows of the banner, 3 rows, 4 rows of the disks, a footer, and
        // 3 empty rows.
        assert_eq!(lines(&view, TALL).len(), 16);
        let low = lines(&view, 15);
        assert_eq!(low.len(), 15);
        assert_eq!(low.get(12).map(String::as_str), Some(" +1 more device"));

        let lowest = lines(&view, 6);
        assert_eq!(
            labels(&lowest),
            [
                "dca · clear",
                unreadable().as_str(),
                "Dirty",
                "Writeback",
                "Time to drain",
                "+2 more devices"
            ]
        );
    }

    /// The banner needs a fifth row, because the header and the first three rows must
    /// stay (decision D-930-1).
    #[test]
    fn a_banner_never_takes_the_place_of_the_first_three_rows() {
        let good = View::quiet(&["sda", "sdb"]);
        let failed = View::quiet(&["sda", "sdb"]).with_error();
        for height in 0..=4 {
            assert_eq!(lines(&failed, height), lines(&good, height), "{height}");
        }
        assert_eq!(
            labels(&lines(&failed, 5)),
            [
                "dca · clear",
                unreadable().as_str(),
                "Dirty",
                "Writeback",
                "Time to drain",
            ]
        );
    }

    /// A terminal that is too narrow for a sparkline of 8 columns shows only the
    /// values.
    #[test]
    fn a_narrow_terminal_loses_the_sparklines_before_the_values() {
        let row = |width: usize| {
            draining()
                .glyphs(width, TALL)
                .lines()
                .nth(4)
                .expect("the row of the time to drain")
                .to_owned()
        };
        assert_eq!(row(51), " Time to drain          3s  ▂▄▇▇▆▄▃▂  trend 2s");
        assert_eq!(row(50), " Time to drain          3s  trend 2s");
        assert_eq!(row(30), " Time to drain          3s  t…");
        assert_eq!(row(10), " Time to …");
    }

    #[test]
    fn no_line_is_wider_than_the_terminal() {
        let views = [
            draining(),
            stalled(),
            writers_that_wait(),
            writers_that_wait().with_error(),
            View::quiet(&["disque-é-日本語"]).with_error(),
        ];
        for view in &views {
            for width in 0..=110 {
                let frame = view.glyphs(width, TALL);
                let widest = frame.lines().map(UnicodeWidthStr::width).max();
                assert!(widest <= Some(width), "{width}: {frame}");
                assert!(width < 3 || frame.starts_with("dc"), "{width}: {frame}");
            }
        }
    }

    /// The count of the hidden devices is a line too. The terminal wraps a line that
    /// is too wide, and the frame is then higher than the terminal.
    #[test]
    fn the_count_of_the_hidden_devices_is_not_wider_than_the_terminal() {
        let view = View::quiet(&["sda", "sdb", "sdc", "sdd"]);
        for width in 0..=30 {
            for height in 0..=15 {
                let frame = view.glyphs(width, height);
                let widest = frame.lines().map(UnicodeWidthStr::width).max();
                assert!(widest <= Some(width), "{width} x {height}: {frame}");
            }
        }
        let lines = |width: usize| view.glyphs(width, 5);
        assert_eq!(lines(16).lines().last(), Some(" +4 more devices"));
        assert_eq!(lines(10).lines().last(), Some(" +4 more …"));
    }

    #[test]
    fn no_frame_is_higher_than_the_terminal() {
        for view in [writers_that_wait(), writers_that_wait().with_error()] {
            for height in 0..=30 {
                for width in [20, 60, 100] {
                    let frame = view.glyphs(width, height);
                    assert!(frame.lines().count() <= height, "{height}: {frame}");
                    assert_eq!(frame.is_empty(), height == 0);
                }
            }
        }
    }

    /// The count of a device can be larger than each count that a disk gives.
    #[test]
    fn the_largest_values_cause_no_panic() {
        let most = Moment {
            dirty: u64::MAX,
            writeback: u64::MAX,
            written: u64::MAX,
            writes: u64::MAX,
        };
        let view = View::of(&["sda"], &[moment(0, 0), most, most]);
        for width in 0..=110 {
            let frame = view.glyphs(width, TALL);
            let widest = frame.lines().map(UnicodeWidthStr::width).max();
            assert!(widest <= Some(width), "{width}: {frame}");
        }
    }
}

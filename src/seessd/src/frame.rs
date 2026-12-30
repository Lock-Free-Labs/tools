//! One frame, as text.
//!
//! [`frame`] is a pure function: the history, the time, and the size of the terminal
//! come from the caller.
//!
//! ```text
//! nvme0  Samsung SSD 990 PRO 4TB   41 °C   spare 100 % (threshold 10 %)   used 7 %
//!   read      95,132,873,178,112 B    86.52 TiB
//!   written  100,606,314,412,544 B    91.50 TiB
//!   write  (sparkline)   312.4 MiB/s   41.20 GiB in 15m
//!   read   (sparkline)     3.1 MiB/s  430.08 MiB in 15m
//! ```
//!
//! Each sparkline has the same width, and the width does not change with a value.
//! Thus each column covers the same time in each row, and it stays in place from one
//! frame to the next.

use std::time::{Duration, Instant};

use crate::history::History;
use crate::units::Units;

/// The form of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// The units of the scaled values.
    pub units: Units,
    /// The frame has a sparkline for each rate. One frame that stays has none, because
    /// two readings are no history.
    pub sparklines: bool,
}

/// The size of the area that a frame can use, in cells of the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// The count of the columns.
    pub width: usize,
    /// The count of the rows.
    pub height: usize,
}

/// The frame of `history` at `now`: one block for each disk, in the order of the
/// history.
///
/// No line is wider than the terminal, and the frame is not higher than it. The last
/// line has no newline, because a newline there moves the screen of a full terminal.
/// [`fit`] gives the blocks that a low terminal loses.
pub fn frame(history: &History, now: Instant, style: Style, size: Size) -> String {
    let _ = (history, now, style, size, Duration::ZERO);
    String::new()
}

#[cfg(test)]
mod tests {
    use unicode_width::UnicodeWidthStr;

    use super::*;
    use crate::fixture::{counters, disks, health, unreadable};
    use crate::poll::{Counters, Poll};
    use crate::smart::{Fault, Health};

    /// The bytes of 1 MiB.
    const MIB: u64 = 1 << 20;

    /// The start of the codes of red text.
    const RED: &str = "\x1b[31m";

    /// A height that fits each frame here.
    const TALL: usize = 60;

    /// The form of the live view.
    const LIVE: Style = Style {
        units: Units::Iec,
        sparklines: true,
    };

    /// The form of one frame that stays.
    const ONE_SHOT: Style = Style {
        units: Units::Iec,
        sparklines: false,
    };

    /// One disk of a test.
    struct Load {
        /// The name of the controller.
        name: &'static str,
        /// The model name.
        model: &'static str,
        /// The SMART values of each reading.
        smart: fn() -> Result<Health, Fault>,
        /// The MiB that the disk read and wrote in each second.
        mebibytes: Vec<(u64, u64)>,
    }

    /// A history, and the time at which its frame is drawn.
    struct View {
        history: History,
        now: Instant,
    }

    impl View {
        /// The view of `loads`, with one reading each second. The window has one second
        /// for each reading but the first. Thus a sparkline with as many columns shows
        /// one reading in each column.
        fn of(loads: &[Load]) -> Self {
            let start = Instant::now();
            let names: Vec<_> = loads.iter().map(|load| (load.name, load.model)).collect();
            let seconds = loads.first().expect("a disk").mebibytes.len();
            let window = Duration::from_secs(seconds as u64);
            let first: Vec<Counters> = loads.iter().map(|_| counters(start, 0, 0)).collect();
            let mut polls = (1..=seconds).map(|second| {
                let at = start + Duration::from_secs(second as u64);
                loads.iter().map(|load| load.poll(at, second)).collect()
            });
            let second = polls.next().expect("a second reading");
            let mut history =
                History::new(window, &disks(&names), first, second).expect("a history");
            polls.for_each(|poll| history.record(poll));
            Self {
                history,
                now: start + window + Duration::from_millis(500),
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
                    health: Ok(health(99, 99, 0, 0)),
                })
                .collect();
            self.history.record(polls);
            self
        }

        /// The frame without its colors.
        fn glyphs(&self, style: Style, width: usize, height: usize) -> String {
            testcolor::strip_ansi(&self.painted(style, width, height))
        }

        /// The frame with its colors.
        fn painted(&self, style: Style, width: usize, height: usize) -> String {
            testcolor::with_forced_ansi(|| {
                frame(&self.history, self.now, style, Size { width, height })
            })
        }
    }

    impl Load {
        /// The reading at the second `second`, which is at the time `at`.
        fn poll(&self, at: Instant, second: usize) -> Poll {
            let sum = |bytes: fn(&(u64, u64)) -> u64| {
                self.mebibytes.iter().take(second).map(bytes).sum::<u64>() * MIB
            };
            Poll {
                counters: Ok(counters(at, sum(|moved| moved.0), sum(|moved| moved.1))),
                health: (self.smart)(),
            }
        }
    }

    /// The disk `nvme0` of the fixtures, with writes that rise and one short read.
    fn busy() -> Load {
        let mut mebibytes: Vec<(u64, u64)> = [50, 150, 250, 350, 450, 550, 650, 700]
            .into_iter()
            .flat_map(|written| [(3, written); 4])
            .chain([(3, 312); 2])
            .collect();
        mebibytes.get_mut(9).expect("34 seconds").0 = 150;
        Load {
            name: "nvme0",
            model: "Samsung SSD 990 PRO 4TB",
            smart: || Ok(health(43, 3, 188_751_535, 204_796_126)),
            mebibytes,
        }
    }

    /// The disk `nvme1` of the fixtures, with no traffic.
    fn quiet() -> Load {
        Load {
            name: "nvme1",
            model: "T-FORCE TM8FGQ004T",
            smart: || Ok(health(50, 0, 75_259_328, 60_750_708)),
            mebibytes: vec![(0, 0); 34],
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

    /// The lines of `text`.
    fn lines(text: &str) -> Vec<&str> {
        text.lines().collect()
    }

    /// The block of [`busy`] at the width 80.
    fn busy_block() -> [&'static str; 5] {
        [
            "nvme0  Samsung SSD 990 PRO 4TB   43 °C   spare 100 % (threshold 10 %)   used 3 %",
            "  read      96,640,785,920,000 B    87.89 TiB",
            "  written  104,855,616,512,000 B    95.36 TiB",
            "  write  ▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▇▇▇▇▄▄   312.0 MiB/s   12.91 GiB in 34s",
            "  read   ▁▁▁▁▁▁▁▁▁▂▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁     3.0 MiB/s  249.00 MiB in 34s",
        ]
    }

    /// The block of [`quiet`] at the width 80.
    fn quiet_block() -> [&'static str; 5] {
        [
            "nvme1  T-FORCE TM8FGQ004T   50 °C   spare 100 % (threshold 10 %)   used 0 %",
            "  read     38,532,775,936,000 B    35.04 TiB",
            "  written  31,104,362,496,000 B    28.28 TiB",
            "  write  ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁         0 B/s         0 B in 34s",
            "  read   ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁         0 B/s         0 B in 34s",
        ]
    }

    /// The two charts of one disk have one scale, thus the read of 150 MiB/s is low.
    #[test]
    fn one_disk_has_a_summary_and_two_charts() {
        let glyphs = View::of(&[busy()]).glyphs(LIVE, 80, TALL);
        assert_eq!(lines(&glyphs), busy_block());
    }

    #[test]
    fn two_disks_stack_in_the_order_of_the_arguments() {
        let glyphs = View::of(&[quiet(), busy()]).glyphs(LIVE, 80, TALL);
        assert_eq!(
            lines(&glyphs),
            [&quiet_block()[..], &[""], &busy_block()].concat()
        );
    }

    /// The command names each disk of the screen, because each of them needs root.
    #[test]
    fn three_disks_stack_and_a_disk_that_needs_root_says_so() {
        let view = View::of(&[busy(), without_root("nvme7"), quiet()]);
        let [_, _, _, write, read] = quiet_block();
        let needs_root = [
            "nvme7  A third disk",
            "  SMART data needs root. Run: sudo \"$(command -v seessd)\" nvme0 nvme7 nvme1",
            write,
            read,
        ];
        assert_eq!(
            lines(&view.glyphs(LIVE, 80, TALL)),
            [&busy_block()[..], &[""], &needs_root, &[""], &quiet_block()].concat()
        );
    }

    /// A person copies the command, thus it stays in one piece.
    #[test]
    fn the_command_for_root_is_never_in_two_lines() {
        let view = View::of(&[without_root("nvme0")]);
        let command = "Run: sudo \"$(command -v seessd)\" nvme0";
        let title = |width| {
            let glyphs = view.glyphs(ONE_SHOT, width, TALL);
            let mut title: Vec<String> = glyphs.lines().map(str::to_owned).collect();
            title.truncate(title.len() - 2);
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
        let [_, _, _, write, read] = quiet_block();
        assert_eq!(
            lines(&view.glyphs(LIVE, 80, TALL)),
            [
                "nvme1  T-FORCE TM8FGQ004T",
                "  No SMART data: cannot read the log page of /dev/nvme1: Input/output error (os",
                "  error 5)",
                write,
                read,
            ]
        );
    }

    #[test]
    fn a_total_that_does_not_fit_is_an_error_in_its_row() {
        let view = View::of(&[Load {
            smart: || Ok(health(50, 255, u128::MAX, 60_750_708)),
            ..quiet()
        }]);
        let glyphs = view.glyphs(LIVE, 120, TALL);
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
        let glyphs = View::of(&[busy()]).glyphs(LIVE, 79, TALL);
        assert_eq!(
            lines(&glyphs).get(..2),
            Some(
                &[
                    "nvme0  Samsung SSD 990 PRO 4TB   43 °C   spare 100 % (threshold 10 %)",
                    "  used 3 %",
                ][..]
            )
        );
        let glyphs = View::of(&[busy()]).glyphs(LIVE, 40, TALL);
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
        let glyphs = View::of(&[busy()]).glyphs(ONE_SHOT, usize::MAX, usize::MAX);
        let [title, read, written, ..] = busy_block();
        assert_eq!(
            lines(&glyphs),
            [
                title,
                read,
                written,
                "  write   312.0 MiB/s   12.91 GiB in 34s",
                "  read      3.0 MiB/s  249.00 MiB in 34s",
            ]
        );
    }

    #[test]
    fn a_terminal_with_no_space_for_a_sparkline_shows_the_numbers() {
        let view = View::of(&[busy()]);
        let charts = |width| {
            let glyphs = view.glyphs(LIVE, width, TALL);
            let mut charts: Vec<String> = glyphs.lines().map(str::to_owned).collect();
            charts.split_off(charts.len() - 2)
        };
        let columns = |line: &String| line.chars().filter(|glyph| is_bar(*glyph)).count();
        assert_eq!(charts(54).iter().map(columns).collect::<Vec<_>>(), [8, 8]);
        assert_eq!(
            charts(53),
            [
                "  write   312.0 MiB/s   12.91 GiB in 34s",
                "  read      3.0 MiB/s  249.00 MiB in 34s"
            ]
        );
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
        for text in ["96.64 TB\n", "104.85 TB\n", "327.1 MB/s", "13.86 GB in 34s"] {
            assert!(glyphs.contains(text), "no {text:?} in {glyphs}");
        }
        assert!(!glyphs.contains("iB"), "{glyphs}");
    }

    /// Until the run is as long as the window, the bytes cover only the time of the run.
    #[test]
    fn the_bytes_name_the_time_that_they_cover() {
        let start = Instant::now();
        let covered = |millis: u64| {
            let at = start + Duration::from_millis(millis);
            let poll = Poll {
                counters: Ok(counters(at, 0, 0)),
                health: Ok(health(1, 1, 1, 1)),
            };
            let history = History::new(
                Duration::from_mins(15),
                &disks(&[("nvme0", "A model")]),
                vec![counters(start, 0, 0)],
                vec![poll],
            );
            let size = Size {
                width: 80,
                height: TALL,
            };
            let text = frame(&history.expect("a history"), at, LIVE, size);
            let (_, time) = text.rsplit_once(" in ").expect("a time");
            time.to_owned()
        };
        assert_eq!(covered(250), "250ms");
        assert_eq!(covered(3400), "3s");
        assert_eq!(covered(723_000), "12m 03s");
        assert_eq!(covered(899_999), "14m 59s");
        assert_eq!(covered(900_000), "15m");
        assert_eq!(covered(5_000_000), "15m");
    }

    /// An empty column has no reading, and a column with the lowest glyph has one.
    #[test]
    fn a_column_with_no_reading_is_empty() {
        let mut view = View::of(&[quiet()]);
        view.now += Duration::from_secs(10);
        let glyphs = view.glyphs(LIVE, 80, TALL);
        let row = lines(&glyphs).pop().expect("a row");
        assert_eq!(
            row,
            "  read   ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁                   0 B/s         0 B in 34s"
        );
    }

    /// The error is above the disks, and it names its disk. The values stay.
    #[test]
    fn a_reading_that_fails_shows_a_red_error_and_the_last_numbers() {
        let view = View::of(&[busy()]).after_a_failure();
        let error = format!("nvme0: {}", unreadable());
        let glyphs = view.glyphs(LIVE, 120, TALL);
        assert_eq!(lines(&glyphs).get(..2), Some(&[error.as_str(), ""][..]));
        assert!(
            glyphs.contains("  312.0 MiB/s   12.91 GiB in 34s\n"),
            "{glyphs}"
        );
        let painted = view.painted(LIVE, 120, TALL);
        assert!(
            painted.starts_with(&format!("{RED}nvme0: cannot read ")),
            "{painted:?}"
        );
    }

    /// A low terminal loses whole blocks from the bottom, and one line gives their count.
    #[test]
    fn a_low_terminal_loses_whole_disks_from_the_bottom() {
        let view = View::of(&[busy(), quiet(), without_root("nvme2")]);
        let (first, second) = (busy_block(), quiet_block());
        let all = view.glyphs(LIVE, 80, 16);
        assert_eq!(lines(&all).len(), 16);
        assert!(!all.contains("more disk"), "{all}");

        let two = [&first[..], &[""], &second, &["", "+1 more disk"]].concat();
        for height in [13, 15] {
            assert_eq!(lines(&view.glyphs(LIVE, 80, height)), two, "{height}");
        }
        let one = [&first[..], &["", "+2 more disks"]].concat();
        for height in [7, 12] {
            assert_eq!(lines(&view.glyphs(LIVE, 80, height)), one, "{height}");
        }
    }

    /// The first disk always stays. The count of the other disks and the first error
    /// stay before the end of its block.
    #[test]
    fn a_terminal_lower_than_one_disk_shows_the_start_of_the_first_disk() {
        let view = View::of(&[busy(), quiet()]);
        let [title, read, written, write, bottom] = busy_block();
        assert_eq!(
            lines(&view.glyphs(LIVE, 80, 6)),
            [title, read, written, write, bottom, "+1 more disk"]
        );
        assert_eq!(
            lines(&view.glyphs(LIVE, 80, 3)),
            [title, read, "+1 more disk"]
        );
        assert_eq!(view.glyphs(LIVE, 80, 1), title);
        assert_eq!(view.glyphs(LIVE, 80, 0), "");

        let view = View::of(&[busy()]).after_a_failure();
        let glyphs = view.glyphs(LIVE, 80, 3);
        let [error, title, read] = lines(&glyphs)[..] else {
            panic!("{glyphs}");
        };
        assert!(error.starts_with("nvme0: cannot read "), "{error}");
        assert!(title.starts_with("nvme0  Samsung"), "{title}");
        assert!(read.starts_with("  read "), "{read}");
    }

    #[test]
    fn no_frame_is_larger_than_the_terminal() {
        let views = [
            View::of(&[busy(), quiet(), without_root("nvme2")]),
            View::of(&[busy(), quiet()]).after_a_failure(),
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
            .glyphs(LIVE, 100, TALL);
            let counts: Vec<usize> = glyphs
                .lines()
                .map(|line| line.chars().filter(|glyph| is_bar(*glyph)).count())
                .filter(|count| *count > 0)
                .collect();
            let widest = glyphs.lines().map(UnicodeWidthStr::width).max();
            (counts, widest)
        };
        assert_eq!(width_with(0).0.len(), 2);
        for mebibytes in [1, 1023, 1024 * 1023 + 1023, 1 << 32] {
            assert_eq!(width_with(mebibytes), width_with(0), "{mebibytes}");
        }
    }
}

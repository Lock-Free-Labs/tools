//! The frame of the live view, as text.
//!
//! [`frame`] is a pure function: the history, the time, and the size of the terminal
//! come from the caller.

use std::time::Instant;

use crate::history::History;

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
pub fn frame(_history: &History, _now: Instant, _clock: &str, _size: Size) -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use unicode_width::UnicodeWidthStr;

    use super::*;
    use crate::reader::{self, Device, Reading};
    use crate::sources::{InFlight, Thresholds, Transferred};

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
                path: "/sys/block/sda/stat".into(),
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
        let banner = "\
 cannot read /sys/block/sda/stat: the disk went away
 Make sure that /proc and /sys are mounted, and that this command works:
 cat /sys/block/sda/stat
 If a disk went away during the run, run dca again.
";
        let (header, rows) = good.split_once("\n\n").expect("a header");
        assert_eq!(failed, format!("{header}\n\n{banner}\n{rows}"));

        let painted = view.painted(80, TALL);
        let red = red(&painted);
        assert_eq!(red.len(), 4, "{painted:?}");
        assert_eq!(
            red.first(),
            Some(&" cannot read /sys/block/sda/stat: the disk went away")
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
                "cannot read /sys/block/sda/stat: the disk went away",
                "Dirty",
                "Writeback",
                "Time to drain",
                "+2 more devices"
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

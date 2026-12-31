//! The live view: the loop that takes the readings, and the terminal around it.
//!
//! The view exists only when standard output is a terminal. Thus it reads the size of
//! its terminal, and it does not read `COLUMNS`.

use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crossterm::event::Event as TerminalEvent;
use liveframe::{Forward, Painter};

use crate::frame::{frame, Size, Style};
use crate::history::History;
use crate::poll::Reading;
use crate::Failure;

/// The columns that the view leaves empty at the right edge, in addition to the one
/// column of `termwindow`.
const WIDTH_OFFSET: usize = 0;

/// What the terminal tells the loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    /// The terminal has a new size.
    Resize,
    /// The person pressed `q`, `Esc`, or Ctrl-C, or the reader of the terminal
    /// stopped.
    Quit,
}

/// Shows `history` in the form `style` until the person quits, and adds one reading of
/// `poll` to it each `interval`.
///
/// # Errors
///
/// Returns [`Failure::Terminal`] when the terminal takes no frame, and [`Failure::Keys`]
/// when the reader of the keys cannot start. A reading that fails ends nothing. The
/// frame shows its error.
pub fn show(
    mut history: History,
    interval: Duration,
    style: Style,
    poll: impl FnMut() -> Reading,
) -> Result<(), Failure> {
    let _session =
        altscreen::Session::enter(altscreen::Options::default()).map_err(Failure::Terminal)?;
    let (sender, events) = mpsc::channel();
    let keys = liveframe::spawn_event_reader(sender, Event::Quit, forward_input);
    event_loop(
        &events,
        interval,
        &mut history,
        &mut io::stdout(),
        Instant::now,
        poll,
        |history, now| frame(history, now, style, terminal_size()),
    )
    .map_err(Failure::Terminal)?;
    keys.finish().map_err(Failure::Keys)
}

/// The size of the area that a frame can use on the terminal of standard output.
fn terminal_size() -> Size {
    let (columns, rows) = termsize::stdout_size().unzip();
    Size {
        width: termwindow::effective_terminal_width(
            columns.map(usize::from),
            None,
            true,
            WIDTH_OFFSET,
        ),
        height: termwindow::effective_terminal_height(rows.map(usize::from), None, true),
    }
}

/// What the loop gets for one event of the terminal.
///
/// The thread that reads the events stops after a quit key. Thus the keys that come
/// after it stay for the shell.
fn forward_input(event: TerminalEvent) -> Forward<Event> {
    match event {
        TerminalEvent::Key(key) if liveframe::is_quit_key(&key) => {
            Forward::SendAndStop(Event::Quit)
        }
        TerminalEvent::Resize(..) => Forward::Send(Event::Resize),
        _ => Forward::Skip,
    }
}

/// Draws the first frame, and then takes one reading each `interval` and draws the
/// frame again, until the person quits or the terminal is gone.
///
/// The interval starts at the last reading, thus a resize does not delay the next
/// one. `clock` gives the time of the interval and of each frame.
///
/// # Errors
///
/// Returns the error of `out`.
fn event_loop(
    events: &Receiver<Event>,
    interval: Duration,
    history: &mut History,
    out: &mut impl Write,
    mut clock: impl FnMut() -> Instant,
    mut poll: impl FnMut() -> Reading,
    mut draw: impl FnMut(&History, Instant) -> String,
) -> io::Result<()> {
    let mut painter = Painter::new();
    let mut last_reading = clock();
    loop {
        painter.paint(out, &draw(history, clock()))?;
        let age = clock().saturating_duration_since(last_reading);
        match events.recv_timeout(interval.saturating_sub(age)) {
            Err(RecvTimeoutError::Timeout) => {
                last_reading = clock();
                history.record(poll());
            }
            // The terminal moved the text, thus an equal frame is wrong too.
            Ok(Event::Resize) => painter.force_next(),
            Ok(Event::Quit) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::thread;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use gitscratch::testing::pty::Pty;
    use rustix::termios::{tcsetwinsize, Winsize};
    use unicode_width::UnicodeWidthStr;

    use super::*;
    use crate::fixture::{counters, disks, health, reading, unreadable};
    use crate::frame::Form;
    use crate::poll::Poll;
    use crate::units::Units;

    /// An interval that does not end in a test.
    const NEVER: Duration = Duration::from_hours(1);

    /// The code that clears the screen before each paint of a frame.
    const CLEAR: &str = "\x1b[2J";

    /// The variable that marks the child of the test on a terminal.
    const CHILD_MARKER: &str = "SEESSD_LIVE_VIEW_CHILD";

    /// The variable that marks the child of the test of the size of the terminal.
    const SIZE_CHILD_MARKER: &str = "SEESSD_LIVE_VIEW_SIZE_CHILD";

    /// The columns of each terminal of a test.
    const TERMINAL_COLUMNS: u16 = 80;

    /// The widest line of a frame on such a terminal: one column stays empty.
    const FRAME_WIDTH: usize = TERMINAL_COLUMNS as usize - 1;

    /// A model name that is wider than the terminal, thus its title shows the width
    /// that the frame got.
    const LONG_MODEL: &str =
        "A model with a name that is much wider than the terminal of this test, \
                              thus the frame cuts it";

    /// The form of the view of each test on a terminal.
    const STYLE: Style = Style {
        units: Units::Iec,
        form: Form::Live,
    };

    /// A reading of a disk that wrote `written` bytes since its start.
    fn poll(written: u64) -> Reading {
        reading(vec![disk_poll(written)])
    }

    /// The same reading, for a reading of more than one disk.
    fn disk_poll(written: u64) -> Poll {
        Poll {
            counters: Ok(counters(Instant::now(), 0, written)),
            in_flight: None,
            health: Ok(health(41, 7, 1, 1)),
        }
    }

    /// A history whose disk wrote 1 byte.
    fn history() -> History {
        let earlier = vec![counters(Instant::now(), 0, 0)];
        History::new(NEVER, &disks(&[("nvme0", "A model")]), earlier, poll(1)).expect("a history")
    }

    /// A short frame: the bytes since the start, and the count of the errors.
    fn draw(history: &History, _now: Instant) -> String {
        let disk = history.disks().first().expect("one disk");
        let written = disk.since_start().bytes.written;
        format!("{written} {}", disk.errors().len())
    }

    /// The frames that `out` holds, in the order of the paints.
    fn frames(out: &[u8]) -> Vec<String> {
        String::from_utf8_lossy(out)
            .split(CLEAR)
            .skip(1)
            .map(testcolor::strip_ansi)
            .collect()
    }

    /// The frames of a run that gets `events` and no reading.
    fn frames_of(events: &[Event]) -> Vec<String> {
        let (sender, received) = mpsc::channel();
        for event in events {
            sender.send(*event).expect("an open channel");
        }
        drop(sender);
        let mut out = Vec::new();
        let result = event_loop(
            &received,
            NEVER,
            &mut history(),
            &mut out,
            Instant::now,
            || unreachable!("no interval ended"),
            draw,
        );
        assert!(result.is_ok());
        frames(&out)
    }

    #[test]
    fn the_first_frame_waits_for_no_interval() {
        assert_eq!(frames_of(&[Event::Quit]), ["1 0"]);
    }

    /// The terminal moved the text, thus an equal frame is wrong too.
    #[test]
    fn a_resize_draws_an_equal_frame_again_and_takes_no_reading() {
        assert_eq!(frames_of(&[Event::Resize, Event::Quit]), ["1 0", "1 0"]);
    }

    #[test]
    fn the_loop_ends_when_the_terminal_is_gone() {
        assert_eq!(frames_of(&[]), ["1 0"]);
    }

    /// A reading that fails ends nothing. The next one removes its error.
    #[test]
    fn each_interval_takes_one_reading_and_draws_the_frame() {
        let (events, received) = mpsc::channel();
        let mut count = 1;
        let mut out = Vec::new();
        let result = event_loop(
            &received,
            Duration::from_millis(1),
            &mut history(),
            &mut out,
            Instant::now,
            || {
                count += 1;
                let mut reading = poll(count);
                if count == 3 {
                    reading.disks.first_mut().expect("one disk").counters = Err(unreadable());
                }
                if count == 4 {
                    events.send(Event::Quit).expect("an open channel");
                }
                reading
            },
            draw,
        );
        assert!(result.is_ok());
        assert_eq!(frames(&out), ["1 0", "2 0", "2 1", "4 0"]);
    }

    /// Each frame takes 40 minutes of the clock of the test. The interval of 1 hour
    /// thus ends after the frame of the resize. A loop that starts the interval
    /// again at the resize waits for one real hour, and the limit of the test ends
    /// that wait.
    #[test]
    fn a_resize_does_not_delay_the_next_reading() {
        let (events, received) = mpsc::channel();
        let (readings, taken) = mpsc::channel();
        events.send(Event::Resize).expect("an open channel");
        thread::spawn(move || {
            let now = Cell::new(Instant::now());
            event_loop(
                &received,
                NEVER,
                &mut history(),
                &mut Vec::new(),
                || now.get(),
                || {
                    // The test can end before this send.
                    let _ = readings.send(());
                    events.send(Event::Quit).expect("an open channel");
                    poll(2)
                },
                |_, _| {
                    now.set(now.get() + Duration::from_mins(40));
                    String::new()
                },
            )
        });
        assert_eq!(taken.recv_timeout(testwait::EVENT_BOUND), Ok(()));
    }

    #[test]
    fn a_terminal_that_takes_no_frame_ends_the_loop_with_its_error() {
        /// A terminal that takes no data.
        struct Full;

        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("no space"))
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let (_events, received) = mpsc::channel();
        let error = event_loop(
            &received,
            NEVER,
            &mut history(),
            &mut Full,
            Instant::now,
            || unreachable!("no interval ended"),
            draw,
        )
        .expect_err("the error of the terminal");
        assert_eq!(error.to_string(), "no space");
    }

    #[test]
    fn a_quit_key_ends_the_view_and_a_resize_draws_it_again() {
        let key = |code, modifiers| TerminalEvent::Key(KeyEvent::new(code, modifiers));
        for quit in [
            key(KeyCode::Char('q'), KeyModifiers::NONE),
            key(KeyCode::Esc, KeyModifiers::NONE),
            key(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            assert_eq!(
                forward_input(quit.clone()),
                Forward::SendAndStop(Event::Quit),
                "{quit:?}"
            );
        }
        assert_eq!(
            forward_input(TerminalEvent::Resize(80, 24)),
            Forward::Send(Event::Resize)
        );
        assert_eq!(
            forward_input(key(KeyCode::Char('x'), KeyModifiers::NONE)),
            Forward::Skip
        );
    }

    /// Ends a child on a terminal that hangs, because its parent waits for the end
    /// with no limit.
    fn end_a_child_that_hangs() {
        thread::spawn(|| {
            thread::sleep(testwait::EVENT_BOUND);
            std::process::exit(9);
        });
    }

    /// The whole view, with the keys of a real terminal and no real disk. The child is
    /// this test again.
    #[test]
    fn a_key_of_the_terminal_ends_the_view_after_its_first_frame() {
        if std::env::var_os(CHILD_MARKER).is_some() {
            end_a_child_that_hangs();
            let poll = || unreachable!("no interval ended");
            show(history(), NEVER, STYLE, poll).expect("a view");
            return;
        }
        let mut child = childenv::fixture_command(
            std::env::current_exe().expect("the path of this test binary"),
        );
        child
            .args([
                "live::tests::a_key_of_the_terminal_ends_the_view_after_its_first_frame",
                "--exact",
                "--nocapture",
            ])
            .env(CHILD_MARKER, "1");
        let output = Pty::open(TERMINAL_COLUMNS).run_with_stdin_on_terminal(child, b"q");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{:?}: {text}", output.status);
        let (_, screen) = text.split_once("\x1b[?1049").expect("the alternate screen");
        let (screen, _) = screen.split_once("\x1b[?1049l").expect("the end of it");
        assert!(screen.contains("nvme0  A model   41 °C"), "{screen}");
        assert!(screen.contains("  1m         ≥1 B  5m  "), "{screen}");
    }

    /// Good readings of the two disks of [`two_disks`].
    fn two_polls(written: u64) -> Reading {
        reading(vec![disk_poll(written), disk_poll(written)])
    }

    /// A history of two disks, of which the first one has a long model name.
    fn two_disks() -> History {
        let disks = disks(&[("nvme0", LONG_MODEL), ("nvme1", "A model")]);
        let earlier = vec![counters(Instant::now(), 0, 0); 2];
        History::new(NEVER, &disks, earlier, two_polls(1)).expect("a history")
    }

    /// Gives the terminal of standard output `rows` rows.
    fn set_rows(rows: usize) {
        let size = Winsize {
            ws_row: u16::try_from(rows).expect("a count of rows"),
            ws_col: TERMINAL_COLUMNS,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        tcsetwinsize(io::stdout(), size).expect("a terminal that takes a size");
    }

    /// The view reads the size of its terminal for each frame, and it reads neither
    /// `COLUMNS` nor `LINES`. The child is this test again. Its terminal first has one
    /// row less than the two disks need with no row of the spans and of the requests in
    /// flight, and then exactly the rows that they need with these rows. On this terminal, the
    /// field of the run is on a line of its own below each row of the spans.
    #[test]
    fn the_view_has_the_size_of_its_terminal() {
        if std::env::var_os(SIZE_CHILD_MARKER).is_some() {
            end_a_child_that_hangs();
            let history = two_disks();
            let size = Size {
                width: FRAME_WIDTH,
                height: usize::MAX,
            };
            let rows = frame(&history, Instant::now(), STYLE, size).lines().count();
            let of_spans_and_requests = 6 * history.disks().len();
            set_rows(rows - of_spans_and_requests - 1);
            let mut readings = 0;
            let poll = || {
                readings += 1;
                // The frame of the first reading is on the terminal now.
                if readings > 1 {
                    std::process::exit(0);
                }
                set_rows(rows);
                two_polls(2)
            };
            show(history, Duration::from_millis(1), STYLE, poll).expect("a view");
            unreachable!("the second reading ends the child");
        }
        // macOS cannot poll `/dev/tty`, thus the keys need a terminal on standard input.
        let mut child = childenv::fixture_command("sh");
        child
            .args(["-c", "exec \"$0\" \"$@\" <&1"])
            .arg(std::env::current_exe().expect("the path of this test binary"))
            .args([
                "live::tests::the_view_has_the_size_of_its_terminal",
                "--exact",
                "--nocapture",
            ])
            .env(SIZE_CHILD_MARKER, "1")
            // A view that reads one of these gives a different frame.
            .env("COLUMNS", "200")
            .env("LINES", "100");
        let output = Pty::open(TERMINAL_COLUMNS).run_with_stdout_on_terminal(child);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{:?}: {error}", output.status);
        // The entry of the alternate screen also clears the screen, before any frame.
        let mut painted = frames(&output.stdout);
        painted.retain(|frame| !frame.is_empty());
        let [low, .., tall] = painted.as_slice() else {
            panic!("fewer than two frames: {painted:?}");
        };
        assert!(low.contains("nvme0  A model"), "{low}");
        assert!(low.contains("+1 more disk"), "{low}");
        assert!(!low.contains("nvme1"), "{low}");
        assert!(!low.contains("in flight"), "{low}");
        assert!(tall.contains("nvme0  A model"), "{tall}");
        assert!(tall.contains("nvme1  A model"), "{tall}");
        assert!(!tall.contains("more disk"), "{tall}");
        assert_eq!(tall.matches("reads in flight").count(), 2, "{tall}");
        assert_eq!(tall.matches("  written  1m ").count(), 2, "{tall}");
        assert_eq!(tall.matches("\n  0s ").count(), 4, "{tall}");
        for frame in &painted {
            let widest = frame.lines().map(UnicodeWidthStr::width).max();
            assert_eq!(widest, Some(FRAME_WIDTH), "{frame}");
        }
    }
}

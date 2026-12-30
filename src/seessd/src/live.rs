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
use crate::poll::Poll;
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
    poll: impl FnMut() -> Vec<Poll>,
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
    mut poll: impl FnMut() -> Vec<Poll>,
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

    use super::*;
    use crate::fixture::{counters, disks, health, unreadable};
    use crate::units::Units;

    /// An interval that does not end in a test.
    const NEVER: Duration = Duration::from_hours(1);

    /// The code that clears the screen before each paint of a frame.
    const CLEAR: &str = "\x1b[2J";

    /// The variable that marks the child of the test on a terminal.
    const CHILD_MARKER: &str = "SEESSD_LIVE_VIEW_CHILD";

    /// A reading of a disk that wrote `written` bytes since its start.
    fn poll(written: u64) -> Vec<Poll> {
        vec![Poll {
            counters: Ok(counters(Instant::now(), 0, written)),
            health: Ok(health(41, 7, 1, 1)),
        }]
    }

    /// A history whose disk wrote 1 byte.
    fn history() -> History {
        let earlier = vec![counters(Instant::now(), 0, 0)];
        History::new(NEVER, &disks(&[("nvme0", "A model")]), earlier, poll(1)).expect("a history")
    }

    /// A short frame: the bytes of the window, and the count of the errors.
    fn draw(history: &History, _now: Instant) -> String {
        let disk = history.disks().first().expect("one disk");
        format!("{} {}", disk.bytes().written, disk.errors().len())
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
                let mut polls = poll(count);
                if count == 3 {
                    polls.first_mut().expect("one disk").counters = Err(unreadable());
                }
                if count == 4 {
                    events.send(Event::Quit).expect("an open channel");
                }
                polls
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

    /// The whole view, with the keys of a real terminal and no real disk. The child is
    /// this test again.
    #[test]
    fn a_key_of_the_terminal_ends_the_view_after_its_first_frame() {
        if std::env::var_os(CHILD_MARKER).is_some() {
            // The parent waits for the end of the child with no limit.
            thread::spawn(|| {
                thread::sleep(testwait::EVENT_BOUND);
                std::process::exit(9);
            });
            let style = Style {
                units: Units::Iec,
                sparklines: true,
            };
            let poll = || unreachable!("no interval ended");
            show(history(), NEVER, style, poll).expect("a view");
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
        let output = Pty::open(80).run_with_stdin_on_terminal(child, b"q");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{:?}: {text}", output.status);
        let (_, screen) = text.split_once("\x1b[?1049").expect("the alternate screen");
        let (screen, _) = screen.split_once("\x1b[?1049l").expect("the end of it");
        assert!(screen.contains("nvme0  A model   41 °C"), "{screen}");
        assert!(screen.contains("1 B in "), "{screen}");
    }
}

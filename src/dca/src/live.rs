//! The live view: the loop that takes the readings, and the terminal around it.

use std::io::{self, Write};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crossterm::event::Event as TerminalEvent;
use liveframe::Forward;

use crate::history::History;
use crate::reader::{self, Reading};

/// What the terminal tells the loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    /// The terminal has a new size.
    Resize,
    /// The person pressed `q`, `Esc`, or Ctrl-C.
    Quit,
}

/// What the loop gets for one event of the terminal.
fn forward_input(_event: TerminalEvent) -> Forward<Event> {
    Forward::Skip
}

/// Draws the first frame, and then takes one reading each `interval` and draws the
/// frame again, until the person quits.
fn event_loop(
    _events: &Receiver<Event>,
    _interval: Duration,
    _history: &mut History,
    _out: &mut impl Write,
    _clock: impl FnMut() -> Instant,
    _read: impl FnMut() -> Result<Reading, reader::Error>,
    _draw: impl FnMut(&History, Instant) -> String,
) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::mpsc;
    use std::thread;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::sources::Thresholds;

    /// An interval that does not end in a test.
    const NEVER: Duration = Duration::from_hours(1);

    /// The code that clears the screen before each paint of a frame.
    const CLEAR: &str = "\x1b[2J";

    /// A reading with `dirty` bytes and no device.
    fn reading(dirty: u64) -> Reading {
        Reading {
            dirty,
            writeback: 0,
            thresholds: Thresholds {
                background: 1,
                hard: 3,
            },
            page_size: 4096,
            devices: Vec::new(),
        }
    }

    /// A history with 1 dirty byte.
    fn history() -> History {
        let now = Instant::now();
        History::new(NEVER, (now, reading(1)), (now, reading(1)))
    }

    /// A short frame: the dirty bytes, and the error.
    fn draw(history: &History, _now: Instant) -> String {
        let error = history.error().unwrap_or("good");
        format!("{} {error}", history.newest().dirty)
    }

    /// The frames that `out` holds, in the order of the paints.
    fn frames(out: &[u8]) -> Vec<String> {
        String::from_utf8_lossy(out)
            .split(CLEAR)
            .skip(1)
            .map(testcolor::strip_ansi)
            .collect()
    }

    #[test]
    fn the_first_frame_waits_for_no_interval() {
        let (events, received) = mpsc::channel();
        events.send(Event::Quit).expect("an open channel");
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
        assert_eq!(frames(&out), ["1 good"]);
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
                match count {
                    3 => Err(reader::Error::NoDisk {
                        directory: "/sys/block".into(),
                        entries: Vec::new(),
                    }),
                    4 => {
                        events.send(Event::Quit).expect("an open channel");
                        Ok(reading(4))
                    }
                    dirty => Ok(reading(dirty)),
                }
            },
            |history, now| {
                draw(history, now)
                    .split(',')
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            },
        );
        assert!(result.is_ok());
        assert_eq!(
            frames(&out),
            [
                "1 good",
                "2 good",
                "2 no entry of /sys/block has a `device` link",
                "4 good"
            ]
        );
    }

    /// The terminal moved the text, thus an equal frame is wrong too.
    #[test]
    fn a_resize_draws_an_equal_frame_again_and_takes_no_reading() {
        let (events, received) = mpsc::channel();
        for event in [Event::Resize, Event::Quit] {
            events.send(event).expect("an open channel");
        }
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
        assert_eq!(frames(&out), ["1 good", "1 good"]);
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
                    Ok(reading(2))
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
    fn the_loop_ends_when_the_terminal_is_gone() {
        let (events, received) = mpsc::channel();
        drop(events);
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
        assert_eq!(frames(&out).len(), 1);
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
}

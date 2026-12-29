//! The shared parts of a tool that shows a text frame and draws it again.
//!
//! Such a tool prints one frame into a pipe, and it owns the screen on a
//! terminal. On the terminal, it paints its frame again when the frame changes,
//! and it reads the keys and the resizes. This crate holds the parts that do not
//! depend on the content of the frame.
//!
//! The tool keeps its own loop, its own timers, and its own events. It enters the
//! screen through the crate `altscreen`, and it takes the size of its frame from
//! the crate `termwindow`.

use std::io::{self, Write};

use crossterm::cursor::MoveTo;
use crossterm::queue;
use crossterm::terminal::{Clear, ClearType};

/// Tells if a tool prints one frame or shows a live frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Print one frame, and end.
    OneShot,
    /// Own the screen, and paint the frame again until the user quits.
    Live,
}

/// Gives the mode of a run.
///
/// The mode is [`Mode::OneShot`] when `force_one_shot` is true, or when standard
/// output is not a terminal. A pipe, a file, and a wrapper such as `viddy(1)` have
/// no screen that the tool can own.
#[must_use]
pub fn decide_mode(force_one_shot: bool, stdout_is_tty: bool) -> Mode {
    if force_one_shot || !stdout_is_tty {
        Mode::OneShot
    } else {
        Mode::Live
    }
}

/// Paints a text frame on a screen that the tool owns.
///
/// The painter keeps the frame that is on the screen, thus a tool can give it each
/// frame, also a frame that did not change.
#[derive(Debug, Default)]
pub struct Painter {
    /// The frame on the screen, or `None` when nothing says what the screen
    /// shows: before the first paint, after [`Painter::force_next`], and after a
    /// paint that failed.
    displayed: Option<String>,
}

impl Painter {
    /// Gives a painter that knows no frame, thus its first paint always paints.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Paints `frame` on `out` in place of the frame that is there, and tells if
    /// it painted. A frame that is on the screen already is not painted again.
    ///
    /// The paint moves the cursor home and clears the whole screen first, thus a
    /// short frame leaves no text of a taller one. Raw mode moves a bare `\n` down
    /// and not back to the first column, thus each `\n` goes out as `\r\n`.
    ///
    /// # Errors
    ///
    /// Gives the error of `out`. The next call then paints, also an equal frame,
    /// because the screen can hold a part of this one.
    pub fn paint(&mut self, out: &mut impl Write, frame: &str) -> io::Result<bool> {
        if self.displayed.as_deref() == Some(frame) {
            return Ok(false);
        }
        self.displayed = None;
        queue!(out, MoveTo(0, 0), Clear(ClearType::All))?;
        out.write_all(frame.replace('\n', "\r\n").as_bytes())?;
        out.flush()?;
        self.displayed = Some(frame.to_owned());
        Ok(true)
    }

    /// Makes the next [`paint`](Self::paint) paint, also when its frame is equal to
    /// the frame on the screen. Call it after a resize, because the terminal then
    /// moved the text that was there.
    pub fn force_next(&mut self) {
        self.displayed = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes that move the cursor home and clear the screen.
    const HOME_AND_CLEAR: &str = "\x1b[1;1H\x1b[2J";

    /// A screen that keeps each byte, counts each flush, and can refuse a write.
    #[derive(Default)]
    struct Screen {
        bytes: Vec<u8>,
        flushes: usize,
        broken: bool,
    }

    impl Screen {
        /// Gives the bytes since the last call.
        fn take(&mut self) -> String {
            String::from_utf8(std::mem::take(&mut self.bytes)).expect("the bytes are text")
        }
    }

    impl Write for Screen {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.broken {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    #[test]
    fn a_paint_goes_home_clears_and_writes_each_line_from_the_first_column() {
        let mut screen = Screen::default();
        let painted = Painter::new()
            .paint(&mut screen, "one\ntwo\n")
            .expect("paint");

        assert!(painted, "the first frame must be painted");
        assert_eq!(screen.take(), format!("{HOME_AND_CLEAR}one\r\ntwo\r\n"));
        assert!(
            screen.flushes > 0,
            "a frame in a buffer is not on the screen"
        );
    }

    #[test]
    fn the_first_paint_paints_an_empty_frame() {
        let mut screen = Screen::default();
        let painted = Painter::new().paint(&mut screen, "").expect("paint");

        assert!(painted, "the text of the shell can be on the screen");
        assert_eq!(screen.take(), HOME_AND_CLEAR);
    }

    #[test]
    fn a_frame_that_did_not_change_writes_no_byte() {
        let mut screen = Screen::default();
        let mut painter = Painter::new();
        painter.paint(&mut screen, "frame").expect("paint");
        screen.take();

        assert!(!painter.paint(&mut screen, "frame").expect("paint"));
        assert_eq!(screen.take(), "");
    }

    #[test]
    fn a_frame_that_changed_is_painted() {
        let mut screen = Screen::default();
        let mut painter = Painter::new();
        painter.paint(&mut screen, "old").expect("paint");
        screen.take();

        assert!(painter.paint(&mut screen, "new").expect("paint"));
        assert_eq!(screen.take(), format!("{HOME_AND_CLEAR}new"));
        assert!(
            painter.paint(&mut screen, "old").expect("paint"),
            "the painter compares with the last frame, and not with an earlier one",
        );
    }

    #[test]
    fn force_next_paints_an_equal_frame_one_time() {
        let mut screen = Screen::default();
        let mut painter = Painter::new();
        painter.paint(&mut screen, "frame").expect("paint");
        screen.take();

        painter.force_next();
        assert!(painter.paint(&mut screen, "frame").expect("paint"));
        assert_eq!(screen.take(), format!("{HOME_AND_CLEAR}frame"));
        assert!(
            !painter.paint(&mut screen, "frame").expect("paint"),
            "force_next is for one paint",
        );
    }

    #[test]
    fn a_paint_that_failed_makes_the_next_one_paint() {
        let mut screen = Screen::default();
        let mut painter = Painter::new();
        painter.paint(&mut screen, "frame").expect("paint");
        screen.take();

        screen.broken = true;
        painter
            .paint(&mut screen, "other")
            .expect_err("the screen refuses the write");
        screen.broken = false;

        assert!(
            painter.paint(&mut screen, "frame").expect("paint"),
            "the screen can hold a part of the frame that failed",
        );
    }

    #[test]
    fn only_a_terminal_with_no_one_shot_flag_gets_a_live_frame() {
        let table = [
            // force_one_shot, stdout_is_tty, the mode
            (false, true, Mode::Live),
            (true, true, Mode::OneShot),
            (false, false, Mode::OneShot),
            (true, false, Mode::OneShot),
        ];
        for (force_one_shot, stdout_is_tty, mode) in table {
            assert_eq!(
                decide_mode(force_one_shot, stdout_is_tty),
                mode,
                "force_one_shot={force_one_shot}, stdout_is_tty={stdout_is_tty}",
            );
        }
    }
}

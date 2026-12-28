//! Synchronized output: one update that a terminal shows as a whole.
//!
//! A terminal, or a multiplexer such as Zellij, can render its screen at each
//! moment, also in the middle of a frame. The user then sees a cleared row or
//! a half picture, and a video flickers. The DEC private mode 2026 tells the
//! terminal to hold its render until the end of the update. A terminal that
//! does not know the mode ignores it.
//!
//! The [specification](https://gist.github.com/christianparpart/d8a62cc1ab659194571ec70e28dd4bdf)
//! names the two marks.

use std::io::Write;

use anyhow::{Context, Result};

/// The mark that starts a synchronized update (BSU).
const BEGIN: &[u8] = b"\x1b[?2026h";

/// The mark that ends a synchronized update (ESU).
const END: &[u8] = b"\x1b[?2026l";

/// Write what `compose` gives as one synchronized update.
///
/// The content goes into memory first, and the terminal gets no byte until the
/// content is complete. There are two reasons:
///
/// - A terminal limits the time of an update, so that a program that stops
///   cannot freeze the screen. Zellij 0.46 ends an update after 150 ms. The
///   resize and the encode of a large picture can take longer, and the terminal
///   then shows a part of the frame.
/// - Content that fails writes nothing, thus no update stays open.
///
/// # Arguments
/// * `out` - The terminal.
/// * `compose` - Puts the content of the update into the buffer.
///
/// # Errors
/// The error of `compose`, or the error of the write.
pub fn write_synchronized_update(
    out: &mut impl Write,
    compose: impl FnOnce(&mut Vec<u8>) -> Result<()>,
) -> Result<()> {
    let mut update = BEGIN.to_vec();
    compose(&mut update)?;
    update.extend_from_slice(END);

    out.write_all(&update)
        .and_then(|()| out.flush())
        .context("Failed to write the update to the terminal")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io;

    use super::*;

    /// The content of the update in these tests.
    const CONTENT: &[u8] = b"the picture and the progress bar";

    /// A terminal whose bytes a test can read during an update.
    #[derive(Default)]
    struct Screen(RefCell<Vec<u8>>);

    impl Write for &Screen {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Zellij ends an update by itself 150 ms after the start mark, and then it
    /// shows a part of the frame. The resize and the encode of a large picture
    /// can take longer, thus they must end before the start mark goes out.
    #[test]
    fn the_terminal_gets_no_byte_before_the_content_is_complete() {
        let screen = Screen::default();

        write_synchronized_update(&mut &screen, |update| {
            update.write_all(CONTENT)?;
            assert_eq!(
                String::from_utf8_lossy(&screen.0.borrow()),
                "",
                "the update started before its content was complete"
            );
            Ok(())
        })
        .expect("the update must go out");

        assert_eq!(*screen.0.borrow(), [BEGIN, CONTENT, END].concat());
    }

    /// An update with no end mark holds the render of the terminal, and the user
    /// then does not see the error message.
    #[test]
    fn content_that_fails_writes_nothing() {
        let screen = Screen::default();

        let error = write_synchronized_update(&mut &screen, |update| {
            update.write_all(CONTENT)?;
            anyhow::bail!("the picture does not encode")
        })
        .expect_err("the error of the content must reach the caller");

        assert_eq!(error.to_string(), "the picture does not encode");
        assert_eq!(String::from_utf8_lossy(&screen.0.borrow()), "");
    }
}

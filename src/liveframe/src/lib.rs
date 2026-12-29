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

#[cfg(test)]
mod tests {
    use super::*;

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

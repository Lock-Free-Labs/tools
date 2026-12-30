//! Tests of the cursor of a frame that need no picture. The tests of `cursor_layer`
//! hold the other rules in pixels.

use termstate::{TerminalState, TerminalTheme};

use super::Cursor;

/// The cell of the cursor in a frame of 3 rows, as `(column, row)`. The last row has
/// the text ` 0:sh ` after the SGR sequence `colors`. Then `place` moves the cursor.
fn cell_of_cursor(colors: &str, place: &str) -> Option<(usize, usize)> {
    let mut terminal = TerminalState::new(6, 3, TerminalTheme::auto());
    let output = format!("\x1b[3;1H{colors} 0:sh \x1b[0m{place}");
    terminal.process_output(&output).expect("a feed");
    let cursor = Cursor::at(&terminal, 0.0, 30)?;
    Some((cursor.column, cursor.row))
}

#[test]
fn a_cursor_in_the_status_bar_of_tmux_does_not_show() {
    // Black on green is the default of tmux.
    let bar = "\x1b[30;48;2;0;128;0m";
    let (in_last_row, above_it) = ("\x1b[3;2H", "\x1b[2;2H");
    assert_eq!(cell_of_cursor(bar, in_last_row), None);
    assert_eq!(cell_of_cursor(bar, above_it), Some((1, 1)));
    // A last row with no such color is not a status bar.
    assert_eq!(cell_of_cursor("", in_last_row), Some((1, 2)));
}

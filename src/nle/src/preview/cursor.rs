//! The cursor of the preview as CSS.
//!
//! [`termvideo::cursor`] tells when the cursor shows, and how it paints its cell. Thus
//! the preview shows the cursor that a video has at the time of the playhead. This
//! module only writes that cursor as CSS, because the web view draws the text of the
//! preview, and the font of the web view gives the size of a cell.

use termvideo::cursor::Cursor;

use super::screen::Style;

/// The cursor on the cell of a run, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// The number of cells between the start of the run and the cell of the cursor. It
    /// is 1 for the second cell of a wide character, else 0.
    pub offset: usize,
    /// The text that the shape shows: the character of the cell, or no text when the
    /// shape shows only the color of the cursor.
    pub text: String,
    /// The CSS declarations of the shape, in a box that fills the cell.
    pub shape: String,
}

impl Mark {
    /// The mark of `cursor` on a run that shows `character` in `style`. The cell of the
    /// cursor is `offset` cells after the start of the run.
    pub fn new(_cursor: &Cursor, _style: Style, _character: char, offset: usize) -> Self {
        Self {
            offset,
            text: String::new(),
            shape: String::new(),
        }
    }
}

#[cfg(test)]
mod tests;

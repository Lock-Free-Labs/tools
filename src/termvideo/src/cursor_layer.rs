//! The cursor of a frame: when it shows, and how it looks.

use image::{Rgb, RgbImage};
use imageproc::drawing::draw_text_mut;
use termstate::{CursorLook, CursorShape, TerminalState};

use super::layout::{pixel_coord, FrameLayout};
use super::tmux::{adjust_coordinates_for_tmux, detect_tmux_layout, is_valid_cursor_position};
use super::video::{fill_box, FontManager};

/// A part of a blink that is much larger than the rounding error in the time of a
/// frame, and much smaller than the part between two frames. It holds a frame at
/// the start of a half of a blink in that half.
const BLINK_ROUNDING: f64 = 1e-6;

/// The cursor of one frame that shows it.
pub struct Cursor {
    /// The column of its cell.
    column: usize,
    /// The row of its cell.
    row: usize,
    /// The character of its cell.
    character: char,
    /// The background color of its cell.
    background: (u8, u8, u8),
    /// The color of the cursor. A cursor with no color of its own has the text
    /// color of its cell.
    color: (u8, u8, u8),
    look: CursorLook,
}

impl Cursor {
    /// The cursor of the frame that shows `terminal`, `since_output` seconds after
    /// the last output event, in a video that shows `fps` frames each second. For a
    /// GIF, `fps` is the rate of the GIF. `None` when the frame shows no cursor.
    pub fn at(terminal: &TerminalState, since_output: f64, fps: u32) -> Option<Self> {
        let look = terminal.cursor_look();
        if !terminal.is_cursor_visible() || !is_on(look, since_output, fps) {
            return None;
        }
        let tmux = detect_tmux_layout(terminal);
        if !is_valid_cursor_position(terminal, tmux.as_ref()) {
            return None;
        }
        let (x, y) = terminal.get_cursor_position();
        let (column, row) = adjust_coordinates_for_tmux(x, y, tmux.as_ref());
        let cell = terminal.get_grid().get(row)?.get(column)?;
        let (text_color, background) = terminal.resolve_cell_colors(cell);
        Some(Self {
            column,
            row,
            character: cell.ch,
            background,
            color: look.color.unwrap_or(text_color),
            look,
        })
    }

    /// Draws the cursor onto `image`, which shows the cells of the terminal.
    ///
    /// A block covers the character of its cell, thus the character shows in the
    /// background color of the cell. The line of an underline or of a bar goes over
    /// the character, which keeps its color.
    pub fn draw(&self, image: &mut RgbImage, layout: &FrameLayout, fonts: &mut FontManager) {
        let cursor_box = layout.cursor(self.column, self.row, self.look.shape);
        fill_box(image, cursor_box, self.color);

        let is_empty = matches!(self.character, ' ' | '\0');
        if self.look.shape == CursorShape::Block && !is_empty {
            let (red, green, blue) = self.background;
            draw_text_mut(
                image,
                Rgb([red, green, blue]),
                pixel_coord(cursor_box.left),
                pixel_coord(cursor_box.top),
                layout.text_size(),
                fonts.get_best_font_for_char(self.character),
                &self.character.to_string(),
            );
        }
    }
}

/// Tells if a cursor with `look` is on, `since_output` seconds after the last
/// output event, in a video that shows `fps` frames each second. A blinking cursor
/// is on for the first half of each blink. Each output event starts the blink
/// again, thus the cursor stays on while a program writes, as in a terminal.
///
/// A video with less than 2 frames for each blink cannot show the blink, and each
/// frame can read the same half of it. The cursor then stays on.
fn is_on(look: CursorLook, since_output: f64, fps: u32) -> bool {
    let rate = look.settings.blink_rate.get();
    let blinks = look.blink && f64::from(fps) >= 2.0 * rate;
    !blinks || (since_output * rate + BLINK_ROUNDING).rem_euclid(1.0) < 0.5
}

#[cfg(test)]
mod tests;

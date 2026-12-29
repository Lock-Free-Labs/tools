//! The cursor of a frame: when it shows, and how it looks.

use image::{Rgb, RgbImage};
use imageproc::drawing::draw_text_mut;
use termstate::cursor_settings::{CustomShape, Fill, Size};
use termstate::{CursorLook, CursorShape, TerminalState};

use super::canvas::blend_pixel;
use super::highlight_layer::{part_of_255, with_opacity};
use super::layout::{FrameLayout, PixelBox, SCALE};
use super::rounded_box::{coverage, RoundedBox};
use super::tmux::{adjust_coordinates_for_tmux, detect_tmux_layout, is_valid_cursor_position};
use super::video::FontManager;

/// A part of a blink that is much larger than the rounding error in the time of a
/// frame, and much smaller than the part between two frames. It holds a frame at
/// the start of a half of a blink in that half.
const BLINK_ROUNDING: f64 = 1e-6;

/// The radius of the corners of a rounded block, in pixels.
const BLOCK_RADIUS: f64 = 1.5 * SCALE as f64;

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
    /// The cursor covers its part of the character of the cell, and that part shows
    /// in the background color of the cell. But a thin line and an outline go over
    /// the character.
    pub fn draw(&self, image: &mut RgbImage, layout: &FrameLayout, fonts: &mut FontManager) {
        let cell = layout.cell(self.column, self.row);
        let ink = self.ink(layout);
        let covered = self.covered_cell(cell, layout, fonts);
        for (x, y, Rgb([red, green, blue])) in covered.enumerate_pixels() {
            let place = (cell.left.saturating_add(x), cell.top.saturating_add(y));
            let part = part_of_255(coverage(ink.distance(place)));
            blend_pixel(image, place, with_opacity((*red, *green, *blue), 1.0), part);
        }
    }

    /// What the cursor paints in the frame.
    fn ink(&self, layout: &FrameLayout) -> Ink {
        let area = layout.cursor(self.column, self.row, &self.look);
        let radius = match self.look.settings.shape {
            CustomShape::Standard => 0.0,
            CustomShape::RoundedBlock => BLOCK_RADIUS * layout.scale(),
            // The box makes it half of its side.
            CustomShape::Circle => f64::INFINITY,
        };
        Ink {
            shape: RoundedBox::new(area, radius),
            outline: match self.look.settings.fill {
                Fill::Filled => None,
                Fill::Outline => Some(f64::from(layout.cursor_line())),
            },
        }
    }

    /// The picture of `cell` under a cursor that fills it. The draw of the cursor
    /// takes the pixels of its shape out of this picture.
    fn covered_cell(
        &self,
        cell: PixelBox,
        layout: &FrameLayout,
        fonts: &mut FontManager,
    ) -> RgbImage {
        let rgb = |(red, green, blue)| Rgb([red, green, blue]);
        let (width, height) = cell.size();
        let mut picture = RgbImage::from_pixel(width, height, rgb(self.color));
        let is_empty = matches!(self.character, ' ' | '\0');
        if !is_empty && !self.is_line() {
            draw_text_mut(
                &mut picture,
                rgb(self.background),
                0,
                0,
                layout.text_size(),
                fonts.get_best_font_for_char(self.character),
                &self.character.to_string(),
            );
        }
        picture
    }

    /// Tells if the cursor is only a thin line, which hides too little of the
    /// character to show it in a different color.
    fn is_line(&self) -> bool {
        let settings = &self.look.settings;
        let is_thin = settings.shape == CustomShape::Standard
            && self.look.shape != CursorShape::Block
            && settings.size == Size::Thin;
        is_thin || settings.fill == Fill::Outline
    }
}

/// What a cursor paints: a box with round corners, or a line along the edge of it.
struct Ink {
    shape: RoundedBox,
    /// The thickness of the line, which is inside the box. `None` for a full box.
    outline: Option<f64>,
}

impl Ink {
    /// The distance from the middle of the pixel at `place` to the edge of the ink.
    /// It is below 0 in the ink.
    fn distance(&self, place: (u32, u32)) -> f64 {
        let distance = self.shape.distance(place);
        match self.outline {
            None => distance,
            Some(line) => (distance + line / 2.0).abs() - line / 2.0,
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

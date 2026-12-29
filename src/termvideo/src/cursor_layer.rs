//! The cursor of a frame: when it shows, and how it looks.

use image::{Rgb, RgbImage};
use imageproc::drawing::draw_text_mut;
use termstate::cursor_settings::{Animation, BlinkStyle, CustomShape, Effect, Fill, Size};
use termstate::{CursorLook, CursorShape, TerminalState};

use super::canvas::blend_pixel;
use super::highlight_layer::{cover, part_of_255, with_opacity};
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

/// The time of one pulse and of one bounce, in seconds.
const ANIMATION_TIME: f64 = 1.0;

/// The smallest size of a cursor that pulses, as a part of its full size.
const PULSE_SIZE: f64 = 0.6;

/// The size of a cursor that bounces, as a part of its full size.
const BOUNCE_SIZE: f64 = 0.75;

/// How far a glow goes from the edge of the cursor, in pixels.
const GLOW_REACH: f64 = 3.0 * SCALE as f64;

/// The opacity of a glow at the edge of the cursor. It decreases to 0 at
/// [`GLOW_REACH`].
const GLOW_OPACITY: f64 = 0.6;

/// How far a shadow is to the right of the cursor and below it, in pixels.
const SHADOW_OFFSET: f64 = SCALE as f64;

/// The width of the soft edge of a shadow, in pixels.
const SHADOW_BLUR: f64 = 2.0 * SCALE as f64;

/// The opacity of a shadow inside its soft edge.
const SHADOW_OPACITY: f64 = 0.6;

/// The color of a shadow.
const SHADOW_COLOR: (u8, u8, u8) = (0, 0, 0);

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
    /// How much the cursor hides what is below it. It is above 0.
    opacity: f64,
    /// The part of its animation that the cursor completed, from 0 to 1.
    turn: f64,
    look: CursorLook,
}

impl Cursor {
    /// The cursor of the frame that shows `terminal`, `since_output` seconds after
    /// the last output event, in a video that shows `fps` frames each second. For a
    /// GIF, `fps` is the rate of the GIF. `None` when the frame shows no cursor.
    ///
    /// Each output event starts the blink and the animation again.
    pub fn at(terminal: &TerminalState, since_output: f64, fps: u32) -> Option<Self> {
        let look = terminal.cursor_look();
        let opacity = look.settings.opacity.get() * blink_level(look, since_output, fps);
        if !terminal.is_cursor_visible() || opacity <= 0.0 {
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
            opacity,
            turn: (since_output / ANIMATION_TIME).rem_euclid(1.0),
            look,
        })
    }

    /// Draws the effect of the cursor onto `image`, which shows the backgrounds of
    /// the cells. The text goes over the effect, thus draw the text after it.
    ///
    /// The effect is only around the cursor. A cursor that does not hide all of its
    /// cell thus shows the cell, and not the effect.
    pub fn draw_effect(&self, image: &mut RgbImage, layout: &FrameLayout) {
        let ink = self.ink(layout);
        let scale = layout.scale();
        let around = |place| 1.0 - coverage(ink.distance(place));
        match self.look.settings.effect {
            Effect::None => {}
            Effect::Glow => {
                let reach = GLOW_REACH * scale;
                let color = with_opacity(self.color, GLOW_OPACITY * self.opacity);
                cover(image, ink.shape.area(reach), color, |x, y| {
                    let near = (1.0 - ink.distance((x, y)) / reach).clamp(0.0, 1.0);
                    near * near * around((x, y))
                });
            }
            Effect::Shadow => {
                let blur = SHADOW_BLUR * scale;
                let color = with_opacity(SHADOW_COLOR, SHADOW_OPACITY * self.opacity);
                let shadow = Ink {
                    shape: ink
                        .shape
                        .moved(SHADOW_OFFSET * scale, SHADOW_OFFSET * scale),
                    ..ink
                };
                cover(image, shadow.shape.area(blur / 2.0), color, |x, y| {
                    let soft = (0.5 - shadow.distance((x, y)) / blur).clamp(0.0, 1.0);
                    soft * around((x, y))
                });
            }
        }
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
            let color = with_opacity((*red, *green, *blue), self.opacity);
            blend_pixel(image, place, color, part);
        }
    }

    /// What the cursor paints in the frame. It is always inside the cell.
    fn ink(&self, layout: &FrameLayout) -> Ink {
        let area = layout.cursor(self.column, self.row, &self.look);
        let radius = match self.look.settings.shape {
            CustomShape::Standard => 0.0,
            CustomShape::RoundedBlock => BLOCK_RADIUS * layout.scale(),
            // The box makes it half of its side.
            CustomShape::Circle => f64::INFINITY,
        };
        let still = RoundedBox::new(area, radius);
        let cell = RoundedBox::new(layout.cell(self.column, self.row), 0.0);
        let shape = match self.look.settings.animation {
            Animation::None => still,
            Animation::Pulse => {
                let size = PULSE_SIZE + (1.0 - PULSE_SIZE) * wave(self.turn);
                still.scaled_in(&cell, size)
            }
            Animation::Bounce => {
                // As a ball: fast at the bottom, and slow at the top.
                let height = (self.turn * std::f64::consts::PI).sin();
                still.scaled_in(&cell, BOUNCE_SIZE).lifted_in(&cell, height)
            }
        };
        Ink {
            shape,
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
#[derive(Clone, Copy)]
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

/// How much of a cursor with `look` the blink shows, from 0 to 1, `since_output`
/// seconds after the last output event, in a video that shows `fps` frames each
/// second. A hard blink is on for the first half of each blink, and then off. A
/// smooth blink fades out in the first half, and then it fades in. Each output event
/// starts the blink again, thus the cursor stays on while a program writes, as in a
/// terminal.
///
/// A video with less than 2 frames for each blink cannot show the blink, and each
/// frame can read the same part of it. The cursor then stays on.
fn blink_level(look: CursorLook, since_output: f64, fps: u32) -> f64 {
    let rate = look.settings.blink_rate.get();
    if !look.blink || f64::from(fps) < 2.0 * rate {
        return 1.0;
    }
    let part = (since_output * rate + BLINK_ROUNDING).rem_euclid(1.0);
    match look.settings.blink_style {
        BlinkStyle::Hard if part < 0.5 => 1.0,
        BlinkStyle::Hard => 0.0,
        BlinkStyle::Smooth => wave(part),
    }
}

/// A smooth wave from 1 at the start of a turn to 0 in the middle of it, and back to
/// 1 at its end. `part` is the part of the turn.
fn wave(part: f64) -> f64 {
    (1.0 + (part * std::f64::consts::TAU).cos()) / 2.0
}

#[cfg(test)]
mod tests;

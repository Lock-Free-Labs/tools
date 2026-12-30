//! The cursor of a frame: when it shows, where it is, and how it paints its cell.
//!
//! The video export draws the cursor by these rules, and the preview of `nle` obeys
//! them too. Thus the preview shows the cursor that the video has at the same time.
//! This module knows no pixel. The numbers of the look are in
//! [`cursor_design`](crate::cursor_design).

use image::Rgb;
use termstate::cursor_settings::{Animation, BlinkStyle, CustomShape, Fill, Size};
use termstate::{Cell, CursorLook, CursorShape, TerminalState};

use super::canvas::blend;
use super::cursor_design::{ANIMATION_TIME, BOUNCE_SIZE, PULSE_SIZE, TEXT_COLOR_OPACITY};
use super::highlight_layer::with_opacity;
use super::tmux::{adjust_coordinates_for_tmux, detect_tmux_layout, is_valid_cursor_position};
use super::video::color_similarity;

/// A part of a blink that is much larger than the rounding error in the time of a
/// frame, and much smaller than the part between two frames. It holds a frame at
/// the start of a half of a blink in that half.
const BLINK_ROUNDING: f64 = 1e-6;

/// The cursor of one frame that shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cursor {
    /// The column of its cell.
    pub column: usize,
    /// The row of its cell.
    pub row: usize,
    /// The color of the cursor. A cursor with no color of its own has the text
    /// color of its cell.
    pub color: (u8, u8, u8),
    /// How much the cursor hides what is below it, with its blink. It is above 0.
    pub opacity: f64,
    /// How the cursor paints its shape.
    pub paint: Paint,
    /// Where the animation puts the shape.
    pub motion: Motion,
    /// The settings that give the shape and the effect.
    pub look: CursorLook,
    /// The cell of the cursor.
    pub(super) cell: Cell,
    /// Tells if the character of the cell keeps its text color, thus the cursor goes
    /// below the text.
    pub(super) keeps_text_color: bool,
}

/// How a cursor paints its shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// It puts its color over all of the shape, with its opacity. A thin line hides
    /// too little of the character to show it in a different color, and a blank cell
    /// has no character.
    Color,
    /// It puts its color, with its opacity, over a line along the edge of the shape.
    Outline,
    /// It shows its part of the cell in two other colors. The opacity of the cursor is
    /// in these colors.
    Cell {
        /// The color of the character and of its underline: the text color or the
        /// background color of the cell.
        character: (u8, u8, u8),
        /// The background color of the cell with the color of the cursor mixed in.
        ground: (u8, u8, u8),
    },
}

/// Where an animation puts the shape of a cursor in its cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    /// The size of the shape, as a part of its full size. The middle of the cell is
    /// the point that does not move.
    pub size: f64,
    /// The height of the shape in the cell: 0 at the bottom, and 1 at the top.
    /// `None` leaves the shape at its place.
    pub height: Option<f64>,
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
        let (text, background) = terminal.resolve_cell_colors(cell);
        let color = look.color.unwrap_or(text);
        let (paint, keeps_text_color) =
            Paint::of(look, cell.ch, [text, background], (color, opacity));
        Some(Self {
            column,
            row,
            color,
            opacity,
            paint,
            motion: Motion::at(
                look.settings.animation,
                (since_output / ANIMATION_TIME).rem_euclid(1.0),
            ),
            look,
            cell: cell.clone(),
            keeps_text_color,
        })
    }
}

impl Paint {
    /// The paint of a cursor with `look` on a cell that shows `character`, and whether
    /// that character keeps its text color. `text` and `background` are the colors of the
    /// cell. `color` and `opacity` are those of the cursor.
    ///
    /// The character has the background color of the cell. But below a light cursor it
    /// keeps its text color, when that color has more contrast to the ground.
    fn of(
        look: CursorLook,
        character: char,
        [text, background]: [(u8, u8, u8); 2],
        (color, opacity): ((u8, u8, u8), f64),
    ) -> (Self, bool) {
        let settings = &look.settings;
        let is_thin_line = settings.shape == CustomShape::Standard
            && look.shape != CursorShape::Block
            && settings.size == Size::Thin;
        if is_thin_line {
            return (Self::Color, false);
        }
        if settings.fill == Fill::Outline {
            return (Self::Outline, false);
        }
        if matches!(character, ' ' | '\0') {
            return (Self::Color, false);
        }
        let (red, green, blue) = background;
        let color = with_opacity(color, opacity);
        let Rgb([red, green, blue]) = blend(Rgb([red, green, blue]), color, u8::MAX);
        let ground = (red, green, blue);
        let keeps_text_color = opacity < TEXT_COLOR_OPACITY
            && color_similarity(text, ground) > color_similarity(background, ground);
        let character = if keeps_text_color { text } else { background };
        (Self::Cell { character, ground }, keeps_text_color)
    }
}

impl Motion {
    /// The motion of `animation` at `turn`, the part of its time that is complete, from
    /// 0 to 1.
    fn at(animation: Animation, turn: f64) -> Self {
        let (size, height) = match animation {
            Animation::None => (1.0, None),
            Animation::Pulse => (PULSE_SIZE + (1.0 - PULSE_SIZE) * wave(turn), None),
            // As a ball: fast at the bottom, and slow at the top.
            Animation::Bounce => (BOUNCE_SIZE, Some((turn * std::f64::consts::PI).sin())),
        };
        Self { size, height }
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

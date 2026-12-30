//! The cursor of the preview as CSS.
//!
//! [`termvideo::cursor`] tells when the cursor shows, and how it paints its cell. Thus
//! the preview shows the cursor that a video has at the time of the playhead. This
//! module only writes that cursor as CSS, because the web view draws the text of the
//! preview, and the font of the web view gives the size of a cell.

use std::fmt;
use std::ops::{Add, Mul};

use termstate::cursor_settings::{CustomShape, Effect, Size};
use termstate::{CursorLook, CursorShape};
use termvideo::cursor::{Cursor, Motion, Paint};
use termvideo::cursor_design::{
    BLOCK_RADIUS, CSS_GLOW_BLUR, CSS_GLOW_OPACITY, CSS_GLOW_SPREAD, CSS_SHADOW_BLUR, GLOW_REACH,
    LINE, SHADOW_BLUR, SHADOW_OFFSET, SHADOW_OPACITY,
};

use super::screen::{hex, Rgb, Style};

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
    /// The CSS declarations of the glow or of the shadow, in the same box. It goes over
    /// the background of each cell and below the text of each cell.
    pub effect: Option<String>,
}

impl Mark {
    /// The mark of `cursor` on a run that shows `character` in `style`. The cell of the
    /// cursor is `offset` cells after the start of the run.
    pub fn new(cursor: &Cursor, style: Style, character: char, offset: usize) -> Self {
        let place = Place::of(cursor);
        let Place { sides, radius } = &place;
        let (color, opacity) = (hex(cursor.color), Number(cursor.opacity));
        let (text, shape) = match cursor.paint {
            Paint::Color => (
                String::new(),
                format!("{place};background-color:{color};opacity:{opacity}"),
            ),
            Paint::Outline => (
                String::new(),
                format!("{place};border:{} solid {color};opacity:{opacity}", line()),
            ),
            // A copy of the cell in the two colors. The shape is the part of the copy
            // that shows, thus the character stays at its place.
            Paint::Cell {
                character: foreground,
                ground: background,
            } => {
                let copy = Style {
                    foreground,
                    background,
                    ..style
                };
                (
                    character.to_string(),
                    format!("{};clip-path:inset({sides} round {radius})", copy.css()),
                )
            }
        };
        Self {
            offset,
            text,
            shape,
            effect: effect(cursor, &place),
        }
    }
}

/// The color of a shadow.
const SHADOW_COLOR: Rgb = (0, 0, 0);

/// The CSS declarations of the effect of `cursor` around the shape at `place`, or `None`
/// when the cursor has no effect.
///
/// A `box-shadow` does not go below its own box. Thus a cursor with an opacity shows its
/// cell, and not the effect, as in a video.
fn effect(cursor: &Cursor, place: &Place) -> Option<String> {
    let em = |length: f64| format!("{}em", Number(length));
    let (shadow, opacity) = match cursor.look.settings.effect {
        Effect::None => return None,
        Effect::Glow => (
            format!(
                "0 0 {} {} {}",
                em(GLOW_REACH * CSS_GLOW_BLUR),
                em(GLOW_REACH * CSS_GLOW_SPREAD),
                hex(cursor.color)
            ),
            CSS_GLOW_OPACITY,
        ),
        Effect::Shadow => (
            format!(
                "{offset} {offset} {} {}",
                em(SHADOW_BLUR * CSS_SHADOW_BLUR),
                hex(SHADOW_COLOR),
                offset = em(SHADOW_OFFSET)
            ),
            SHADOW_OPACITY,
        ),
    };
    let opacity = Number(opacity * cursor.opacity);
    Some(match cursor.paint {
        // An outline is empty, thus the effect is also on the inner side of its line.
        Paint::Outline => format!(
            "{place};border:{} solid transparent;box-shadow:{shadow}, inset {shadow};\
             opacity:{opacity}",
            line()
        ),
        Paint::Color | Paint::Cell { .. } => {
            format!("{place};box-shadow:{shadow};opacity:{opacity}")
        }
    })
}

/// Where the shape of a cursor is in its cell. It displays as CSS declarations.
struct Place {
    sides: Sides,
    /// The radius of the corners.
    radius: String,
}

impl Place {
    /// The place of the shape of `cursor`, with its animation.
    fn of(cursor: &Cursor) -> Self {
        let size = cursor.motion.size;
        Self {
            sides: Sides::of(cursor.look).moved(cursor.motion),
            radius: match cursor.look.settings.shape {
                CustomShape::Standard => "0".to_string(),
                CustomShape::RoundedBlock => format!("{}em", Number(BLOCK_RADIUS * size)),
                // The web view makes a radius that is too large half of the side.
                CustomShape::Circle => "1ch".to_string(),
            },
        }
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "inset:{};border-radius:{}", self.sides, self.radius)
    }
}

/// The distances from the sides of the cell to a shape in it. They display in the
/// order of CSS: top, right, bottom, left.
#[derive(Clone, Copy, Default)]
struct Sides {
    top: Length,
    right: Length,
    bottom: Length,
    left: Length,
}

impl Sides {
    /// The sides of the shape of a cursor with `look` and no animation. The video has
    /// the same shapes in pixels, in `FrameLayout::cursor` of `termvideo`.
    fn of(look: CursorLook) -> Self {
        // What a line of the size of the cursor leaves of the cell.
        let rest = match look.settings.size {
            Size::Thin => Length {
                cell: 1.0,
                line: -1.0,
                ..Length::default()
            },
            Size::Half => Length::part_of_cell(0.5),
            Size::Full => Length::default(),
        };
        match (look.settings.shape, look.shape) {
            (CustomShape::RoundedBlock, _) | (CustomShape::Standard, CursorShape::Block) => {
                Self::default()
            }
            // As wide as the cell, and in the middle of it.
            (CustomShape::Circle, _) => {
                let above_or_below = Length {
                    cell: 0.5,
                    width: -0.5,
                    ..Length::default()
                };
                Self {
                    top: above_or_below,
                    bottom: above_or_below,
                    ..Self::default()
                }
            }
            (CustomShape::Standard, CursorShape::Underline) => Self {
                top: rest,
                ..Self::default()
            },
            (CustomShape::Standard, CursorShape::Bar) => Self {
                right: rest,
                ..Self::default()
            },
        }
    }

    /// These sides after `motion`.
    fn moved(self, Motion { size, height }: Motion) -> Self {
        // The middle of the cell stays, thus a side moves toward a half of the cell.
        let sized = |side: Length| Length::part_of_cell(0.5 * (1.0 - size)) + side * size;
        let Self {
            top,
            right,
            bottom,
            left,
        } = self;
        let [top, right, bottom, left] = [top, right, bottom, left].map(sized);
        let (top, bottom) = match height {
            None => (top, bottom),
            // The room above and below the shape, with its part below the shape.
            Some(height) => {
                let room = top + bottom;
                (room * (1.0 - height), room * height)
            }
        };
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

impl fmt::Display for Sides {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            top,
            right,
            bottom,
            left,
        } = self;
        write!(f, "{top} {right} {bottom} {left}")
    }
}

/// A length in a cell: the sum of its three parts. Only the web view knows how long
/// each part is, because it knows the font.
#[derive(Clone, Copy, Default)]
struct Length {
    /// The part of the side of the cell, which is 1.
    cell: f64,
    /// The number of thin lines.
    line: f64,
    /// The number of cell widths.
    width: f64,
}

impl Length {
    /// The length that is `cell` of the side of the cell.
    fn part_of_cell(cell: f64) -> Self {
        Self {
            cell,
            ..Self::default()
        }
    }
}

impl Add for Length {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            cell: self.cell + other.cell,
            line: self.line + other.line,
            width: self.width + other.width,
        }
    }
}

impl Mul<f64> for Length {
    type Output = Self;

    fn mul(self, factor: f64) -> Self {
        Self {
            cell: self.cell * factor,
            line: self.line * factor,
            width: self.width * factor,
        }
    }
}

impl fmt::Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut sum = format!("{}%", Number(self.cell * 100.0));
        if self.line == 0.0 && self.width == 0.0 {
            return f.write_str(&sum);
        }
        if self.line != 0.0 {
            sum.push_str(&format!(" + {} * {}", Number(self.line), line()));
        }
        if self.width != 0.0 {
            sum.push_str(&format!(" + {}ch", Number(self.width)));
        }
        write!(f, "calc({sum})")
    }
}

/// The thickness of a thin line. It is at least 1 pixel, as in a video.
fn line() -> String {
    format!("max(1px, {}em)", Number(LINE))
}

/// A number of a CSS value, with at most 4 digits after the point. It has no exponent.
struct Number(f64);

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const STEPS: f64 = 10_000.0;
        // The sum changes only -0.0 to 0.0.
        write!(f, "{}", (self.0 * STEPS).round() / STEPS + 0.0)
    }
}

#[cfg(test)]
mod tests;

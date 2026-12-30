//! The draw of the cursor onto a frame. The module [`cursor`](super::cursor) tells
//! when the cursor shows, and how it paints its cell.

use image::{Rgb, RgbImage};
use imageproc::drawing::draw_text_mut;
use termstate::cursor_settings::{CustomShape, Effect};

use super::canvas::blend_pixel;
use super::cursor::{Cursor, Paint};
use super::cursor_design::{
    BLOCK_RADIUS, GLOW_OPACITY, GLOW_REACH, SHADOW_BLUR, SHADOW_OFFSET, SHADOW_OPACITY,
};
use super::highlight_layer::{cover, part_of_255, with_opacity};
use super::layout::{FrameLayout, PixelBox, TEXT_SIZE};
use super::rounded_box::{coverage, RoundedBox};
use super::video::FontManager;

/// The color of a shadow.
const SHADOW_COLOR: (u8, u8, u8) = (0, 0, 0);

impl Cursor {
    /// Draws the part of the cursor that goes below the text onto `image`, which
    /// shows the backgrounds of the cells. Draw the text after it. This part is
    /// the effect of the cursor. It is also the ground of a filled cursor, when
    /// the character of the cell keeps its text color.
    ///
    /// The effect is on each pixel that the cursor does not paint, thus it also shows
    /// inside an outline. A light cursor shows its cell, and not the effect.
    pub(super) fn draw_below_text(&self, image: &mut RgbImage, layout: &FrameLayout) {
        let ink = self.ink(layout);
        let text_size = TEXT_SIZE * layout.scale();
        let around = |place| 1.0 - coverage(ink.distance(place));
        match self.look.settings.effect {
            Effect::None => {}
            Effect::Glow => {
                let reach = GLOW_REACH * text_size;
                let color = with_opacity(self.color, GLOW_OPACITY * self.opacity);
                cover(image, ink.shape.area(reach), color, |x, y| {
                    let near = (1.0 - ink.distance((x, y)) / reach).clamp(0.0, 1.0);
                    near * near * around((x, y))
                });
            }
            Effect::Shadow => {
                let blur = SHADOW_BLUR * text_size;
                let color = with_opacity(SHADOW_COLOR, SHADOW_OPACITY * self.opacity);
                let shadow = Ink {
                    shape: ink
                        .shape
                        .moved(SHADOW_OFFSET * text_size, SHADOW_OFFSET * text_size),
                    ..ink
                };
                cover(image, shadow.shape.area(blur / 2.0), color, |x, y| {
                    let soft = (0.5 - shadow.distance((x, y)) / blur).clamp(0.0, 1.0);
                    soft * around((x, y))
                });
            }
        }
        if self.keeps_text_color() {
            self.cover_cell(image, layout, &ink);
        }
    }

    /// Draws the part of the cursor that goes over the text onto `image`, which
    /// shows the cells of the terminal.
    ///
    /// When the character of the cell keeps its text color, this draws nothing,
    /// because the cursor is below the text.
    pub(super) fn draw_above_text(
        &self,
        image: &mut RgbImage,
        layout: &FrameLayout,
        fonts: &mut FontManager,
    ) {
        if self.keeps_text_color() {
            return;
        }
        let ink = self.ink(layout);
        let Paint::Cell { character, ground } = self.paint else {
            self.cover_cell(image, layout, &ink);
            return;
        };
        let cell = layout.cell(self.column, self.row);
        let covered = self.covered_cell(cell, [character, ground], layout, fonts);
        for (x, y, Rgb([red, green, blue])) in covered.enumerate_pixels() {
            let place = (cell.left.saturating_add(x), cell.top.saturating_add(y));
            let part = part_of_255(coverage(ink.distance(place)));
            let color = with_opacity((*red, *green, *blue), 1.0);
            blend_pixel(image, place, color, part);
        }
    }

    /// Tells if the character of the cell keeps its text color, thus the cursor goes
    /// below the text.
    fn keeps_text_color(&self) -> bool {
        matches!(self.paint, Paint::Cell { character, .. } if character == self.text)
    }

    /// Mixes the color of the cursor into the pixels of `ink`, with the opacity of
    /// the cursor.
    fn cover_cell(&self, image: &mut RgbImage, layout: &FrameLayout, ink: &Ink) {
        let cell = layout.cell(self.column, self.row);
        let color = with_opacity(self.color, self.opacity);
        cover(image, cell, color, |x, y| coverage(ink.distance((x, y))));
    }

    /// What the cursor paints in the frame. It is always inside the cell.
    fn ink(&self, layout: &FrameLayout) -> Ink {
        let area = layout.cursor(self.column, self.row, &self.look);
        let radius = match self.look.settings.shape {
            CustomShape::Standard => 0.0,
            CustomShape::RoundedBlock => BLOCK_RADIUS * TEXT_SIZE * layout.scale(),
            // The box makes it half of its side.
            CustomShape::Circle => f64::INFINITY,
        };
        let still = RoundedBox::new(area, radius);
        let cell = RoundedBox::new(layout.cell(self.column, self.row), 0.0);
        let sized = still.scaled_in(&cell, self.motion.size);
        Ink {
            shape: match self.motion.height {
                None => sized,
                Some(height) => sized.lifted_in(&cell, height),
            },
            outline: match self.paint {
                Paint::Outline => Some(f64::from(layout.cursor_line())),
                Paint::Color | Paint::Cell { .. } => None,
            },
        }
    }

    /// The picture of `cell` that shows the character and its underline in the color
    /// `character` on the color `ground`. The draw of the cursor takes the pixels of its
    /// shape out of this picture.
    fn covered_cell(
        &self,
        cell: PixelBox,
        [character, ground]: [(u8, u8, u8); 2],
        layout: &FrameLayout,
        fonts: &mut FontManager,
    ) -> RgbImage {
        let rgb = |(red, green, blue)| Rgb([red, green, blue]);
        let (width, height) = cell.size();
        let mut picture = RgbImage::from_pixel(width, height, rgb(ground));
        draw_text_mut(
            &mut picture,
            rgb(character),
            0,
            0,
            layout.text_size(),
            fonts.get_best_font_for_char(self.cell.ch),
            &self.cell.ch.to_string(),
        );
        if self.cell.underline {
            let line = layout.underline(self.column, self.row);
            // The place of the line in the picture, which holds only the cell.
            let line = PixelBox {
                left: line.left.saturating_sub(cell.left),
                top: line.top.saturating_sub(cell.top),
                right: line.right.saturating_sub(cell.left),
                bottom: line.bottom.saturating_sub(cell.top),
            };
            let color = with_opacity(character, 1.0);
            cover(&mut picture, line, color, |_, _| 1.0);
        }
        picture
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

#[cfg(test)]
mod tests;

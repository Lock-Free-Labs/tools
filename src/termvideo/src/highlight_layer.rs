//! The highlights of a video: marks over a region of the terminal for a time.
//!
//! The web export is the reference for each mark (`highlightStyle` in
//! `src/beta/src/export/web.rs`).

use std::ops::RangeInclusive;

use image::RgbImage;

use super::canvas::{blend_pixel, Color};
use super::layout::{FrameLayout, PixelBox};
use crate::annotation::{
    highlights_in_draw_order, opacity, to_channel, Annotation, Highlight, HighlightAnnotation,
};

/// The black of a dim area at full opacity, as in the web export.
const DIM_COLOR: (u8, u8, u8) = (0, 0, 0);

/// The largest opacity of a dim area, as in the web export.
const DIM_OPACITY: f64 = 0.6;

/// The highlights of one video.
pub struct HighlightLayer {
    marks: Vec<HighlightAnnotation>,
    /// The size of the terminal.
    columns: u16,
    rows: u16,
}

impl HighlightLayer {
    /// The highlights of `annotations` for a terminal of `columns` and `rows`.
    ///
    /// [`highlights_in_draw_order`] gives the highlights that show, and their
    /// order.
    pub fn new(annotations: &[Annotation], columns: u16, rows: u16) -> Self {
        Self {
            marks: highlights_in_draw_order(annotations),
            columns,
            rows,
        }
    }

    /// Draws onto `frame` each highlight that shows at `time`. The part of a mark
    /// that is outside the frame does not show.
    pub fn draw(&self, frame: &mut RgbImage, time: f64, layout: &FrameLayout) {
        for mark in &self.marks {
            let opacity = opacity(mark, time);
            if opacity <= 0.0 {
                continue;
            }
            match mark.highlight {
                Highlight::Rows {
                    first_row,
                    last_row,
                } => {
                    let clear = cells(first_row, last_row, self.rows);
                    self.dim_around(frame, layout, clear, opacity);
                }
                Highlight::Box { .. } | Highlight::Arrow { .. } => {}
            }
        }
    }

    /// Dims the cells above and below the rows `clear`.
    fn dim_around(
        &self,
        frame: &mut RgbImage,
        layout: &FrameLayout,
        clear: RangeInclusive<u16>,
        opacity: f64,
    ) {
        let columns = cells(0, u16::MAX, self.columns);
        let screen = layout.region(columns.clone(), cells(0, u16::MAX, self.rows));
        let clear = layout.region(columns, clear);
        let color = with_opacity(DIM_COLOR, DIM_OPACITY * opacity);
        for area in [
            PixelBox {
                bottom: clear.top,
                ..screen
            },
            PixelBox {
                top: clear.bottom,
                ..screen
            },
        ] {
            cover(frame, area, color, |_, _| 1.0);
        }
    }
}

/// The rows or the columns from `first` to `last` of a screen that has `count` of
/// them. One outside the screen becomes the last one, and a region that ends
/// before its start gets its first one.
fn cells(first: u16, last: u16, count: u16) -> RangeInclusive<u16> {
    let end = count.saturating_sub(1);
    let first = first.min(end);
    first..=last.min(end).max(first)
}

/// `color` with the alpha of `opacity`, which is from 0 to 1.
fn with_opacity((red, green, blue): (u8, u8, u8), opacity: f64) -> Color {
    Color {
        red,
        green,
        blue,
        alpha: part_of_255(opacity),
    }
}

/// A part from 0 to 1 as a part of 255.
fn part_of_255(part: f64) -> u8 {
    to_channel(part * f64::from(u8::MAX))
}

/// Blends `color` onto the pixels of `area` that are in `frame`. `coverage` gives
/// the part of the pixel at `(x, y)` of the frame that the color covers, from 0
/// to 1.
fn cover(frame: &mut RgbImage, area: PixelBox, color: Color, coverage: impl Fn(u32, u32) -> f64) {
    for y in area.top..area.bottom.min(frame.height()) {
        for x in area.left..area.right.min(frame.width()) {
            blend_pixel(frame, (x, y), color, part_of_255(coverage(x, y)));
        }
    }
}

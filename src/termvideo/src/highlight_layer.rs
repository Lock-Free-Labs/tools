//! The highlights of a video: marks over a region of the terminal for a time.
//!
//! The web export is the reference for each mark (`highlightStyle` in
//! `src/beta/src/export/web.rs`).

use std::ops::RangeInclusive;

use image::RgbImage;

use super::annotation_layer::rounded_box_coverage;
use super::canvas::{blend_pixel, Color};
use super::layout::{to_pixels, FrameLayout, PixelBox, CELL_HEIGHT, SCALE};
use crate::annotation::{
    highlights_in_draw_order, opacity, parse_color, to_channel, Annotation, ArrowDirection,
    Highlight, HighlightAnnotation,
};

/// The black of a dim area at full opacity, as in the web export.
const DIM_COLOR: (u8, u8, u8) = (0, 0, 0);

/// The largest opacity of a dim area, as in the web export.
const DIM_OPACITY: f64 = 0.6;

/// The width of the border of a box, in pixels: 2 CSS pixels of the web export.
const BOX_BORDER: f64 = 2.0 * SCALE as f64;

/// The radius of the outer corners of that border, in pixels: 3 CSS pixels.
const BOX_RADIUS: f64 = 3.0 * SCALE as f64;

/// The width of an arrow, in pixels.
const ARROW_WIDTH: f64 = CELL_HEIGHT as f64;

/// The length of an arrow, in pixels.
const ARROW_LENGTH: f64 = 3.0 * CELL_HEIGHT as f64;

/// The length of the head of an arrow, as a part of the length of the arrow. This
/// value and the next one are the `clip-path` of the web export.
const HEAD_LENGTH: f64 = 0.4;

/// The width of the shaft of an arrow, as a part of the width of the arrow.
const SHAFT_WIDTH: f64 = 0.3;

/// The number of points in each axis of a pixel that tell how much of the pixel an
/// arrow covers.
const SAMPLES: u32 = 4;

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
            // As in a browser, a text that is not a color draws nothing.
            let color_of = |text| parse_color(text).map(|color| with_opacity(color, opacity));
            match &mark.highlight {
                Highlight::Rows {
                    first_row,
                    last_row,
                } => {
                    let clear = cells(*first_row, *last_row, self.rows);
                    self.dim_around(frame, layout, clear, opacity);
                }
                Highlight::Box {
                    first_row,
                    last_row,
                    first_column,
                    last_column,
                    color,
                } => {
                    let region = layout.region(
                        cells(*first_column, *last_column, self.columns),
                        cells(*first_row, *last_row, self.rows),
                    );
                    if let Some(color) = color_of(color) {
                        draw_border(frame, region, layout.scale(), color);
                    }
                }
                Highlight::Arrow {
                    row,
                    column,
                    direction,
                    color,
                } => {
                    let cell = layout.region(
                        cells(*column, *column, self.columns),
                        cells(*row, *row, self.rows),
                    );
                    if let Some(color) = color_of(color) {
                        let arrow = Arrow::new(cell, *direction, layout.scale());
                        cover(frame, arrow.area(), color, |x, y| arrow.coverage(x, y));
                    }
                }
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

/// An arrow whose tip touches the edge of a cell. Each length is in pixels.
struct Arrow {
    /// The place of the tip.
    tip: (f64, f64),
    /// The step of one pixel from the tip to the tail.
    back: (f64, f64),
    length: f64,
    width: f64,
}

impl Arrow {
    /// The arrow that points at `cell` in `direction`. The tip is in the middle of
    /// the side that the arrow comes from. `scale` is the scale of the frame.
    fn new(cell: PixelBox, direction: ArrowDirection, scale: f64) -> Self {
        let [left, top, right, bottom] =
            [cell.left, cell.top, cell.right, cell.bottom].map(f64::from);
        let middle = ((left + right) / 2.0, (top + bottom) / 2.0);
        let (tip, back) = match direction {
            ArrowDirection::Up => ((middle.0, bottom), (0.0, 1.0)),
            ArrowDirection::Down => ((middle.0, top), (0.0, -1.0)),
            ArrowDirection::Left => ((right, middle.1), (1.0, 0.0)),
            ArrowDirection::Right => ((left, middle.1), (-1.0, 0.0)),
        };
        Self {
            tip,
            back,
            length: ARROW_LENGTH * scale,
            width: ARROW_WIDTH * scale,
        }
    }

    /// The box of the pixels that the arrow can cover. The part of the arrow before
    /// the first pixel of the frame is not in the box.
    fn area(&self) -> PixelBox {
        let ends = |tip: f64, back: f64, across: f64| {
            let tail = tip + back * self.length;
            let half = across.abs() * self.width / 2.0;
            (
                to_pixels((tip.min(tail) - half).floor()),
                to_pixels((tip.max(tail) + half).ceil()),
            )
        };
        let (left, right) = ends(self.tip.0, self.back.0, self.back.1);
        let (top, bottom) = ends(self.tip.1, self.back.1, self.back.0);
        PixelBox {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The part of the pixel at `(x, y)` that the arrow covers, from 0 to 1.
    fn coverage(&self, x: u32, y: u32) -> f64 {
        let places = |start: u32| {
            (0..SAMPLES)
                .map(move |index| f64::from(start) + (f64::from(index) + 0.5) / f64::from(SAMPLES))
        };
        let covered = places(y)
            .flat_map(|y| places(x).map(move |x| (x, y)))
            .filter(|point| self.holds(*point))
            .count();
        covered as f64 / f64::from(SAMPLES * SAMPLES)
    }

    /// Tells if the point at `(x, y)` is in the arrow: in the triangle of its head,
    /// or in its shaft.
    fn holds(&self, (x, y): (f64, f64)) -> bool {
        let (right, down) = (x - self.tip.0, y - self.tip.1);
        let behind = right * self.back.0 + down * self.back.1;
        let beside = (right * self.back.1 - down * self.back.0).abs();
        let head = HEAD_LENGTH * self.length;
        let width = if behind < head {
            self.width * behind / head
        } else {
            self.width * SHAFT_WIDTH
        };
        (0.0..self.length).contains(&behind) && beside < width / 2.0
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

/// Draws a border around `region`, outside its pixels, with round outer corners.
/// The border is at least 1 pixel thick. `scale` is the scale of the frame.
fn draw_border(frame: &mut RgbImage, region: PixelBox, scale: f64, color: Color) {
    let border = to_pixels(BOX_BORDER * scale).max(1);
    let outer = PixelBox {
        left: region.left.saturating_sub(border),
        top: region.top.saturating_sub(border),
        right: region.right.saturating_add(border),
        bottom: region.bottom.saturating_add(border),
    };
    // The lines at the top and at the bottom hold the corners.
    for line in [
        PixelBox {
            bottom: region.top,
            ..outer
        },
        PixelBox {
            top: region.bottom,
            ..outer
        },
        PixelBox {
            left: outer.left,
            right: region.left,
            ..region
        },
        PixelBox {
            left: region.right,
            right: outer.right,
            ..region
        },
    ] {
        cover(frame, line, color, |x, y| {
            let place = (x.saturating_sub(outer.left), y.saturating_sub(outer.top));
            rounded_box_coverage(place, outer.size(), BOX_RADIUS * scale)
        });
    }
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

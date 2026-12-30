//! The draw of a zoom: the dim of the cells outside its region, and the scale of
//! the terminal. The module [`zoom`](crate::zoom) holds the rules of the view.

use std::ops::Range;

use image::{Rgb, RgbImage};

use super::highlight_layer::{cover, with_opacity, DIM_COLOR};
use super::layout::{to_pixels, FrameLayout};
use super::video::Grid;
use crate::annotation::to_channel;
use crate::zoom::View;

/// Puts black over each cell of the terminal that `view` makes dim.
pub fn dim(frame: &mut RgbImage, layout: &FrameLayout, view: &View) {
    let (columns, rows) = layout.screen();
    for row in 0..rows {
        for column in 0..columns {
            let opacity = view.dim(column, row);
            if opacity > 0.0 {
                let cell = layout.cell(usize::from(column), usize::from(row));
                cover(frame, cell, with_opacity(DIM_COLOR, opacity), |_, _| 1.0);
            }
        }
    }
}

/// The place of the terminal of `layout` in `view`. A cell can be outside the area
/// of the terminal, and the view then cuts it.
pub fn grid(layout: &FrameLayout, view: &View) -> Grid {
    let grid = layout.grid();
    Grid {
        left: grid.left + view.left * grid.cell_width,
        top: grid.top + view.top * grid.cell_height,
        cell_width: grid.cell_width * view.scale,
        cell_height: grid.cell_height * view.scale,
        text_size: grid.text_size * view.scale,
    }
}

/// The frame of the video that shows `picture` with its terminal in `view`. It has
/// the [size of the frame](FrameLayout::frame_size), which can cut the terminal.
/// The view cuts each part outside the area of the terminal. `background` fills the
/// other pixels, thus a mark that goes into the margin of `picture` does not show.
///
/// `picture` must hold the full area of the terminal, as a picture of
/// [`FrameLayout::with_full_terminal`] does.
pub fn scaled(
    picture: &RgbImage,
    layout: &FrameLayout,
    view: &View,
    (red, green, blue): (u8, u8, u8),
) -> RgbImage {
    let area = layout.terminal();
    let (from, to) = (layout.grid(), grid(layout, view));
    let (width, height) = layout.frame_size();
    let columns = samples(
        area.left..area.right,
        width,
        (from.left, to.left),
        view.scale,
    );
    let rows = samples(
        area.top..area.bottom,
        height,
        (from.top, to.top),
        view.scale,
    );

    let mut shown = RgbImage::from_pixel(width, height, Rgb([red, green, blue]));
    for row in &rows {
        for column in &columns {
            let [upper, lower] = [row.first, row.second].map(|y| {
                let Rgb(first) = *picture.get_pixel(column.first, y);
                let Rgb(second) = *picture.get_pixel(column.second, y);
                channel_pairs(first, second)
                    .map(|(first, second)| mix(first.into(), second.into(), column.part))
            });
            let color = channel_pairs(upper, lower)
                .map(|(upper, lower)| to_channel(mix(upper, lower, row.part)));
            shown.put_pixel(column.place, row.place, Rgb(color));
        }
    }
    shown
}

/// Where the color of one column or one row of a scaled picture comes from: two
/// columns or rows of the picture before the scale, which are next to each other.
struct Sample {
    /// The place in the scaled picture.
    place: u32,
    first: u32,
    second: u32,
    /// How much of the color comes from `second`, from 0 to 1.
    part: f64,
}

/// The sample of each place of `area` in one axis that is in a frame of `size`
/// pixels. The screen starts at `from` before the scale, and at `to` after it. A
/// place outside `area` gives its nearest place inside, thus no color comes from
/// the margin.
fn samples(area: Range<u32>, size: u32, (from, to): (f64, f64), scale: f64) -> Vec<Sample> {
    let start = area.start;
    let last = area.end.saturating_sub(1).max(start);
    let shown = start..area.end.min(size);
    shown
        .map(|place| {
            // The color of a pixel is the color at its middle.
            let middle = f64::from(place) + 0.5;
            let source = (middle - to) / scale + from - 0.5;
            let source = source.clamp(start.into(), last.into());
            let first = to_pixels(source.floor());
            Sample {
                place,
                first,
                second: first.saturating_add(1).min(last),
                part: source - source.floor(),
            }
        })
        .collect()
}

/// The value that is at `part` of the way from `first` to `second`.
fn mix(first: f64, second: f64, part: f64) -> f64 {
    first + (second - first) * part
}

/// The channels of two colors, one pair for each channel.
fn channel_pairs<T>([r1, g1, b1]: [T; 3], [r2, g2, b2]: [T; 3]) -> [(T, T); 3] {
    [(r1, r2), (g1, g2), (b1, b2)]
}

#[cfg(test)]
mod tests {
    use image::{imageops::crop_imm, Rgb, RgbImage};

    use super::scaled;
    use crate::layout::{Bands, FrameLayout};
    use crate::zoom::{Zoom, ZoomRegion, ZoomTrack};

    /// The picture of a zoom has the size of the frame, thus the export computes no
    /// pixel that the frame then cuts. Its colors still come from the full terminal:
    /// at the right edge of this frame, they come from a place 28 px outside it.
    #[test]
    fn a_scaled_picture_holds_only_the_pixels_of_the_frame() {
        const FRAME: (u32, u32) = (300, 250);
        let (columns, rows) = (20, 6);
        let layout = |resolution| FrameLayout::new(columns, rows, Bands::default(), resolution);
        let zoom = Zoom {
            start: 0.0,
            duration: 1.0,
            level: 2.0,
            region: ZoomRegion {
                first_row: 3,
                last_row: 4,
                first_column: 8,
                last_column: 13,
            },
            transition_duration: 0.0,
        };
        let view = ZoomTrack::new(&[zoom], columns, rows).view_at(0.5);
        let shown = |layout: &FrameLayout| {
            let (width, height) = layout.size();
            // Each pixel has a color that is different from the color of its neighbors.
            let picture = RgbImage::from_fn(width, height, |x, y| {
                Rgb([x % 251, y % 241, (x + y) % 239].map(|value| value.to_le_bytes()[0]))
            });
            scaled(&picture, layout, &view, (1, 2, 3))
        };

        let full = shown(&layout(None));
        let cut = shown(&layout(Some(FRAME)).with_full_terminal());

        assert_eq!(cut.dimensions(), FRAME);
        let expected = crop_imm(&full, 0, 0, FRAME.0, FRAME.1).to_image();
        assert!(cut == expected, "the pixels differ");
    }
}

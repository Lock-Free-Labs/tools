//! The geometry of a video frame: where the terminal, its cells, and the
//! annotations go.

use std::ops::RangeInclusive;

use ab_glyph::PxScale;
use termstate::cursor_settings::{CustomShape, Size};
use termstate::{CursorLook, CursorShape};

use crate::video::Grid;

/// The number of pixels for one unit of the frame design. The frames are at 4
/// times the design size, for sharp text. A CSS pixel of the web export is about
/// one unit.
pub const SCALE: u32 = 4;

/// The width of a cell, in pixels: 0.25 units tighter than the design.
pub const CELL_WIDTH: u32 = 6 * SCALE - 1;

/// The height of a cell, in pixels: 0.25 units looser than the design.
pub const CELL_HEIGHT: u32 = 13 * SCALE + 1;

/// The size of the terminal text, in pixels.
pub const TEXT_SIZE: f64 = 12.0 * SCALE as f64;

/// The space to the left of the terminal and above it, in pixels.
const MARGIN: u32 = 20 * SCALE;

/// The sum of the two margins of each axis, in pixels.
const MARGINS: u32 = 80 * SCALE;

/// The thickness of an underline, in pixels.
const UNDERLINE_HEIGHT: u32 = SCALE;

/// The distance from the top of an underline to the bottom of its cell.
const UNDERLINE_RISE: u32 = 2 * SCALE;

/// The thickness of a thin underline cursor and of a thin bar cursor, in pixels.
const CURSOR_LINE: u32 = SCALE;

/// The space above and below the annotation box of a band, in pixels.
const BAND_GAP: f64 = 5.0 * SCALE as f64;

/// The largest area of a picture that FFmpeg opens, in pixels. FFmpeg adds
/// [`AREA_PADDING`] to the width and to the height before it multiplies them.
const MAX_PADDED_AREA: u32 = i32::MAX.unsigned_abs() / 8;

/// See [`MAX_PADDED_AREA`].
const AREA_PADDING: u32 = 128;

/// The place of an annotation box in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In the band above the terminal.
    Above,
    /// In the band below the terminal.
    Below,
    /// Over the terminal, with the top-left corner of the box on this cell.
    Cell { column: u16, row: u16 },
}

impl Place {
    /// The width that an annotation box can have here, beside a terminal of
    /// `columns`: first up to the right edge of the terminal, and then up to
    /// the right edge of the frame.
    pub fn free_widths(self, columns: u16) -> (f64, f64) {
        let terminal = f64::from(columns) * f64::from(CELL_WIDTH);
        match self {
            Self::Above | Self::Below => (terminal, terminal + f64::from(MARGINS)),
            Self::Cell { column, .. } => {
                let free = terminal - f64::from(column) * f64::from(CELL_WIDTH);
                (free, free + f64::from(MARGINS - MARGIN))
            }
        }
    }
}

/// The height of the tallest annotation box in the band above the terminal and
/// in the band below it, in pixels. A height of 0 gives no band.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bands {
    pub above: f64,
    pub below: f64,
}

/// A box of pixels in a frame. The right and the bottom are not in the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelBox {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl PixelBox {
    /// The width and the height of the box.
    pub fn size(&self) -> (u32, u32) {
        (
            self.right.saturating_sub(self.left),
            self.bottom.saturating_sub(self.top),
        )
    }
}

/// Where each part of a video frame goes. Each frame of a video has the same
/// layout.
///
/// From top to bottom, a frame holds the margin, the band above, the terminal,
/// the band below, and the margin. The natural size of a frame is the size of
/// these parts. The constants of this module and the lengths that a caller
/// gives are at the natural size, and each pixel that a caller gets is at the
/// scale of the frame.
#[derive(Debug, Clone, Copy)]
pub struct FrameLayout {
    columns: u16,
    rows: u16,
    bands: Bands,
    width: u32,
    height: u32,
    /// The width and the height of the frame of the video. They are `width` and
    /// `height`, but for a layout of [`with_full_terminal`](Self::with_full_terminal).
    frame: (u32, u32),
    /// The size of each part, as a multiple of its natural size.
    scale: f64,
}

impl FrameLayout {
    /// The layout of the frames of a terminal of `columns` and `rows` with
    /// `bands`. A `resolution` sets the size of the frame.
    ///
    /// When the parts of a frame with a band are larger than the `resolution`,
    /// they scale down to fit into it, from the top-left corner. Else each part
    /// has its natural size. Thus a `resolution` never changes the size of the
    /// terminal of a recording with no band.
    pub fn new(columns: u16, rows: u16, bands: Bands, resolution: Option<(u32, u32)>) -> Self {
        let natural_width = f64::from(u32::from(columns) * CELL_WIDTH + MARGINS);
        let natural_height = f64::from(terminal_frame_height(rows))
            + band_height(bands.above)
            + band_height(bands.below);
        let (width, height) =
            resolution.unwrap_or((to_pixels(natural_width), to_pixels(natural_height)));
        let has_band = bands.above > 0.0 || bands.below > 0.0;
        let scale = if resolution.is_some() && has_band {
            (f64::from(width) / natural_width)
                .min(f64::from(height) / natural_height)
                .min(1.0)
        } else {
            1.0
        };
        Self {
            columns,
            rows,
            bands,
            width,
            height,
            frame: (width, height),
            scale,
        }
    }

    /// The width and the height of the frame, in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The width and the height of the frame of the video, in pixels. The picture of
    /// [`with_full_terminal`](Self::with_full_terminal) can be larger, and the
    /// export cuts the frame out of its top-left corner.
    pub fn frame_size(&self) -> (u32, u32) {
        self.frame
    }

    /// The height of a frame with no band, at the natural size.
    pub fn height_without_bands(&self) -> u32 {
        terminal_frame_height(self.rows)
    }

    /// The number of columns and of rows of the terminal.
    pub fn screen(&self) -> (u16, u16) {
        (self.columns, self.rows)
    }

    /// The number of columns and of rows of the terminal that the frame shows,
    /// from the top-left cell. A cell that the frame cuts counts with the part
    /// that is in the frame.
    pub fn shown_cells(&self) -> (f64, f64) {
        let grid = self.grid();
        let shown = |size: u32, start: f64, cell: f64, count: u16| {
            ((f64::from(size) - start) / cell).clamp(0.0, f64::from(count))
        };
        (
            shown(self.width, grid.left, grid.cell_width, self.columns),
            shown(self.height, grid.top, grid.cell_height, self.rows),
        )
    }

    /// This layout for a picture that holds the full terminal. A `resolution` can
    /// make a frame that cuts the terminal, and a zoom shows cells that such a
    /// frame cuts. The place of each part and [`frame_size`](Self::frame_size) stay
    /// the same.
    pub fn with_full_terminal(&self) -> Self {
        let terminal = self.terminal();
        Self {
            width: self.width.max(terminal.right),
            height: self.height.max(terminal.bottom),
            ..*self
        }
    }

    /// Refuses a frame that has a larger area than FFmpeg can open. The process
    /// cannot get the memory for a much larger frame, and an allocation that
    /// fails stops the process.
    pub fn check_frame_area(&self) -> anyhow::Result<()> {
        let (width, height) = self.size();
        if self.has_opened_area() {
            return Ok(());
        }
        anyhow::bail!(
            "The frame of the video is {width} x {height} px, and FFmpeg can open at most about \
             {} million pixels. Set a smaller resolution, for example 1920x1080.",
            MAX_PADDED_AREA / 1_000_000
        )
    }

    /// Refuses a layout of [`with_full_terminal`](Self::with_full_terminal) that has
    /// a larger area than FFmpeg can open. FFmpeg does not get a picture of that
    /// size, but the process must get the memory for it.
    pub fn check_zoomed_area(&self) -> anyhow::Result<()> {
        let (width, height) = self.size();
        if self.has_opened_area() {
            return Ok(());
        }
        anyhow::bail!(
            "A zoom needs a picture of the full terminal, which is {width} x {height} px, and a \
             picture can have at most about {} million pixels. Remove the zooms of the \
             recording, or export a web page.",
            MAX_PADDED_AREA / 1_000_000
        )
    }

    /// Tells if FFmpeg can open a frame of this size.
    fn has_opened_area(&self) -> bool {
        self.height <= max_opened_height(self.width)
    }

    /// The size of each part, as a multiple of its natural size.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// The size of the terminal text.
    pub fn text_size(&self) -> PxScale {
        text_scale(TEXT_SIZE * self.scale)
    }

    /// The place of the terminal, for a caller of the crate.
    pub fn grid(&self) -> Grid {
        Grid {
            left: terminal_x(0.0) * self.scale,
            top: self.terminal_y(0.0) * self.scale,
            cell_width: f64::from(CELL_WIDTH) * self.scale,
            cell_height: f64::from(CELL_HEIGHT) * self.scale,
            text_size: TEXT_SIZE * self.scale,
        }
    }

    /// The box of the cell at `column` and `row`. It can be outside the frame.
    pub fn cell(&self, column: usize, row: usize) -> PixelBox {
        self.pixels(
            terminal_x(column as f64),
            self.terminal_y(row as f64),
            f64::from(CELL_WIDTH),
            f64::from(CELL_HEIGHT),
        )
    }

    /// The box of the cells in `columns` and `rows`, which hold their two ends. Its
    /// edges are the edges of [`cell`](Self::cell) for the cells at its corners.
    pub fn region(&self, columns: RangeInclusive<u16>, rows: RangeInclusive<u16>) -> PixelBox {
        let first = self.cell(usize::from(*columns.start()), usize::from(*rows.start()));
        let last = self.cell(usize::from(*columns.end()), usize::from(*rows.end()));
        PixelBox {
            left: first.left,
            top: first.top,
            right: last.right,
            bottom: last.bottom,
        }
    }

    /// The box of each cell of the terminal. It can be outside the frame.
    pub fn terminal(&self) -> PixelBox {
        self.region(
            cells(0, u16::MAX, self.columns),
            cells(0, u16::MAX, self.rows),
        )
    }

    /// The box of the underline of the cell at `column` and `row`. It is at
    /// least 1 pixel high.
    pub fn underline(&self, column: usize, row: usize) -> PixelBox {
        let line = self.pixels(
            terminal_x(column as f64),
            self.terminal_y(row as f64) + f64::from(CELL_HEIGHT - UNDERLINE_RISE),
            f64::from(CELL_WIDTH),
            f64::from(UNDERLINE_HEIGHT),
        );
        PixelBox {
            bottom: line.bottom.max(line.top.saturating_add(1)),
            ..line
        }
    }

    /// The box of a cursor with `look` on the cell at `column` and `row`. A block
    /// and a rounded block fill the cell. A circle has the largest square in the
    /// middle of the cell. An underline is a line at the bottom of the cell, and a
    /// bar is a line at its left, with the thickness of the size. A line is at least
    /// 1 pixel thick, and no shape goes outside the cell.
    pub fn cursor(&self, column: usize, row: usize, look: &CursorLook) -> PixelBox {
        let cell = self.cell(column, row);
        let (width, height) = cell.size();
        let line = |side: u32| match look.settings.size {
            Size::Thin => self.cursor_line(),
            Size::Half => side.div_ceil(2),
            Size::Full => side,
        };
        match (look.settings.shape, look.shape) {
            (CustomShape::RoundedBlock, _) | (CustomShape::Standard, CursorShape::Block) => cell,
            (CustomShape::Circle, _) => {
                let side = width.min(height);
                let left = cell.left.saturating_add((width - side) / 2);
                let top = cell.top.saturating_add((height - side) / 2);
                PixelBox {
                    left,
                    top,
                    right: left.saturating_add(side),
                    bottom: top.saturating_add(side),
                }
            }
            (CustomShape::Standard, CursorShape::Underline) => PixelBox {
                top: cell.bottom.saturating_sub(line(height)).max(cell.top),
                ..cell
            },
            (CustomShape::Standard, CursorShape::Bar) => PixelBox {
                right: cell.left.saturating_add(line(width)).min(cell.right),
                ..cell
            },
        }
    }

    /// The thickness of a thin line of a cursor, in pixels. It is at least 1.
    pub fn cursor_line(&self) -> u32 {
        to_pixels(f64::from(CURSOR_LINE) * self.scale).max(1)
    }

    /// The box of an annotation of `width` and `height` pixels at `place`. A
    /// box in a band is in the middle of the terminal, and it is as tall as the
    /// tallest box of its band, as in the web export.
    pub fn annotation(&self, place: Place, width: f64, height: f64) -> PixelBox {
        let middle = terminal_x(f64::from(self.columns) / 2.0);
        let left = (middle - width / 2.0).max(0.0);
        match place {
            Place::Above => {
                self.pixels(left, f64::from(MARGIN) + BAND_GAP, width, self.bands.above)
            }
            Place::Below => {
                let top = self.terminal_y(f64::from(self.rows)) + BAND_GAP;
                self.pixels(left, top, width, self.bands.below)
            }
            Place::Cell { column, row } => self.pixels(
                terminal_x(f64::from(column)),
                self.terminal_y(f64::from(row)),
                width,
                height,
            ),
        }
    }

    /// The width and the height of the part of `area` that is in the frame,
    /// from the top-left corner of `area`.
    pub fn visible_size(&self, area: PixelBox) -> (u32, u32) {
        let (width, height) = area.size();
        (
            width.min(self.width.saturating_sub(area.left)),
            height.min(self.height.saturating_sub(area.top)),
        )
    }

    /// The pixels of a box from its offset and its size at the natural size.
    fn pixels(&self, left: f64, top: f64, width: f64, height: f64) -> PixelBox {
        PixelBox {
            left: to_pixels(left * self.scale),
            top: to_pixels(top * self.scale),
            right: to_pixels((left + width) * self.scale),
            bottom: to_pixels((top + height) * self.scale),
        }
    }

    /// The vertical offset of the top of the terminal row `row`.
    fn terminal_y(&self, row: f64) -> f64 {
        f64::from(MARGIN) + band_height(self.bands.above) + row * f64::from(CELL_HEIGHT)
    }
}

/// The rows or the columns from `first` to `last` of a screen that has `count` of
/// them. One outside the screen becomes the last one, and a region that ends
/// before its start gets its first one.
pub fn cells(first: u16, last: u16, count: u16) -> RangeInclusive<u16> {
    let end = count.saturating_sub(1);
    let first = first.min(end);
    first..=last.min(end).max(first)
}

/// The largest height of a frame of `width` pixels that FFmpeg opens. It is 0
/// when FFmpeg opens no frame of that width.
pub fn max_opened_height(width: u32) -> u32 {
    let padded_height = MAX_PADDED_AREA / width.saturating_add(AREA_PADDING);
    padded_height.saturating_sub(AREA_PADDING)
}

/// The height of the terminal of `rows` and of its margins.
fn terminal_frame_height(rows: u16) -> u32 {
    u32::from(rows) * CELL_HEIGHT + MARGINS
}

/// The horizontal offset of the left of the terminal column `column`.
fn terminal_x(column: f64) -> f64 {
    f64::from(MARGIN) + column * f64::from(CELL_WIDTH)
}

/// The height of a band whose tallest box has the height `tallest`.
fn band_height(tallest: f64) -> f64 {
    if tallest > 0.0 {
        tallest + 2.0 * BAND_GAP
    } else {
        0.0
    }
}

/// Rounds a length to whole pixels. A length below 0 gives 0.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the float cast saturates, thus a length below zero gives 0"
)]
pub fn to_pixels(length: f64) -> u32 {
    length.round() as u32
}

/// The font scale of a text of `size` pixels.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a text size is a small number, and it needs no more precision than an f32 has"
)]
pub fn text_scale(size: f64) -> PxScale {
    PxScale::from(size as f32)
}

/// Converts a pixel offset into the signed coordinate that the `imageproc`
/// calls take. An offset above `i32::MAX` gives `i32::MAX`, which is outside
/// each frame.
pub fn pixel_coord(offset: u32) -> i32 {
    i32::try_from(offset).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::{Bands, FrameLayout};

    #[test]
    fn a_frame_can_have_at_most_the_area_that_ffmpeg_opens() {
        // (200 + 128) * (818272 + 128) is at most 268435455, and one more row is
        // above it. The check allocates no frame.
        let bands = Bands {
            above: 0.0,
            below: 0.0,
        };
        let passes = |height| {
            let layout = FrameLayout::new(2, 1, bands, Some((200, height)));
            layout.check_frame_area().is_ok()
        };
        assert_eq!([passes(818_272), passes(818_273)], [true, false]);
    }

    #[test]
    fn a_frame_shows_the_part_of_the_terminal_that_is_in_it() {
        let no_band = Bands {
            above: 0.0,
            below: 0.0,
        };
        let shown = |bands, resolution| FrameLayout::new(80, 24, bands, resolution).shown_cells();
        assert_eq!(shown(no_band, None), (80.0, 24.0));

        // The terminal starts at 80 px, and a row is 53 px high.
        let (columns, rows) = shown(no_band, Some((1920, 1080)));
        assert!((columns - 80.0).abs() < 1e-9, "{columns} columns");
        assert!((rows - 1000.0 / 53.0).abs() < 1e-9, "{rows} rows");

        // A frame with a band scales down, and it does not cut the terminal.
        let band = Bands {
            above: 100.0,
            below: 0.0,
        };
        assert_eq!(shown(band, Some((640, 360))), (80.0, 24.0));
    }
}

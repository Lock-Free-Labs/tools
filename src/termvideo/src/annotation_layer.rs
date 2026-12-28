//! The annotations of a video: the highlights of the terminal, and text in a box
//! over or beside the terminal for a time.

use image::{Rgb, RgbImage, Rgba, RgbaImage};
use termstate::TerminalTheme;

use super::highlight_layer::HighlightLayer;
use super::layout::{
    max_opened_height, pixel_coord, to_pixels, Bands, FrameLayout, Place, CELL_HEIGHT, CELL_WIDTH,
    TEXT_SIZE,
};
use super::text::draw_line;
use super::video::FontManager;
use super::zoom_layer;
use crate::annotation::{
    columns_of, in_draw_order, opacity, parse_color, to_channel, wrapped_lines, Annotation,
    AnnotationPosition, AnnotationStyle, TextAnnotation,
};
use crate::zoom::View;

/// The space to the left and to the right of the text, in units of the
/// annotation text size, as in the CSS of the web export.
const PADDING_X: f64 = 0.6;

/// The space above and below the text, in units of the annotation text size.
const PADDING_Y: f64 = 0.2;

/// The limits of the font scale, as in the web export.
const FONT_SCALES: (f64, f64) = (0.25, 4.0);

/// The limits of the corner radius, as in the web export.
const CORNER_RADII: (f64, f64) = (0.0, 2.0);

/// The largest frame height that an MP4 and a GIF can store, in pixels.
const MAX_FRAME_HEIGHT: u32 = 65_535;

/// The annotations of one video.
///
/// Give the times to [`draw`](Self::draw) in ascending order. The layer keeps
/// the image of an annotation only from its first draw to its end, thus the
/// memory does not grow with the number of annotations.
pub struct AnnotationLayer {
    highlights: HighlightLayer,
    /// The texts.
    items: Vec<Item>,
}

impl AnnotationLayer {
    /// The layer of `annotations` for a terminal of `columns` and `rows`.
    ///
    /// [`in_draw_order`] gives the texts that show, and their order.
    pub fn new(annotations: &[Annotation], columns: u16, rows: u16) -> Self {
        let items = in_draw_order(annotations)
            .into_iter()
            .map(|annotation| Item {
                text: TextBox::new(&annotation, columns, rows),
                annotation,
                image: None,
            })
            .collect();
        Self {
            highlights: HighlightLayer::new(annotations, columns, rows),
            items,
        }
    }

    /// The heights of the bands that the texts need. They count each text at each
    /// time, thus the frame size stays the same.
    pub fn bands(&self) -> Bands {
        let tallest = |place: Place| {
            self.items
                .iter()
                .filter(|item| item.text.place == place)
                .map(|item| item.text.height)
                .fold(0.0, f64::max)
        };
        Bands {
            above: tallest(Place::Above),
            below: tallest(Place::Below),
        }
    }

    /// Refuses a frame of `layout` that the bands make higher than an MP4 or a
    /// GIF can have, and names the highest annotation of the bands. `layout`
    /// must be at the natural size. It accepts a frame whose terminal is too
    /// high without the bands, because an annotation is not the cause.
    pub fn check_frame_height(&self, layout: &FrameLayout) -> anyhow::Result<()> {
        let (width, height) = layout.size();
        let max_height = max_frame_height(width);
        if height <= max_height || layout.height_without_bands() > max_height {
            return Ok(());
        }
        let highest = self
            .items
            .iter()
            .filter(|item| matches!(item.text.place, Place::Above | Place::Below))
            .max_by(|one, other| one.text.height.total_cmp(&other.text.height));
        let Some(Item {
            annotation, text, ..
        }) = highest
        else {
            return Ok(());
        };
        let side = if text.place == Place::Above {
            "above"
        } else {
            "below"
        };
        anyhow::bail!(
            "The frame of the video is {height} px high, and an MP4 or a GIF that is {width} px \
             wide can have at most {max_height} px. The annotation at {} s {side} the terminal \
             has {} lines of text. Make its text shorter, or make its font_scale smaller.",
            annotation.start,
            text.lines.len()
        )
    }

    /// Draws onto `frame` each annotation that shows at `time`, and shows the
    /// terminal in `view`. Each highlight is under each text. The highlights and the
    /// texts over the terminal scale with it, and a text in a band does not move.
    ///
    /// When `view` is not the full screen, `frame` gets the
    /// [size of the frame](FrameLayout::frame_size) of `layout`.
    ///
    /// The foreground of `theme` is the color of a text whose own color is not
    /// `#rrggbb`.
    pub fn draw(
        &mut self,
        frame: &mut RgbImage,
        time: f64,
        layout: &FrameLayout,
        fonts: &mut FontManager,
        theme: &TerminalTheme,
        view: &View,
    ) {
        self.highlights.draw(frame, time, layout);
        // `in_draw_order` puts the texts in the bands first.
        let first_over = self
            .items
            .partition_point(|item| !matches!(item.text.place, Place::Cell { .. }));
        let (in_bands, over_terminal) = self.items.split_at_mut(first_over);
        let mut draw = |frame: &mut RgbImage, items: &mut [Item]| {
            for item in items {
                item.draw(frame, time, layout, fonts, theme.foreground);
            }
        };
        if !view.is_full_screen() {
            draw(frame, over_terminal);
            *frame = zoom_layer::scaled(frame, layout, view, theme.background);
            draw(frame, in_bands);
        } else {
            draw(frame, in_bands);
            draw(frame, over_terminal);
        }
    }
}

/// One text of a video.
struct Item {
    annotation: TextAnnotation,
    text: TextBox,
    /// The image of the part of the box that is in the frame, with its text,
    /// from its first draw to its end. Its colors are premultiplied by its
    /// alpha.
    image: Option<RgbaImage>,
}

impl Item {
    /// Draws the text onto `frame` at the opacity that it has at `time`.
    /// `text_color` is the color of a text whose own color is not `#rrggbb`.
    fn draw(
        &mut self,
        frame: &mut RgbImage,
        time: f64,
        layout: &FrameLayout,
        fonts: &mut FontManager,
        text_color: (u8, u8, u8),
    ) {
        let Self {
            annotation,
            text,
            image,
        } = self;
        let opacity = opacity(&*annotation, time);
        if opacity <= 0.0 {
            *image = None;
            return;
        }
        let area = layout.annotation(text.place, text.width, text.height);
        let image = image.get_or_insert_with(|| {
            text.paint(
                area.size(),
                layout.visible_size(area),
                layout.scale(),
                &annotation.style,
                fonts,
                text_color,
            )
        });
        blend(frame, image, (area.left, area.top), opacity);
    }
}

/// The box of an annotation, with its text in lines.
struct TextBox {
    place: Place,
    lines: Vec<String>,
    /// The size of the annotation text, as a multiple of the terminal text size.
    font_scale: f64,
    /// The size of the box, in pixels.
    width: f64,
    height: f64,
}

impl TextBox {
    /// Lays out the text of `annotation` for a terminal of `columns` and `rows`.
    ///
    /// A cell outside the terminal gives the last column or the last row.
    /// [`wrapped_lines`] wraps the text at the right edge of the terminal, or
    /// at most at the right edge of the frame.
    fn new(annotation: &TextAnnotation, columns: u16, rows: u16) -> Self {
        let place = match annotation.position {
            AnnotationPosition::Above => Place::Above,
            AnnotationPosition::Below => Place::Below,
            AnnotationPosition::Overlay { row, column } => Place::Cell {
                column: column.min(columns.saturating_sub(1)),
                row: row.min(rows.saturating_sub(1)),
            },
        };
        let (smallest, largest) = FONT_SCALES;
        let font_scale = annotation.style.font_scale.clamp(smallest, largest);
        let padding = 2.0 * PADDING_X * TEXT_SIZE;

        let columns_in =
            |width: f64| whole_columns((width / font_scale - padding) / f64::from(CELL_WIDTH));
        let (to_terminal_edge, to_frame_edge) = place.free_widths(columns);
        let lines = wrapped_lines(
            &annotation.text,
            columns_in(to_terminal_edge),
            columns_in(to_frame_edge),
        );

        let widest = lines.iter().map(|line| columns_of(line)).max().unwrap_or(0);
        let width = widest as f64 * f64::from(CELL_WIDTH) + padding;
        let height = lines.len() as f64 * f64::from(CELL_HEIGHT) + 2.0 * PADDING_Y * TEXT_SIZE;
        Self {
            place,
            lines,
            font_scale,
            width: width * font_scale,
            height: height * font_scale,
        }
    }

    /// Draws the box and its text at full opacity, into an image of
    /// `visible` pixels. This is the top-left part of the box, whose full size
    /// is `width` and `height` pixels. The corners are the corners of the full
    /// box. `scale` is the scale of the frame.
    fn paint(
        &self,
        (width, height): (u32, u32),
        visible: (u32, u32),
        scale: f64,
        style: &AnnotationStyle,
        fonts: &mut FontManager,
        text_color: (u8, u8, u8),
    ) -> RgbaImage {
        // Each length below is at the terminal text size.
        let scale = scale * self.font_scale;
        let mut image = RgbaImage::new(visible.0, visible.1);
        if let Some((red, green, blue)) = parse_color(&style.background) {
            let (smallest, largest) = CORNER_RADII;
            let radius = style.corner_radius.clamp(smallest, largest) * TEXT_SIZE * scale;
            for (x, y, pixel) in image.enumerate_pixels_mut() {
                let coverage = rounded_box_coverage((x, y), (width, height), radius);
                *pixel = Rgba(
                    [red, green, blue, u8::MAX]
                        .map(|channel| to_channel(f64::from(channel) * coverage)),
                );
            }
        }

        let (red, green, blue) = parse_color(&style.foreground).unwrap_or(text_color);
        // The text is in the middle of its line.
        let first_top = PADDING_Y * TEXT_SIZE + (f64::from(CELL_HEIGHT) - TEXT_SIZE) / 2.0;
        for (index, line) in self.lines.iter().enumerate() {
            let top = first_top + index as f64 * f64::from(CELL_HEIGHT);
            let line_top = pixel_coord(to_pixels(top * scale));
            // This line and each line after it are below the image.
            if line_top >= pixel_coord(visible.1) {
                break;
            }
            // The premultiplied color of the text at full alpha is the color
            // itself, thus the glyph coverage gives a correct blend.
            draw_line(
                &mut image,
                fonts,
                line,
                (PADDING_X * TEXT_SIZE * scale, line_top),
                (f64::from(CELL_WIDTH) * scale, TEXT_SIZE * scale),
                Rgba([red, green, blue, u8::MAX]),
            );
        }
        image
    }
}

/// The part of the pixel at `(x, y)` that a box with round corners covers,
/// from 0 to 1. The box has `width` and `height` pixels, and it starts at
/// `(0, 0)`. The `radius` of its corners is at most half its shorter side.
pub(super) fn rounded_box_coverage(
    (x, y): (u32, u32),
    (width, height): (u32, u32),
    radius: f64,
) -> f64 {
    let radius = radius.min(f64::from(width.min(height)) / 2.0);
    // How far the middle of the pixel is in the corner part of one axis.
    let into_corner = |position: u32, length: u32| {
        let middle = f64::from(position) + 0.5;
        (radius - middle)
            .max(middle - (f64::from(length) - radius))
            .max(0.0)
    };
    let distance = into_corner(x, width).hypot(into_corner(y, height));
    if distance > 0.0 {
        (radius - distance + 0.5).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// Draws `image`, whose colors are premultiplied by its alpha, onto `frame` at
/// `opacity`. The part outside the frame is not drawn.
fn blend(frame: &mut RgbImage, image: &RgbaImage, (left, top): (u32, u32), opacity: f64) {
    for (x, y, source) in image.enumerate_pixels() {
        let Some(target) =
            frame.get_pixel_mut_checked(left.saturating_add(x), top.saturating_add(y))
        else {
            continue;
        };
        let Rgba([red, green, blue, alpha]) = *source;
        let rest = 1.0 - f64::from(alpha) / f64::from(u8::MAX) * opacity;
        let mix = |source: u8, target: u8| {
            to_channel(f64::from(source) * opacity + f64::from(target) * rest)
        };
        let Rgb([old_red, old_green, old_blue]) = *target;
        *target = Rgb([
            mix(red, old_red),
            mix(green, old_green),
            mix(blue, old_blue),
        ]);
    }
}

/// The largest height of a frame of `width` pixels in an MP4 and in a GIF.
fn max_frame_height(width: u32) -> u32 {
    MAX_FRAME_HEIGHT.min(max_opened_height(width))
}

/// The number of whole columns in a width of `columns` columns.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the float cast saturates, thus a width below zero gives no column"
)]
fn whole_columns(columns: f64) -> usize {
    columns.floor() as usize
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use image::{RgbImage, RgbaImage};
    use termstate::TerminalTheme;

    use super::AnnotationLayer;
    use crate::annotation::{
        Annotation, AnnotationPosition, AnnotationStyle, AnnotationTransition, TextAnnotation,
    };
    use crate::layout::FrameLayout;
    use crate::video::FontManager;
    use crate::zoom::ZoomTrack;

    /// The size of the terminal of each test.
    const COLUMNS: u16 = 20;
    const ROWS: u16 = 6;

    /// An annotation of `lines` lines of text that shows from 0 s to 1 s.
    fn note(lines: usize, position: AnnotationPosition, font_scale: f64) -> Annotation {
        Annotation::Text(TextAnnotation {
            start: 0.0,
            duration: 1.0,
            text: vec!["x"; lines].join("\n"),
            position,
            style: AnnotationStyle {
                background: String::from("#ffd75f"),
                foreground: String::from("#1e1e1e"),
                font_scale,
                corner_radius: 0.0,
            },
            transition: AnnotationTransition::Instant,
        })
    }

    #[test]
    fn the_image_of_a_box_has_only_the_size_of_its_part_in_the_frame() {
        let last_cell = AnnotationPosition::Overlay {
            row: ROWS - 1,
            column: COLUMNS - 1,
        };
        let mut layer = AnnotationLayer::new(&[note(40, last_cell, 4.0)], COLUMNS, ROWS);
        let layout = FrameLayout::new(COLUMNS, ROWS, layer.bands(), None);
        let package = std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo runs the tests");
        let font = PathBuf::from(package).join("tests/fixtures/fonts/SourceCodePro-Regular.ttf");
        let mut fonts = FontManager::new(Some(&font)).expect("the fixture font loads");
        let mut frame = RgbImage::new(780, 638);

        let full_screen = ZoomTrack::new(&[], COLUMNS, ROWS).view_at(0.0);

        let theme = TerminalTheme::dracula();
        layer.draw(&mut frame, 0.0, &layout, &mut fonts, &theme, &full_screen);

        // The corner of the last cell is at (517, 345).
        let image = layer.items[0].image.as_ref().map(RgbaImage::dimensions);
        assert_eq!(image, Some((263, 293)));
    }

    #[test]
    fn a_band_can_make_the_frame_at_most_65535_px_high() {
        // A frame with a band of 1223 lines is 65516 px high, and one more
        // line gives 65569 px.
        for position in [AnnotationPosition::Above, AnnotationPosition::Below] {
            let passes = |lines| {
                let note = note(lines, position.clone(), 1.0);
                let layer = AnnotationLayer::new(&[note], COLUMNS, ROWS);
                let layout = FrameLayout::new(COLUMNS, ROWS, layer.bands(), None);
                layer.check_frame_height(&layout).is_ok()
            };
            assert_eq!([passes(1223), passes(1224)], [true, false], "{position:?}");
        }
    }

    #[test]
    fn a_wide_terminal_lowers_the_height_that_a_band_can_give_the_frame() {
        // The limits are from FFmpeg 8.0.1: it opens a frame of this height,
        // and it refuses a frame that is 1 px higher.
        for (columns, most_lines, limit) in
            [(158, 1223, 65_535), (159, 1218, 65_264), (200, 987, 53_048)]
        {
            let check = |lines| {
                let note = note(lines, AnnotationPosition::Below, 1.0);
                let layer = AnnotationLayer::new(&[note], columns, ROWS);
                let layout = FrameLayout::new(columns, ROWS, layer.bands(), None);
                layer.check_frame_height(&layout)
            };
            assert!(check(most_lines).is_ok(), "{columns} columns");
            let error = check(most_lines + 1).expect_err("too high").to_string();
            for part in [
                format!("at most {limit} px"),
                format!("below the terminal has {} lines", most_lines + 1),
            ] {
                assert!(error.contains(&part), "{part:?} is not in {error:?}");
            }
        }
    }

    #[test]
    fn the_error_of_a_high_frame_names_the_highest_annotation() {
        use AnnotationPosition::{Above, Below};
        for (upper, lower, expected) in [
            (1000, 900, "above the terminal has 1000 lines"),
            (900, 1000, "below the terminal has 1000 lines"),
        ] {
            let notes = [note(upper, Above, 1.0), note(lower, Below, 1.0)];
            let layer = AnnotationLayer::new(&notes, COLUMNS, ROWS);
            let layout = FrameLayout::new(COLUMNS, ROWS, layer.bands(), None);
            let error = layer.check_frame_height(&layout).expect_err("too high");
            assert!(error.to_string().contains(expected), "{error}");
        }
    }

    #[test]
    fn a_terminal_that_is_too_high_by_itself_is_not_the_fault_of_an_annotation() {
        for (columns, rows) in [(COLUMNS, 1300), (200, 1050)] {
            let note = note(1, AnnotationPosition::Below, 1.0);
            let layer = AnnotationLayer::new(&[note], columns, rows);
            let layout = FrameLayout::new(columns, rows, layer.bands(), None);
            let result = layer.check_frame_height(&layout);
            assert!(result.is_ok(), "{columns}x{rows}: {result:?}");
        }
    }
}

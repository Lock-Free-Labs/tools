//! The tests of the zooms in the frames of `beta export video`. The unit tests of
//! `termvideo::zoom` hold the rules of the view.

use image::{Rgb, RgbImage};
use serde_json::{json, Value};

use crate::annotations::{
    above, below, box_height, cell_corner, color_box, frame_at_resolution, frames_of, note,
    overlay, recording, BAND_GAP, COLUMNS, RED, ROWS, YELLOW,
};
use crate::support::{export_frames, BACKGROUND, CELL_HEIGHT, CELL_WIDTH, HIDE_CURSOR, MARGIN};

/// The opacity of the black over a dim cell.
const DIM: f64 = 0.6;

/// The first row, the last row, the first column, and the last column of a zoom.
type Region = [u32; 4];

/// A region that does not touch an edge of the view at the level 2. Its center is
/// at column 11 and row 4.
const REGION: Region = [3, 4, 8, 13];

/// The view of [`REGION`] at the level 2. The center of the view is at column 10
/// and row 3, thus the screen moves by 10 - 2 * 11 columns and 3 - 2 * 4 rows.
const FULL_LEVEL: View = View {
    scale: 2.0,
    left: -12.0,
    top: -5.0,
};

/// The scale of the screen, and its move in columns and in rows.
#[derive(Debug, Clone, Copy)]
struct View {
    scale: f64,
    left: f64,
    top: f64,
}

impl View {
    /// The view that is at `part` of the way from the full screen to this view.
    fn at(self, part: f64) -> Self {
        Self {
            scale: 1.0 + part * (self.scale - 1.0),
            left: part * self.left,
            top: part * self.top,
        }
    }
}

/// The background color of the cell at `row` and `column`. Each cell has a color of
/// its own.
fn cell_color(row: u32, column: u32) -> Rgb<u8> {
    let channel = |value: u32| u8::try_from(value).expect("a channel");
    Rgb([channel(60 + 9 * column), channel(80 + 30 * row), 200])
}

/// A recording of 4 s whose cells each have their [`cell_color`], with
/// `annotations` and `zooms`.
fn colored_cells(annotations: &[Value], zooms: &[Value]) -> Value {
    let mut output = String::from(HIDE_CURSOR);
    for row in 0..ROWS {
        output.push_str(&format!("\u{1b}[{};1H", row + 1));
        for column in 0..COLUMNS {
            let Rgb([red, green, blue]) = cell_color(row, column);
            output.push_str(&format!("\u{1b}[48;2;{red};{green};{blue}m "));
        }
    }
    let mut recording = recording(annotations);
    recording["events"][0]["data"] = json!(output);
    recording["zooms"] = json!(zooms);
    recording
}

/// A zoom of the level 2 into `region` from `start` for `duration` seconds, with a
/// transition of `transition` seconds.
fn zoom_at((start, duration, transition): (f64, f64, f64), region: Region) -> Value {
    let [first_row, last_row, first_column, last_column] = region;
    json!({
        "start": start, "duration": duration, "level": 2.0,
        "region": {
            "first_row": first_row, "last_row": last_row,
            "first_column": first_column, "last_column": last_column,
        },
        "transition_duration": transition,
    })
}

/// A zoom into [`REGION`] from 1 s to 3 s that jumps to its full level.
fn zoom() -> Value {
    zoom_at((1.0, 2.0, 0.0), REGION)
}

/// Tells if the cell at `row` and `column` is in `region`.
fn is_in([first_row, last_row, first_column, last_column]: Region, row: u32, column: u32) -> bool {
    (first_row..=last_row).contains(&row) && (first_column..=last_column).contains(&column)
}

/// Tells if the pixel at `(x, y)` is in the area of the terminal of a frame with no
/// band above.
fn is_in_terminal(x: u32, y: u32) -> bool {
    (MARGIN..MARGIN + COLUMNS * CELL_WIDTH).contains(&x)
        && (MARGIN..MARGIN + ROWS * CELL_HEIGHT).contains(&y)
}

/// The cell of a screen of `count` cells of `size` pixels that shows at the pixel
/// `place` of the view, or `None` for a pixel at an edge of a cell, which can have
/// a mix of two colors. The screen has the `scale`, and it moves by `shift` cells.
fn cell_at(place: u32, size: u32, count: u32, (scale, shift): (f64, f64)) -> Option<u32> {
    let size = f64::from(size);
    let on_screen = (f64::from(place - MARGIN) + 0.5 - shift * size) / scale;
    assert!(
        (0.0..size * f64::from(count)).contains(&on_screen),
        "the view shows a place outside the screen"
    );
    let from_edge = on_screen % size;
    let is_at_edge = from_edge < 1.0 || from_edge > size - 1.0;
    (!is_at_edge).then(|| (0..count).rfind(|cell| f64::from(*cell) * size <= on_screen))?
}

/// Asserts that `frame` shows the cells of [`colored_cells`] in `view`, and that
/// nothing shows outside the area of the terminal. `dim` gives the opacity of the
/// black over the cell at a row and a column.
fn assert_view(frame: &RgbImage, view: View, dim: impl Fn(u32, u32) -> f64, case: &str) {
    for (x, y, actual) in frame.enumerate_pixels() {
        if !is_in_terminal(x, y) {
            assert_eq!(*actual, BACKGROUND, "{case}: ({x}, {y}) is in the margin");
            continue;
        }
        let column = cell_at(x, CELL_WIDTH, COLUMNS, (view.scale, view.left));
        let row = cell_at(y, CELL_HEIGHT, ROWS, (view.scale, view.top));
        let (Some(column), Some(row)) = (column, row) else {
            continue;
        };
        let light = 1.0 - dim(row, column);
        for (actual, color) in actual.0.into_iter().zip(cell_color(row, column).0) {
            assert!(
                (f64::from(actual) - f64::from(color) * light).abs() <= 1.0,
                "{case}: the pixel at ({x}, {y}) is {actual}, and the cell at row {row} and \
                 column {column} is {color} with {light} of its light"
            );
        }
    }
}

/// The opacity over a cell outside [`REGION`] at `part` of the way to the full
/// level.
fn dim_at(part: f64) -> impl Fn(u32, u32) -> f64 {
    move |row, column| {
        if is_in(REGION, row, column) {
            0.0
        } else {
            DIM * part
        }
    }
}

#[test]
fn a_zoom_shows_its_region_scaled_and_centered_only_during_its_time() {
    let plain = frames_of(&colored_cells(&[], &[]));
    assert_view(&plain[0], FULL_LEVEL.at(0.0), |_, _| 0.0, "no zoom");

    let frames = frames_of(&colored_cells(&[], &[zoom()]));
    for (index, is_plain) in [true, false, false, true].into_iter().enumerate() {
        if is_plain {
            assert!(frames[index] == plain[index], "{index} s: the view moved");
        } else {
            let case = format!("{index} s");
            assert_view(&frames[index], FULL_LEVEL, dim_at(1.0), &case);
        }
    }
}

#[test]
fn a_transition_obeys_the_ease_and_the_full_screen_shows_after_the_zoom() {
    let zoom = zoom_at((1.0, 2.0, 1.0), REGION);
    let frames = export_frames(&colored_cells(&[], &[zoom]), "out.mp4", &["--fps", "4"]);
    // The ease of the part `p` of a transition is `p * p * (3 - 2 * p)`.
    for (index, part) in [
        (3, 0.0),
        (4, 0.0),
        (5, 0.15625),
        (6, 0.5),
        (7, 0.84375),
        (8, 1.0),
        (9, 0.84375),
        (10, 0.5),
        (11, 0.15625),
        (12, 0.0),
        (15, 0.0),
    ] {
        let case = format!("the frame {index}");
        assert_view(&frames[index], FULL_LEVEL.at(part), dim_at(part), &case);
    }
}

#[test]
fn the_cells_outside_two_regions_stay_dim_while_the_view_goes_from_one_to_the_other() {
    // At 2 s, the first zoom is at its full level, and the second one is at half
    // of its way. Its region is at the left edge and at the top edge.
    let next: Region = [0, 1, 0, 5];
    let zooms = [
        zoom_at((0.0, 3.0, 1.0), REGION),
        zoom_at((1.5, 2.5, 1.0), next),
    ];
    let frame = &frames_of(&colored_cells(&[], &zooms))[2];
    let view = View {
        scale: 2.0,
        left: -6.0,
        top: -2.5,
    };
    let dim = |row, column| {
        let outside = |region| f64::from(u8::from(!is_in(region, row, column)));
        DIM * (0.5 * outside(REGION) + 0.5 * outside(next))
    };
    assert_view(frame, view, dim, "the change of the region");
}

#[test]
fn a_zoom_of_level_1_only_dims() {
    let mut zoom = zoom();
    zoom["level"] = json!(1.0);
    let frame = &frames_of(&colored_cells(&[], &[zoom]))[1];
    assert_view(frame, FULL_LEVEL.at(0.0), dim_at(1.0), "level 1");
}

#[test]
fn a_gif_shows_the_zooms_as_an_mp4_does() {
    let recording = colored_cells(&[], &[zoom()]);
    let gif = export_frames(&recording, "out.gif", &["--fps", "1"]);
    assert!(gif == frames_of(&recording), "the frames differ");
}

/// The top-left pixel of the cell at `row` and `column` in the view [`FULL_LEVEL`].
fn zoomed_corner(row: u32, column: u32) -> (u32, u32) {
    let (left, top) = cell_corner(2 * row, 2 * column);
    (left - 12 * CELL_WIDTH, top - 5 * CELL_HEIGHT)
}

/// A box around `region` with a red border from 1 s to 3 s.
fn red_box([first_row, last_row, first_column, last_column]: Region) -> Value {
    json!({
        "start": 1.0, "duration": 2.0, "transition": {"kind": "instant"},
        "highlight": {
            "kind": "box", "first_row": first_row, "last_row": last_row,
            "first_column": first_column, "last_column": last_column, "color": "#ff0000",
        },
    })
}

/// Asserts that the edges of a box of one color are at `expected`. The scale mixes
/// the colors at an edge, thus the pure color can start 1 px after the edge.
fn assert_box(shown: Option<(u32, u32, u32, u32)>, expected: (u32, u32, u32, u32), case: &str) {
    let shown = shown.unwrap_or_else(|| panic!("{case} does not show"));
    let edges = |(left, top, right, bottom)| [left, top, right, bottom];
    let mut pairs = edges(shown).into_iter().zip(edges(expected));
    assert!(
        pairs.all(|(shown, expected)| shown.abs_diff(expected) <= 1),
        "{case} is at {shown:?}, and not at {expected:?}"
    );
}

/// The marks are outside the region, thus the dim is under them.
#[test]
fn the_highlights_and_the_texts_over_the_terminal_scale_with_it_and_are_not_dim() {
    let marks = [note(1.0, 2.0, "", &overlay(5, 7)), red_box([3, 3, 14, 14])];
    let plain = &frames_of(&colored_cells(&marks, &[]))[1];
    let frame = &frames_of(&colored_cells(&marks, &[zoom()]))[1];

    let (left, top) = zoomed_corner(5, 7);
    let plain = color_box(plain, YELLOW).expect("the text shows");
    let (width, height) = (plain.2 - plain.0, plain.3 - plain.1);
    let expected = (left, top, left + 2 * width, top + 2 * height);
    assert_box(color_box(frame, YELLOW), expected, "the text");

    // The border is 8 px wide, and it is outside the cell.
    let (left, top) = zoomed_corner(3, 14);
    let expected = (
        left - 16,
        top - 16,
        left + 2 * CELL_WIDTH + 16,
        top + 2 * CELL_HEIGHT + 16,
    );
    assert_box(color_box(frame, RED), expected, "the border");
}

/// At the full screen, a text can show in the margin. During a zoom, the view cuts
/// each part outside the screen.
#[test]
fn the_view_cuts_a_text_that_starts_on_the_last_column() {
    let text = note(1.0, 2.0, "wide text", &overlay(4, COLUMNS - 1));
    let in_margin = |frame: &RgbImage| {
        let margin = |(x, y, _): &(u32, u32, &Rgb<u8>)| !is_in_terminal(*x, *y);
        let mut pixels = frame.enumerate_pixels().filter(margin);
        pixels.any(|(_, _, color)| *color != BACKGROUND)
    };
    let zooms = [zoom_at((1.0, 2.0, 0.0), [4, 5, 16, 19])];
    let texts = [text];
    let recording = colored_cells(&texts, &zooms);
    let frame = &frames_of(&recording)[1];
    assert!(color_box(frame, YELLOW).is_some(), "the text shows");
    assert!(!in_margin(frame), "a part shows in the margin");
    assert!(in_margin(&frames_of(&colored_cells(&texts, &[]))[1]));
}

#[test]
fn a_text_in_a_band_does_not_move_and_the_terminal_does_not_go_over_it() {
    let texts = [
        note(0.0, 4.0, "above", &above()),
        note(0.0, 4.0, "below", &below()),
        // At the full screen, the box goes over the band below.
        red_box([5, 5, 8, 13]),
    ];
    let plain = &frames_of(&colored_cells(&texts, &[]))[0];
    let frame = &frames_of(&colored_cells(&texts, &[zoom()]))[1];
    assert_eq!(frame.dimensions(), plain.dimensions());

    let band = box_height(1) + 2 * BAND_GAP;
    let terminal = MARGIN + band..MARGIN + band + ROWS * CELL_HEIGHT;
    for (x, y, pixel) in frame.enumerate_pixels() {
        if !terminal.contains(&y) {
            assert_eq!(pixel, plain.get_pixel(x, y), "({x}, {y})");
        }
    }

    // The height of the band is 112.2 px, thus the terminal starts 0.2 px below a
    // full pixel. At the level 2, a color at an edge takes 0.1 more of its neighbor.
    let mix = 0.1 * 255.0 + 1.0;
    let with_no_band = &frames_of(&colored_cells(&texts[2..], &[zoom()]))[1];
    for y in 0..ROWS * CELL_HEIGHT {
        for x in 0..frame.width() {
            let shown = frame.get_pixel(x, terminal.start + y).0;
            let expected = with_no_band.get_pixel(x, MARGIN + y).0;
            let mut pairs = shown.into_iter().zip(expected);
            assert!(
                pairs.all(|(shown, expected)| f64::from(shown.abs_diff(expected)) <= mix),
                "the pixel ({x}, {y}) of the terminal is {shown:?}, and with no band it is \
                 {expected:?}"
            );
        }
    }
}

/// The view of [`REGION`] at the level 2 in a frame of `width` and `height`
/// pixels that cuts the terminal. The region fits and centers in the columns and
/// the rows that the frame shows.
fn view_in_frame((width, height): (u32, u32)) -> View {
    let shown = |size: u32, cell: u32, count: u32| {
        (f64::from(size - MARGIN) / f64::from(cell)).min(f64::from(count))
    };
    let across = shown(width, CELL_WIDTH, COLUMNS);
    let down = shown(height, CELL_HEIGHT, ROWS);
    let [first_row, last_row, first_column, last_column] = REGION.map(f64::from);
    let (end_row, end_column) = (last_row + 1.0, last_column + 1.0);
    let scale = 2.0_f64
        .min(across / (end_column - first_column))
        .min(down / (end_row - first_row))
        .max(1.0);
    let place = |view: f64, count: u32, start: f64, end: f64| {
        (view / 2.0 - scale * (start + end) / 2.0)
            .max(-scale * start)
            .max(view - scale * f64::from(count))
            .min(0.0)
    };
    View {
        scale,
        left: place(across, COLUMNS, first_column, end_column),
        top: place(down, ROWS, first_row, end_row),
    }
}

/// `--resolution` cuts the frame of a recording with no band. The zoom then uses
/// the part of the terminal that the frame shows.
#[test]
fn a_zoom_shows_its_region_in_the_part_of_the_terminal_that_a_resolution_keeps() {
    let recording = colored_cells(&[], &[zoom()]);
    for (width, height) in [(300, 250), (200, 900), (900, 200)] {
        let case = format!("{width}x{height}");
        let frame = frame_at_resolution(&recording, &case);
        assert_eq!(frame.dimensions(), (width, height));
        assert_view(&frame, view_in_frame((width, height)), dim_at(1.0), &case);
    }
}

/// The text starts outside the frame at the full screen, and it shows during the
/// zoom.
#[test]
fn a_zoom_shows_a_text_that_a_resolution_cuts_at_the_full_screen() {
    let (row, column) = (4, 10);
    let text = note(0.0, 4.0, "a text", &overlay(row, column));
    let recording = colored_cells(&[text], &[zoom()]);
    let (width, height) = (300, 250);
    let args = ["--fps", "1", "--resolution", "300x250"];
    let frames = export_frames(&recording, "out.mp4", &args);
    assert_eq!(color_box(&frames[0], YELLOW), None, "the text shows");

    let view = view_in_frame((width, height));
    let corner = |shift: f64, cell: u32, size: u32| {
        let place = f64::from(MARGIN) + (shift + view.scale * f64::from(cell)) * f64::from(size);
        format!("{place:.0}").parse::<u32>().expect("a pixel")
    };
    let expected = (
        corner(view.left, column, CELL_WIDTH),
        corner(view.top, row, CELL_HEIGHT),
        width,
        height,
    );
    assert_box(color_box(&frames[1], YELLOW), expected, "the text");
}

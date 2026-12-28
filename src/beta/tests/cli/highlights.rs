//! The tests of the highlights in the frames of `beta export video`.

use image::{imageops::crop_imm, Rgb, RgbImage};
use serde_json::{json, Value};

use crate::annotations::{
    above, below, box_height, cell_corner, color_box, frame_at_resolution, frames_of, note,
    overlay, pixel, recording, with_fade, BAND_GAP, BLUE, COLUMNS, RED, ROWS, YELLOW,
};
use crate::support::{export_frames, CELL_HEIGHT, CELL_WIDTH, HIDE_CURSOR, MARGIN};

/// The opacity of the black over a dim row.
const DIM: f64 = 0.6;

/// The width of the border of a box, in pixels: 2 px of a web page. A frame has
/// 4 times the size of a page.
const BORDER: u32 = 8;

/// The radius of the corners of a border, in pixels: 3 px of a web page.
const RADIUS: u32 = 12;

/// A recording of 4 s with `annotations` and some text on each row.
fn full_screen(annotations: &[Value]) -> Value {
    let rows: Vec<String> = (0..ROWS).map(|row| format!("row {row} of six")).collect();
    let mut recording = recording(annotations);
    recording["events"][0]["data"] = json!(format!("{HIDE_CURSOR}{}", rows.join("\r\n")));
    recording
}

/// An annotation with no fade that shows `region` from 1 s to 3 s.
fn highlight(region: Value) -> Value {
    json!({
        "start": 1.0, "duration": 2.0, "highlight": region,
        "transition": {"kind": "instant"},
    })
}

/// A row range from `first` to `last`.
fn rows(first: u32, last: u32) -> Value {
    json!({"kind": "rows", "first_row": first, "last_row": last})
}

/// The frame at 1 s of a full screen with `annotations`.
fn frame_with(annotations: &[Value]) -> RgbImage {
    frames_of(&full_screen(annotations)).remove(1)
}

/// `color` over `below` at `opacity`.
fn mix(color: Rgb<u8>, below: Rgb<u8>, opacity: f64) -> [f64; 3] {
    [0, 1, 2].map(|channel| {
        f64::from(color.0[channel]) * opacity + f64::from(below.0[channel]) * (1.0 - opacity)
    })
}

/// Asserts that each pixel of `frame` is the pixel of `plain` with a color over
/// it. `cover` gives that color and its opacity for the pixel at `(x, y)`.
fn assert_cover(
    frame: &RgbImage,
    plain: &RgbImage,
    cover: impl Fn(u32, u32) -> Option<(Rgb<u8>, f64)>,
) {
    assert_eq!(frame.dimensions(), plain.dimensions());
    for (x, y, actual) in frame.enumerate_pixels() {
        let below = *plain.get_pixel(x, y);
        let (color, opacity) = cover(x, y).unwrap_or((below, 0.0));
        let expected = mix(color, below, opacity);
        let is_near = actual
            .0
            .iter()
            .zip(expected)
            .all(|(actual, expected)| (f64::from(*actual) - expected).abs() <= 1.0);
        assert!(
            is_near,
            "the pixel at ({x}, {y}) is {actual:?}, and {color:?} at {opacity} over {below:?} \
             gives {expected:?}"
        );
    }
}

/// Tells if the pixel at `(x, y)` is in a row of the terminal that is not in the
/// range from `first` to `last`.
fn is_in_another_row((x, y): (u32, u32), first: u32, last: u32) -> bool {
    let is_in_terminal = (MARGIN..MARGIN + COLUMNS * CELL_WIDTH).contains(&x)
        && (MARGIN..MARGIN + ROWS * CELL_HEIGHT).contains(&y);
    let in_range = MARGIN + first * CELL_HEIGHT..MARGIN + (last + 1) * CELL_HEIGHT;
    is_in_terminal && !in_range.contains(&y)
}

/// Asserts that black at `opacity` covers the rows of the terminal outside the
/// range from `first` to `last`, and that no other pixel changed.
fn assert_dim(frame: &RgbImage, (first, last): (u32, u32), opacity: f64) {
    assert_cover(frame, &frame_with(&[]), |x, y| {
        is_in_another_row((x, y), first, last).then_some((Rgb([0, 0, 0]), opacity))
    });
}

#[test]
fn a_row_range_dims_each_other_row_only_during_its_time() {
    let plain = frames_of(&full_screen(&[]));
    let frames = frames_of(&full_screen(&[highlight(rows(1, 2))]));
    let same: Vec<bool> = plain.iter().zip(&frames).map(|(a, b)| a == b).collect();
    assert_eq!(same, [true, false, false, true]);
    assert_dim(&frames[1], (1, 2), DIM);
}

#[test]
fn two_row_ranges_each_cover_the_rows_of_the_other_one() {
    let frame = frame_with(&[highlight(rows(1, 1)), highlight(rows(4, 4))]);
    assert_cover(&frame, &frame_with(&[]), |x, y| {
        let count = [1, 4]
            .iter()
            .filter(|row| is_in_another_row((x, y), **row, **row))
            .count();
        // Two dim areas let 0.4 of 0.4 of the light through.
        let opacity = 1.0 - (1.0 - DIM).powi(count.try_into().expect("at most 2"));
        Some((Rgb([0, 0, 0]), opacity))
    });
}

#[test]
fn a_highlight_fades_as_a_text_does() {
    let shown = [0.0, 0.0, 0.0, 0.5, 1.0, 0.5, 0.0, 0.0];
    let frames_with = |region: Value| {
        // Each fade lasts at most half the 2 s of the highlight.
        let list = [with_fade(highlight(region), 5.0)];
        let frames = export_frames(&full_screen(&list), "out.mp4", &["--fps", "2"]);
        assert_eq!(frames.len(), shown.len());
        frames.into_iter().zip(shown)
    };
    for (frame, opacity) in frames_with(rows(1, 2)) {
        assert_dim(&frame, (1, 2), DIM * opacity);
    }
    let (plain, (left, top)) = (frame_with(&[]), cell_corner(2, 3));
    let border = (boxed([1, 2, 3, 6], "#ff0000"), (left - BORDER / 2, top));
    for (region, (x, y)) in [border, (arrow(2, 9, "left"), arrow_shaft(2, 9))] {
        let place = |frame: &RgbImage| crop_imm(frame, x, y, 1, 1).to_image();
        for (frame, opacity) in frames_with(region) {
            assert_cover(&place(&frame), &place(&plain), |_, _| Some((RED, opacity)));
        }
    }
}

#[test]
fn a_row_range_outside_the_screen_or_with_a_bad_order_gets_one_row() {
    // A row after the last one becomes the last one. A range that ends before its
    // start gets its first row.
    for (first, last, shown) in [
        (4, 99, (4, 5)),
        (50, 60, (5, 5)),
        (65_535, 65_535, (5, 5)),
        (4, 2, (4, 4)),
    ] {
        assert_dim(&frame_with(&[highlight(rows(first, last))]), shown, DIM);
    }
}

#[test]
fn a_highlight_with_an_unusable_time_does_not_show() {
    let at = |start: f64, duration: f64| {
        let mut annotation = highlight(rows(1, 2));
        annotation["start"] = json!(start);
        annotation["duration"] = json!(duration);
        annotation
    };
    let frames = frames_of(&full_screen(&[at(-1.0, 3.0), at(1.0, 0.0), at(3.0, -2.0)]));
    assert!(frames == frames_of(&full_screen(&[])), "a highlight shows");
}

/// The first row, the last row, the first column, and the last column of a box.
type Region = [u32; 4];

/// A box around `region` with a border of `color`.
fn boxed([first_row, last_row, first_column, last_column]: Region, color: &str) -> Value {
    json!({
        "kind": "box", "first_row": first_row, "last_row": last_row,
        "first_column": first_column, "last_column": last_column, "color": color,
    })
}

/// The box of pixels of the cells of a region, as `(left, top, right, bottom)`.
/// The right and the bottom are not in the box.
fn cells_box([first_row, last_row, first_column, last_column]: Region) -> (u32, u32, u32, u32) {
    let (left, top) = cell_corner(first_row, first_column);
    let (right, bottom) = cell_corner(last_row + 1, last_column + 1);
    (left, top, right, bottom)
}

/// Asserts that a red border goes around `region`, outside its cells, with round
/// corners, and that no other pixel changed.
fn assert_border(frame: &RgbImage, region: Region) {
    let plain = frame_with(&[]);
    let (left, top, right, bottom) = cells_box(region);
    let (outer_left, outer_top) = (left - BORDER, top - BORDER);
    let (outer_right, outer_bottom) = (right + BORDER, bottom + BORDER);

    // On the diagonal, the arc is `RADIUS - RADIUS / sqrt(2)`, 3.5 px, from each
    // side of the corner.
    for (x, y, inward_x, inward_y) in [
        (outer_left, outer_top, 1, 1),
        (outer_right - 1, outer_top, -1, 1),
        (outer_left, outer_bottom - 1, 1, -1),
        (outer_right - 1, outer_bottom - 1, -1, -1),
    ] {
        let at = |distance: i32| {
            let x = x.checked_add_signed(distance * inward_x).expect("a column");
            let y = y.checked_add_signed(distance * inward_y).expect("a row");
            (x, y)
        };
        assert_eq!(pixel(frame, at(1)), pixel(&plain, at(1)), "{region:?}");
        assert_eq!(pixel(frame, at(6)), RED, "{region:?}");
    }

    // The check of the other pixels leaves out the squares of the round corners.
    let is_in_corner = |x: u32, y: u32| {
        (x < outer_left + RADIUS || x >= outer_right - RADIUS)
            && (y < outer_top + RADIUS || y >= outer_bottom - RADIUS)
    };
    let mut rest = frame.clone();
    for (x, y, pixel) in rest.enumerate_pixels_mut() {
        let is_cell = (left..right).contains(&x) && (top..bottom).contains(&y);
        if is_in_corner(x, y) && !is_cell {
            *pixel = *plain.get_pixel(x, y);
        }
    }
    assert_cover(&rest, &plain, |x, y| {
        let is_outer = (outer_left..outer_right).contains(&x)
            && (outer_top..outer_bottom).contains(&y)
            && !is_in_corner(x, y);
        let is_cell = (left..right).contains(&x) && (top..bottom).contains(&y);
        (is_outer && !is_cell).then_some((RED, 1.0))
    });
}

#[test]
fn a_box_gets_a_border_outside_its_cells() {
    let whole_screen = [0, ROWS - 1, 0, COLUMNS - 1];
    for region in [[1, 2, 3, 6], [0, 0, 0, 0], whole_screen] {
        assert_border(&frame_with(&[highlight(boxed(region, "#ff0000"))]), region);
    }
}

#[test]
fn a_box_outside_the_screen_or_with_a_bad_order_gets_the_nearest_cells() {
    for (region, shown) in [
        ([4, 99, 18, 999], [4, 5, 18, 19]),
        ([50, 60, 100, 200], [5, 5, 19, 19]),
        ([4, 2, 8, 3], [4, 4, 8, 8]),
    ] {
        assert_border(&frame_with(&[highlight(boxed(region, "#ff0000"))]), shown);
    }
}

#[test]
fn a_box_with_a_color_that_is_not_rrggbb_does_not_show() {
    // The browser ignores such a color in the web export.
    for color in ["red", "#f00", "#ff00é"] {
        let frame = frame_with(&[highlight(boxed([1, 2, 3, 6], color))]);
        assert!(frame == frame_with(&[]), "the color {color:?} shows");
    }
}

#[test]
fn a_border_scales_with_the_frame() {
    // The natural size with the band is 780x750, thus the scale is one half.
    let region = [1, 2, 3, 6];
    let band = note(0.0, 4.0, "Hello", &below());
    let list = [highlight(boxed(region, "#ff0000")), band];
    let frame = frame_at_resolution(&full_screen(&list), "390x375");
    let (left, top, right, bottom) = cells_box(region);
    let shown = color_box(&frame, RED).expect("the border shows");
    for (edge, natural) in [
        (shown.0, left - BORDER),
        (shown.1, top - BORDER),
        (shown.2, right + BORDER),
        (shown.3, bottom + BORDER),
    ] {
        assert!(
            (2 * edge).abs_diff(natural) <= 2,
            "{shown:?} is not at half of the border around {region:?}"
        );
    }
    // The line on the left is half as thick too.
    let middle = (top + bottom) / 4;
    let thickness = (0..frame.width())
        .take_while(|x| *x < (left + right) / 4)
        .filter(|x| pixel(&frame, (*x, middle)) == RED)
        .count();
    assert_eq!(thickness, 4);
}

#[test]
fn a_border_shows_at_a_very_small_scale() {
    // The scale is 39 / 780. Thus the border is 0.4 px, and it gets 1 px.
    let band = note(0.0, 4.0, "Hello", &below());
    let list = [highlight(boxed([1, 4, 3, 16], "#ff0000")), band];
    let frame = frame_at_resolution(&full_screen(&list), "39x38");
    assert!(color_box(&frame, RED).is_some(), "the border does not show");
}

/// The length of an arrow, in pixels: 3 cell heights.
const ARROW_LENGTH: u32 = 3 * CELL_HEIGHT;

/// The four directions of an arrow.
const DIRECTIONS: [&str; 4] = ["up", "down", "left", "right"];

/// A red arrow that points at the cell at `row` and `column`.
fn arrow(row: u32, column: u32, direction: &str) -> Value {
    json!({
        "kind": "arrow", "row": row, "column": column, "direction": direction,
        "color": "#ff0000",
    })
}

/// The smallest box that holds each pixel of `frame` that is not the pixel of
/// `plain`, as `(left, top, right, bottom)`. The right and the bottom are not in
/// the box.
fn changed_box(frame: &RgbImage, plain: &RgbImage) -> Option<(u32, u32, u32, u32)> {
    let changed = || {
        frame
            .enumerate_pixels()
            .filter(|(x, y, pixel)| *pixel != plain.get_pixel(*x, *y))
    };
    Some((
        changed().map(|(x, _, _)| x).min()?,
        changed().map(|(_, y, _)| y).min()?,
        changed().map(|(x, _, _)| x).max()? + 1,
        changed().map(|(_, y, _)| y).max()? + 1,
    ))
}

/// The box of an arrow that points at the cell at `row` and `column`, as
/// `(left, top, right, bottom)`. The tip is in the middle of one of its sides, and
/// that side touches the cell.
fn arrow_box(row: u32, column: u32, direction: &str) -> (u32, u32, u32, u32) {
    let (left, top, right, bottom) = cells_box([row, row, column, column]);
    // A cell is 23 px wide and an arrow is 53 px wide.
    let beside = (CELL_HEIGHT - CELL_WIDTH) / 2;
    match direction {
        "up" => (left - beside, bottom, right + beside, bottom + ARROW_LENGTH),
        "down" => (left - beside, top - ARROW_LENGTH, right + beside, top),
        "left" => (right, top, right + ARROW_LENGTH, bottom),
        "right" => (left - ARROW_LENGTH, top, left, bottom),
        other => panic!("no direction {other}"),
    }
}

/// How far the middle of the pixel at `(x, y)` is behind the tip of an arrow in
/// the box `area`, and how far it is from the middle line of that arrow.
fn from_tip((x, y): (u32, u32), area: (u32, u32, u32, u32), direction: &str) -> (f64, f64) {
    let (left, top, right, bottom) = area;
    let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
    let to_middle = |place: f64, start: u32, end: u32| (place - f64::from(start + end) / 2.0).abs();
    match direction {
        "up" => (y - f64::from(top), to_middle(x, left, right)),
        "down" => (f64::from(bottom) - y, to_middle(x, left, right)),
        "left" => (x - f64::from(left), to_middle(y, top, bottom)),
        "right" => (f64::from(right) - x, to_middle(y, top, bottom)),
        other => panic!("no direction {other}"),
    }
}

#[test]
fn an_arrow_touches_its_cell_and_points_at_it() {
    let plain = frame_with(&[]);
    // The head has 0.4 of the length, and the shaft has 0.3 of the width.
    let (head, half_width) = (0.4 * f64::from(ARROW_LENGTH), f64::from(CELL_HEIGHT) / 2.0);
    for direction in DIRECTIONS {
        let frame = frame_with(&[highlight(arrow(2, 9, direction))]);
        let area = arrow_box(2, 9, direction);
        assert_eq!(changed_box(&frame, &plain), Some(area), "{direction}");

        for (x, y, actual) in frame.enumerate_pixels() {
            let (behind, beside) = from_tip((x, y), area, direction);
            let half = if behind < head {
                half_width * behind / head
            } else {
                0.3 * half_width
            };
            // A pixel on an edge of the arrow has a part of the color.
            let is_on_edge = (half - beside).abs() < 1.0 || (behind - head).abs() < 1.0;
            let is_in_box = (0.0..f64::from(ARROW_LENGTH)).contains(&behind);
            if is_in_box && is_on_edge {
                continue;
            }
            let expected = if is_in_box && beside < half {
                RED
            } else {
                *plain.get_pixel(x, y)
            };
            assert_eq!(*actual, expected, "{direction}: the pixel at ({x}, {y})");
        }
    }
}

#[test]
fn an_arrow_at_a_cell_outside_the_screen_points_at_the_last_cell() {
    let plain = frame_with(&[]);
    let frame = frame_with(&[highlight(arrow(99, 999, "right"))]);
    let expected = arrow_box(ROWS - 1, COLUMNS - 1, "right");
    assert_eq!(changed_box(&frame, &plain), Some(expected));
}

#[test]
fn the_frame_cuts_an_arrow_that_is_longer_than_its_margin() {
    let plain = frame_with(&[]);
    let (left, top, _, bottom) = cells_box([0, 0, 0, 0]);
    let frame = frame_with(&[highlight(arrow(0, 0, "right"))]);
    assert_eq!(changed_box(&frame, &plain), Some((0, top, left, bottom)));
    let frame = frame_with(&[highlight(arrow(0, 0, "down"))]);
    let (_, cut_top, _, cut_bottom) = changed_box(&frame, &plain).expect("the arrow shows");
    assert_eq!((cut_top, cut_bottom), (0, top));
}

#[test]
fn an_arrow_with_a_color_that_is_not_rrggbb_does_not_show() {
    let mut region = arrow(2, 9, "left");
    region["color"] = json!("none");
    assert!(frame_with(&[highlight(region)]) == frame_with(&[]));
}

#[test]
fn an_arrow_scales_with_the_frame() {
    // The natural size with the band is 780x750, thus the scale is one half.
    let band = note(0.0, 4.0, "Hello", &below());
    let frame_of = |list: &[Value]| frame_at_resolution(&full_screen(list), "390x375");
    let plain = frame_of(std::slice::from_ref(&band));
    let frame = frame_of(&[band, highlight(arrow(2, 9, "left"))]);
    let (left, top, right, bottom) = changed_box(&frame, &plain).expect("the arrow shows");
    let natural = arrow_box(2, 9, "left");
    for (edge, natural) in [
        (left, natural.0),
        (top, natural.1),
        (right, natural.2),
        (bottom, natural.3),
    ] {
        assert!(
            (2 * edge).abs_diff(natural) <= 3,
            "({left}, {top}, {right}, {bottom}) is not at half of {natural:?}"
        );
    }
}

#[test]
fn a_dim_area_is_under_each_box_and_each_arrow() {
    let dim = highlight(rows(0, 0));
    let border = highlight(boxed([2, 3, 3, 6], "#ff0000"));
    let pointer = highlight(arrow(3, 9, "left"));
    let dim_first = frame_with(&[dim.clone(), border.clone(), pointer.clone()]);
    let dim_last = frame_with(&[border, pointer, dim]);
    assert!(dim_first == dim_last, "a dim area covers a highlight");
    assert_eq!(pixel(&dim_last, arrow_shaft(3, 9)), RED);
}

/// A pixel in the shaft of an arrow that points left at the cell at `row` and
/// `column`.
fn arrow_shaft(row: u32, column: u32) -> (u32, u32) {
    let (left, top, _, _) = arrow_box(row, column, "left");
    (left + 100, top + CELL_HEIGHT / 2)
}

#[test]
fn a_later_box_or_arrow_goes_over_an_earlier_one() {
    // The arrow from column 3 goes over the left line of the box at column 6.
    let blue_box = highlight(boxed([2, 4, 6, 15], "#0000ff"));
    let pointer = highlight(arrow(3, 3, "left"));
    let crossing = (cell_corner(3, 6).0 - BORDER / 2, arrow_shaft(3, 3).1);
    let frame = frame_with(&[blue_box.clone(), pointer.clone()]);
    assert_eq!(pixel(&frame, crossing), RED);
    let frame = frame_with(&[pointer, blue_box]);
    assert_eq!(pixel(&frame, crossing), BLUE);
}

#[test]
fn each_text_is_over_each_highlight() {
    let marks = [
        highlight(rows(0, 0)),
        highlight(boxed([3, 3, 4, 8], "#ff0000")),
        highlight(arrow(3, 9, "left")),
        // The arrows go over the two bands.
        highlight(arrow(0, 9, "down")),
        highlight(arrow(ROWS - 1, 9, "up")),
    ];
    // The text over the terminal covers a part of the box and of its arrow.
    let texts = [
        note(1.0, 2.0, "Hello", &overlay(3, 7)),
        note(1.0, 2.0, "Hello", &above()),
        note(1.0, 2.0, "Hello", &below()),
    ];
    let only_texts = frame_with(&texts);
    let mixed: Vec<Value> = texts.iter().chain(&marks).cloned().collect();
    let frame = frame_with(&mixed);

    let band_height = box_height(1) + 2 * BAND_GAP;
    assert_eq!(frame.dimensions(), only_texts.dimensions());
    // The arrow at the cell in column 9 starts at column 10.
    let (on_arrow, _) = cell_corner(3, 11);
    let middle = cell_corner(0, 9).0 + CELL_WIDTH / 2;
    let below_terminal = MARGIN + band_height + ROWS * CELL_HEIGHT;
    for (name, x, top) in [
        ("over", on_arrow, MARGIN + band_height + 3 * CELL_HEIGHT),
        ("above", middle, MARGIN + BAND_GAP),
        ("below", middle, below_terminal + BAND_GAP),
    ] {
        // Each pixel of the box at the column `x`, from its top to its bottom.
        let column = |frame: &RgbImage| -> Vec<Rgb<u8>> {
            (top..top + box_height(1))
                .map(|y| pixel(frame, (x, y)))
                .collect()
        };
        assert!(column(&only_texts).contains(&YELLOW), "no text {name}");
        assert_eq!(column(&frame), column(&only_texts), "the text {name}");
    }
    // The arrow shows between the terminal and the box of the band.
    assert_eq!(pixel(&frame, (middle, below_terminal + 10)), RED);
}

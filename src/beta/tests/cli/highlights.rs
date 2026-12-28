//! The tests of the highlights in the frames of `beta export video`.

use image::{Rgb, RgbImage};
use serde_json::{json, Value};

use crate::annotations::{frames_of, recording, with_fade, COLUMNS, ROWS};
use crate::support::{export_frames, CELL_HEIGHT, CELL_WIDTH, HIDE_CURSOR, MARGIN};

/// The opacity of the black over a dim row.
const DIM: f64 = 0.6;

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
    // Each fade lasts at most half the 2 s of the highlight.
    let list = [with_fade(highlight(rows(1, 2)), 5.0)];
    let frames = export_frames(&full_screen(&list), "out.mp4", &["--fps", "2"]);
    let shown = [0.0, 0.0, 0.0, 0.5, 1.0, 0.5, 0.0, 0.0];
    assert_eq!(frames.len(), shown.len());
    for (frame, opacity) in frames.iter().zip(shown) {
        assert_dim(frame, (1, 2), DIM * opacity);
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

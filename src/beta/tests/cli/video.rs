//! The tests of the terminal in the frames of `beta export video`.

use image::{Rgb, RgbImage};
use serde_json::json;

use crate::support::{
    export_frames, BACKGROUND, CELL_HEIGHT, CELL_WIDTH, HIDE_CURSOR, MARGIN, THEME_TEXT,
};

/// The one frame of a terminal of 12 columns and 4 rows that got `output`.
fn frame_of(output: &str) -> RgbImage {
    let recording = json!({
        "version": 2, "width": 12, "height": 4, "timestamp": 0.0, "duration": 0.5,
        "command": "sh", "title": "video", "env": {},
        "events": [{"time": 0.0, "type": "o", "data": output}],
    });
    let mut frames = export_frames(&recording, "out.mp4", &["--fps", "1"]);
    assert_eq!(frames.len(), 1, "0.5 s at 1 frame each second is one frame");
    frames.remove(0)
}

/// The smallest box that holds each pixel that is not the background, as
/// `(left, top, right, bottom)`. The right and the bottom are not in the box.
fn painted_box(frame: &RgbImage) -> (u32, u32, u32, u32) {
    let painted: Vec<(u32, u32)> = frame
        .enumerate_pixels()
        .filter(|(_, _, pixel)| **pixel != BACKGROUND)
        .map(|(x, y, _)| (x, y))
        .collect();
    assert!(!painted.is_empty(), "the frame holds no painted pixel");
    (
        painted.iter().map(|p| p.0).min().unwrap(),
        painted.iter().map(|p| p.1).min().unwrap(),
        painted.iter().map(|p| p.0).max().unwrap() + 1,
        painted.iter().map(|p| p.1).max().unwrap() + 1,
    )
}

#[test]
fn a_character_is_inside_the_row_that_holds_it() {
    // Row 1, column 2. The `g` and the `|` go below the baseline, and the
    // `|` and the `É` go high above it.
    let frame = frame_of(&format!("{HIDE_CURSOR}\r\n  g|É"));
    let (left, top, right, bottom) = painted_box(&frame);
    let row_top = MARGIN + CELL_HEIGHT;
    assert!(
        top >= row_top && bottom <= row_top + CELL_HEIGHT,
        "the text is in the pixel rows {top}..{bottom}, and its row is {row_top}..{}",
        row_top + CELL_HEIGHT
    );
    let text_left = MARGIN + 2 * CELL_WIDTH;
    assert!(
        left >= text_left && right <= text_left + 3 * CELL_WIDTH,
        "the text is in the pixel columns {left}..{right}, and its cells are {text_left}..{}",
        text_left + 3 * CELL_WIDTH
    );
}

#[test]
fn the_block_cursor_fills_its_cell() {
    // The cursor is on row 1, column 2, and the frame holds no character.
    let frame = frame_of("\r\n  ");
    let left = MARGIN + 2 * CELL_WIDTH;
    let top = MARGIN + CELL_HEIGHT;
    assert_eq!(
        painted_box(&frame),
        (left, top, left + CELL_WIDTH, top + CELL_HEIGHT)
    );
}

#[test]
fn a_character_under_the_cursor_shows_inside_the_cursor() {
    // The cursor goes back onto the `g`, thus the `g` has the background color.
    let frame = frame_of("g\u{8}");
    let cell_pixels = CELL_WIDTH * CELL_HEIGHT;
    let mut inverted = 0;
    for y in MARGIN..MARGIN + CELL_HEIGHT {
        for x in MARGIN..MARGIN + CELL_WIDTH {
            if *frame.get_pixel(x, y) == BACKGROUND {
                inverted += 1;
            }
        }
    }
    assert!(
        inverted > 50 && inverted < cell_pixels / 2,
        "{inverted} of the {cell_pixels} pixels of the cursor show the character"
    );
    assert_eq!(
        painted_box(&frame),
        (MARGIN, MARGIN, MARGIN + CELL_WIDTH, MARGIN + CELL_HEIGHT),
        "the character has no pixel outside the cursor"
    );
}

/// The sequence that makes the cursor a steady block.
const STEADY_BLOCK: &str = "\u{1b}[2 q";

/// The sequence that makes the cursor a steady underline.
const STEADY_UNDERLINE: &str = "\u{1b}[4 q";

/// The sequence that makes the cursor a steady bar.
const STEADY_BAR: &str = "\u{1b}[6 q";

/// The thickness of an underline cursor and of a bar cursor, in pixels.
const CURSOR_LINE: u32 = 4;

/// The box of the cursor of `shape`, one of the sequences above, on the cell at
/// `column` and `row`, as `(left, top, right, bottom)`.
fn cursor_box(shape: &str, column: u32, row: u32) -> (u32, u32, u32, u32) {
    let left = MARGIN + column * CELL_WIDTH;
    let top = MARGIN + row * CELL_HEIGHT;
    let (right, bottom) = (left + CELL_WIDTH, top + CELL_HEIGHT);
    match shape {
        STEADY_UNDERLINE => (left, bottom - CURSOR_LINE, right, bottom),
        STEADY_BAR => (left, top, left + CURSOR_LINE, bottom),
        _ => (left, top, right, bottom),
    }
}

/// Tells if the pixel at `x` and `y` is in `area`, a box of [`cursor_box`].
fn is_in((left, top, right, bottom): (u32, u32, u32, u32), x: u32, y: u32) -> bool {
    (left..right).contains(&x) && (top..bottom).contains(&y)
}

#[test]
fn each_cursor_shape_has_its_own_place_in_its_cell() {
    // The cursor is on row 1, column 2, and the frame holds no character.
    for shape in [STEADY_BLOCK, STEADY_UNDERLINE, STEADY_BAR] {
        let frame = frame_of(&format!("{shape}\r\n  "));
        let area = cursor_box(shape, 2, 1);
        for (x, y, pixel) in frame.enumerate_pixels() {
            let expected = if is_in(area, x, y) {
                THEME_TEXT
            } else {
                BACKGROUND
            };
            assert_eq!(*pixel, expected, "{shape:?}: the pixel at {x}, {y}");
        }
    }
}

#[test]
fn an_underline_cursor_and_a_bar_cursor_keep_the_character_of_the_cell() {
    // The cursor goes back onto the red `g`. Each pixel outside the line of the
    // cursor is the same as in a frame with no cursor.
    let text = "\u{1b}[38;2;200;10;20mg\u{8}";
    let plain = frame_of(&format!("{HIDE_CURSOR}{text}"));
    for shape in [STEADY_UNDERLINE, STEADY_BAR] {
        let frame = frame_of(&format!("{shape}{text}"));
        let area = cursor_box(shape, 0, 0);
        for (x, y, pixel) in frame.enumerate_pixels() {
            let expected = if is_in(area, x, y) {
                Rgb([200, 10, 20])
            } else {
                *plain.get_pixel(x, y)
            };
            assert_eq!(*pixel, expected, "{shape:?}: the pixel at {x}, {y}");
        }
    }
}

#[test]
fn osc_12_sets_the_color_of_each_cursor_shape_and_osc_112_resets_it() {
    let set = "\u{1b}]12;#ffcc00\u{7}";
    let reset = "\u{1b}]112\u{7}";
    for shape in [STEADY_BLOCK, STEADY_UNDERLINE, STEADY_BAR] {
        let (left, top, right, bottom) = cursor_box(shape, 0, 0);
        for (output, expected) in [
            (format!("{shape}{set}"), Rgb([255, 204, 0])),
            (format!("{shape}{set}{reset}"), THEME_TEXT),
        ] {
            let frame = frame_of(&output);
            assert_eq!(
                painted_box(&frame),
                (left, top, right, bottom),
                "{output:?}"
            );
            for (x, y) in [(left, top), (right - 1, bottom - 1)] {
                assert_eq!(*frame.get_pixel(x, y), expected, "{output:?}");
            }
        }
    }
}

#[test]
fn a_character_under_a_block_cursor_of_a_color_has_the_background_of_its_cell() {
    let frame = frame_of("\u{1b}[48;2;10;20;30mg\u{8}\u{1b}]12;#ffcc00\u{7}");
    let area = cursor_box(STEADY_BLOCK, 0, 0);
    let count = |color: Rgb<u8>| {
        frame
            .enumerate_pixels()
            .filter(|(x, y, pixel)| is_in(area, *x, *y) && **pixel == color)
            .count()
    };
    let (cursor, character) = (count(Rgb([255, 204, 0])), count(Rgb([10, 20, 30])));
    assert!(
        cursor > character && character > 0,
        "{cursor} pixels of the cell show the cursor, and {character} show the character"
    );
}

#[test]
fn a_line_cursor_shows_in_a_frame_that_scales_the_terminal_down() {
    // The band of an annotation that shows later makes the terminal scale down
    // to 1/10, and there the line of the cursor is less than half a pixel.
    for shape in [STEADY_UNDERLINE, STEADY_BAR] {
        let recording = json!({
            "version": 2, "width": 12, "height": 4, "timestamp": 0.0, "duration": 0.5,
            "command": "sh", "title": "video", "env": {},
            "events": [{"time": 0.0, "type": "o", "data": shape}],
            "annotations": [{
                "start": 0.4, "duration": 0.1, "text": "later",
                "position": {"kind": "above"},
                "style": {
                    "background": "#ffff00", "foreground": "#000000",
                    "font_scale": 1.0, "corner_radius": 0.0,
                },
                "transition": {"kind": "instant"},
            }],
        });
        let args = ["--fps", "1", "--resolution", "60x64"];
        let frames = export_frames(&recording, "out.mp4", &args);
        assert_eq!(frames.len(), 1, "{shape:?}");
        let (left, top, right, bottom) = painted_box(&frames[0]);
        assert_eq!(
            (right - left).min(bottom - top),
            1,
            "{shape:?}: the cursor is {left}..{right} by {top}..{bottom}"
        );
        assert!(
            (right - left).max(bottom - top) > 1,
            "{shape:?}: the cursor is one pixel"
        );
    }
}

/// The sequence that makes the cursor a blinking bar.
const BLINKING_BAR: &str = "\u{1b}[5 q";

/// For each frame of a video of 2 s with 4 frames each second, `#` when it
/// shows a cursor and `.` when it shows none, as [`cursor_at_fps`] tells.
fn cursor_in_each_frame(events: &[(f64, &str, &str)]) -> String {
    cursor_at_fps("4", events)
}

/// For each frame of an MP4 video of 2 s with `fps` frames each second, `#` when
/// it shows a cursor and `.` when it shows none, as [`cursor_in`] tells.
fn cursor_at_fps(fps: &str, events: &[(f64, &str, &str)]) -> String {
    cursor_in("out.mp4", fps, events)
}

/// For each frame that FFmpeg gets for a video of 2 s at `--fps` `fps`, `#` when
/// it shows a cursor and `.` when it shows none. The ending of `output_name`
/// gives the format of the video. Each of `events` is its time, its type (`o`
/// for output, `i` for input), and its data. The events print no character.
fn cursor_in(output_name: &str, fps: &str, events: &[(f64, &str, &str)]) -> String {
    let events: Vec<_> = events
        .iter()
        .map(|(time, kind, data)| json!({"time": time, "type": kind, "data": data}))
        .collect();
    let recording = json!({
        "version": 2, "width": 12, "height": 4, "timestamp": 0.0, "duration": 2.0,
        "command": "sh", "title": "video", "env": {}, "events": events,
    });
    export_frames(&recording, output_name, &["--fps", fps])
        .iter()
        .map(|frame| {
            if frame.pixels().any(|pixel| *pixel != BACKGROUND) {
                '#'
            } else {
                '.'
            }
        })
        .collect()
}

#[test]
fn a_blinking_cursor_is_on_for_half_a_second_and_off_for_half_a_second() {
    for blinking in [BLINKING_BAR, "\u{1b}[?12h"] {
        let frames = cursor_in_each_frame(&[(0.0, "o", blinking)]);
        assert_eq!(frames, "##..##..", "{blinking:?}");
    }
}

#[test]
fn a_blinking_cursor_blinks_at_the_rate_of_the_private_sequence() {
    let at_rate = |blinks: &str| format!("{BLINKING_BAR}\u{1b}]7990;blink-rate={blinks}\u{7}");
    let fast = at_rate("2");
    for (output, expected) in [
        (at_rate("0.5"), "####...."),
        (at_rate("1"), "##..##.."),
        (fast.clone(), "#.#.#.#."),
        // A value that is no rate changes nothing.
        (at_rate("fast"), "##..##.."),
        // Each reset gives the default rate. The full reset also stops the
        // blink, thus the sequence of the blink comes again.
        (format!("{fast}\u{1b}]7990\u{7}"), "##..##.."),
        (format!("{fast}\u{1b}c{BLINKING_BAR}"), "##..##.."),
        // The rate starts no blink.
        (format!("{fast}{STEADY_BAR}"), "########"),
    ] {
        let frames = cursor_in_each_frame(&[(0.0, "o", &output)]);
        assert_eq!(frames, expected, "{output:?}");
    }
}

#[test]
fn a_blink_has_the_same_number_of_frames_each_time() {
    // The times of these frames have a rounding error, and it must not move a
    // frame to the other half of its blink. An event at 0 s does not show that
    // error. The frames before the event show the steady cursor of a new terminal.
    let output = format!("{BLINKING_BAR}\u{1b}]7990;blink-rate=10\u{7}");
    for (fps, before, blink) in [("20", "####", "#."), ("60", "############", "###...")] {
        let frames = cursor_at_fps(fps, &[(0.2, "o", &output)]);
        let expected = format!("{before}{}", blink.repeat(18));
        assert_eq!(frames, expected, "{fps} frames each second");
    }
}

#[test]
fn a_cursor_that_blinks_too_fast_for_the_frame_rate_stays_on() {
    // With less than 2 frames for each blink, each frame can read the off half,
    // and the cursor then does not show until the next output event. Each event
    // here is at a time that puts a frame into the off half. A GIF has 15 frames
    // each second at most, thus a larger `--fps` gives it no more frames.
    for (output_name, fps, blinks, time) in [
        ("out.mp4", "1", "1", 0.25),
        ("out.mp4", "4", "4", 0.0625),
        ("out.mp4", "4", "2.1", 0.0),
        ("out.mp4", "10", "10", 0.025),
        ("out.gif", "60", "10", 0.0),
        ("out.gif", "60", "7.6", 0.0),
    ] {
        let output = format!("{BLINKING_BAR}\u{1b}]7990;blink-rate={blinks}\u{7}");
        let frames = cursor_in(output_name, fps, &[(time, "o", &output)]);
        assert!(
            !frames.contains('.'),
            "{blinks} blinks at {fps} in {output_name}: {frames}"
        );
    }
}

#[test]
fn a_gif_shows_a_blink_that_has_2_of_its_frames() {
    // The fake FFmpeg gets all of the 120 frames, before the GIF drops any.
    let output = format!("{BLINKING_BAR}\u{1b}]7990;blink-rate=7.5\u{7}");
    let frames = cursor_in("out.gif", "60", &[(0.0, "o", &output)]);
    assert_eq!(frames, "####....".repeat(15));
}

#[test]
fn a_blink_rate_can_change_during_the_video() {
    let fast = "\u{1b}]7990;blink-rate=2\u{7}";
    let events = [(0.0, "o", BLINKING_BAR), (1.0, "o", fast)];
    assert_eq!(cursor_in_each_frame(&events), "##..#.#.");
}

#[test]
fn a_steady_cursor_shows_in_each_frame_and_a_hidden_one_in_no_frame() {
    // A recording that sets no blink has a steady cursor.
    let hidden = format!("{BLINKING_BAR}{HIDE_CURSOR}");
    let stopped = format!("{BLINKING_BAR}\u{1b}[?12l");
    for (output, expected) in [
        ("", "########"),
        (STEADY_BAR, "########"),
        (&stopped, "########"),
        (&hidden, "........"),
    ] {
        let frames = cursor_in_each_frame(&[(0.0, "o", output)]);
        assert_eq!(frames, expected, "{output:?}");
    }
}

#[test]
fn each_output_event_starts_the_blink_again_and_an_input_event_does_not() {
    // The cursor stays on while a program writes, as in a terminal.
    let right = "\u{1b}[C";
    let blink = (0.0, "o", BLINKING_BAR);
    for (event, expected) in [
        ((0.25, "o", right), "###..##."),
        ((0.75, "o", right), "##.##..#"),
        ((0.75, "i", right), "##..##.."),
    ] {
        assert_eq!(cursor_in_each_frame(&[blink, event]), expected, "{event:?}");
    }
}

#[test]
fn a_character_shows_in_its_own_color_while_a_blinking_block_is_off() {
    let recording = |cursor: &str| {
        json!({
            "version": 2, "width": 12, "height": 4, "timestamp": 0.0, "duration": 1.0,
            "command": "sh", "title": "video", "env": {},
            "events": [{"time": 0.0, "type": "o", "data": format!("{cursor}g\u{8}")}],
        })
    };
    let frames_with = |cursor: &str| export_frames(&recording(cursor), "out.mp4", &["--fps", "2"]);
    let (blinking, hidden) = (frames_with("\u{1b}[1 q"), frames_with(HIDE_CURSOR));
    assert!(blinking[0] != hidden[0], "the cursor is on at 0 s");
    assert!(blinking[1] == hidden[1], "the cursor is off at 0.5 s");
}

#[test]
fn each_setting_of_the_private_sequence_changes_the_cursor_of_a_video() {
    // The unit tests of `termvideo` hold the look of each setting. Each event here
    // starts with a reset, and its frame is the one at its time. The animation
    // needs time, thus its frame is half a second after its event.
    const RESET: &str = "\u{1b}]7990\u{7}";
    let looks = [
        (STEADY_BLOCK, "blink-rate=1"),
        (STEADY_BLOCK, "shape=rounded-block"),
        (STEADY_BLOCK, "shape=circle"),
        (STEADY_BLOCK, "fill=outline"),
        (STEADY_BLOCK, "opacity=0.5"),
        (STEADY_BLOCK, "effect=glow"),
        (STEADY_BLOCK, "effect=shadow"),
        (STEADY_UNDERLINE, "size=thin"),
        (STEADY_UNDERLINE, "size=half"),
        (STEADY_BAR, "size=half"),
        (STEADY_BLOCK, "animation=bounce"),
    ];
    let events: Vec<_> = (0_u32..)
        .zip(looks)
        .map(|(time, (shape, field))| {
            let data = format!("{shape}{RESET}\u{1b}]7990;{field}\u{7}");
            json!({"time": time, "type": "o", "data": data})
        })
        .collect();
    let recording = json!({
        "version": 2, "width": 12, "height": 4, "timestamp": 0.0, "duration": looks.len(),
        "command": "sh", "title": "video", "env": {}, "events": events,
    });
    let frames = export_frames(&recording, "out.mp4", &["--fps", "1"]);

    assert_eq!(frames.len(), looks.len());
    for (index, frame) in frames.iter().enumerate() {
        for (other, earlier) in frames.iter().enumerate().take(index) {
            assert!(
                frame != earlier,
                "{:?} looks as {:?}",
                looks[index],
                looks[other]
            );
        }
    }
}

#[test]
fn an_animation_moves_with_the_time_and_starts_again_at_each_output_event() {
    let pulse = format!("{STEADY_BLOCK}\u{1b}]7990;animation=pulse\u{7}");
    let recording = json!({
        "version": 2, "width": 12, "height": 4, "timestamp": 0.0, "duration": 2.0,
        "command": "sh", "title": "video", "env": {},
        "events": [
            {"time": 0.0, "type": "o", "data": pulse},
            {"time": 1.25, "type": "o", "data": "\u{1b}[C"},
        ],
    });
    let widths: Vec<u32> = export_frames(&recording, "out.mp4", &["--fps", "4"])
        .iter()
        .map(|frame| {
            let (left, _, right, _) = painted_box(frame);
            right - left
        })
        .collect();
    // The cell is 23 px wide, and the smallest block has 0.6 of that width. The
    // output at 1.25 s gives the full width again.
    let (full, half, small) = (23, 19, 15);
    assert_eq!(widths, [full, half, small, half, full, full, half, small]);
}

#[test]
fn a_smooth_blink_fades_the_cursor_of_a_video() {
    let smooth = "\u{1b}[1 q\u{1b}]12;#ffffff\u{7}\u{1b}]7990;blink-style=smooth\u{7}";
    let recording = json!({
        "version": 2, "width": 12, "height": 4, "timestamp": 0.0, "duration": 1.0,
        "command": "sh", "title": "video", "env": {},
        "events": [{"time": 0.0, "type": "o", "data": smooth}],
    });
    let reds: Vec<u8> = export_frames(&recording, "out.mp4", &["--fps", "4"])
        .iter()
        .map(|frame| frame.get_pixel(MARGIN + 11, MARGIN + 26).0[0])
        .collect();
    // The background has a red of 40, thus the middle of the fade is 148.
    assert_eq!(reds.len(), 4);
    assert_eq!((reds[0], reds[2]), (255, 40));
    for half in [reds[1], reds[3]] {
        assert!((147..=149).contains(&half), "{reds:?}");
    }
}

//! Tests of the cursor of a frame.

use std::collections::HashMap;
use std::path::PathBuf;

use image::{Rgb, RgbImage};
use termstate::{TerminalState, TerminalTheme};

use super::Cursor;
use crate::layout::{Bands, FrameLayout, PixelBox};
use crate::video::{render_terminal_to_image, FontManager};

/// The size of the terminal of each test.
const COLUMNS: u16 = 5;
const ROWS: u16 = 3;

/// The cell of the cursor of [`frame`]: its column and its row.
const CELL: (usize, usize) = (2, 1);

/// The frame rate of each video that does not test the frame rate.
const FPS: u32 = 60;

/// The color of the cursor in each test, and the text and the background of each
/// cell. No two of them have an equal channel.
const CURSOR: Rgb<u8> = Rgb([250, 20, 100]);
const TEXT: Rgb<u8> = Rgb([10, 240, 200]);
const BACKGROUND: Rgb<u8> = Rgb([60, 80, 40]);

/// The DECSCUSR sequence that gives a steady block.
const BLOCK: &str = "\x1b[2 q";

/// The layout of each frame, at the natural size.
fn layout() -> FrameLayout {
    let no_band = Bands {
        above: 0.0,
        below: 0.0,
    };
    FrameLayout::new(COLUMNS, ROWS, no_band, None)
}

/// The box of the cell of the cursor.
fn cell() -> PixelBox {
    layout().cell(CELL.0, CELL.1)
}

/// The frame of a terminal that got `look`, `since_output` seconds after that
/// output, in a video of `fps` frames each second. `look` sets the shape of the
/// cursor with DECSCUSR, and then the fields of the private sequence after a `|`.
/// Each cell of the terminal has the character `character`.
fn frame_at(look: &str, character: char, since_output: f64, fps: u32) -> RgbImage {
    let (shape, fields) = look.split_once('|').unwrap_or((look, ""));
    let color = |number: u8, Rgb([red, green, blue]): Rgb<u8>| {
        format!("\x1b[{number};2;{red};{green};{blue}m")
    };
    let Rgb([red, green, blue]) = CURSOR;
    let row = character.to_string().repeat(usize::from(COLUMNS));
    let output = format!(
        "{}{}{}\x1b[2;3H\x1b]12;#{red:02x}{green:02x}{blue:02x}\x07{shape}\x1b]7990;{fields}\x07",
        color(38, TEXT),
        color(48, BACKGROUND),
        [row.as_str(); ROWS as usize].join("\r\n"),
    );
    let mut terminal = TerminalState::new(
        usize::from(COLUMNS),
        usize::from(ROWS),
        TerminalTheme::dracula(),
    );
    terminal.process_output(&output).expect("a feed");

    let package = std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo runs the tests");
    let font = PathBuf::from(package).join("tests/fixtures/fonts/SourceCodePro-Regular.ttf");
    let mut fonts = FontManager::new(Some(&font)).expect("the fixture font loads");
    let cursor = Cursor::at(&terminal, since_output, fps);
    render_terminal_to_image(&terminal, &layout(), &mut fonts, cursor.as_ref()).expect("a frame")
}

/// The frame of `look` with no character, at the time of the last output.
fn frame(look: &str) -> RgbImage {
    frame_at(look, ' ', 0.0, FPS)
}

/// The frame with no cursor and `character` in each cell.
fn plain(character: char) -> RgbImage {
    frame_at("\x1b[?25l", character, 0.0, FPS)
}

/// Tells if the pixel at `(x, y)` is in `area`.
fn is_in(area: PixelBox, x: u32, y: u32) -> bool {
    (area.left..area.right).contains(&x) && (area.top..area.bottom).contains(&y)
}

#[test]
fn a_size_sets_the_height_of_an_underline_and_the_width_of_a_bar() {
    // A cell has 23 x 53 pixels.
    let cell = cell();
    for (look, area) in [
        (
            "\x1b[4 q|size=thin",
            PixelBox {
                top: cell.bottom - 4,
                ..cell
            },
        ),
        (
            "\x1b[4 q|size=half",
            PixelBox {
                top: cell.bottom - 27,
                ..cell
            },
        ),
        ("\x1b[4 q|size=full", cell),
        (
            "\x1b[6 q|size=thin",
            PixelBox {
                right: cell.left + 4,
                ..cell
            },
        ),
        (
            "\x1b[6 q|size=half",
            PixelBox {
                right: cell.left + 12,
                ..cell
            },
        ),
        ("\x1b[6 q|size=full", cell),
        // The size of a block is always its cell.
        ("\x1b[2 q|size=thin", cell),
        ("\x1b[2 q|size=half", cell),
    ] {
        let (frame, plain) = (frame(look), plain(' '));
        for (x, y, pixel) in frame.enumerate_pixels() {
            let expected = if is_in(area, x, y) {
                CURSOR
            } else {
                *plain.get_pixel(x, y)
            };
            assert_eq!(*pixel, expected, "{look:?}: the pixel at {x}, {y}");
        }
    }
}

#[test]
fn a_thick_line_shows_its_part_of_the_character_in_the_background_color() {
    // A block shows all of the character in that color.
    let (block, plain) = (frame_at(BLOCK, 'g', 0.0, FPS), plain('g'));
    let cell = cell();
    for (look, area) in [
        (
            "\x1b[4 q|size=half",
            PixelBox {
                top: cell.bottom - 27,
                ..cell
            },
        ),
        ("\x1b[4 q|size=full", cell),
        (
            "\x1b[6 q|size=half",
            PixelBox {
                right: cell.left + 12,
                ..cell
            },
        ),
        ("\x1b[6 q|size=full", cell),
    ] {
        let frame = frame_at(look, 'g', 0.0, FPS);
        for (x, y, pixel) in frame.enumerate_pixels() {
            let source = if is_in(area, x, y) { &block } else { &plain };
            assert_eq!(pixel, source.get_pixel(x, y), "{look:?}: at {x}, {y}");
        }
    }
}

/// How much of the cursor each pixel of `frame` shows, from 0 to 1, for a frame
/// with no character. The answer holds only the pixels that show some of it.
fn painted(frame: &RgbImage) -> Vec<(u32, u32, f64)> {
    let part = |Rgb([red, ..]): Rgb<u8>| {
        let distance = |channel: u8| f64::from(channel) - f64::from(BACKGROUND.0[0]);
        distance(red) / distance(CURSOR.0[0])
    };
    let plain = plain(' ');
    frame
        .enumerate_pixels()
        .filter(|(x, y, pixel)| *pixel != plain.get_pixel(*x, *y))
        .map(|(x, y, pixel)| (x, y, part(*pixel)))
        .collect()
}

/// The smallest box that holds each pixel of `painted`.
fn bounds(painted: &[(u32, u32, f64)]) -> PixelBox {
    let columns = || painted.iter().map(|(x, ..)| *x);
    let rows = || painted.iter().map(|(_, y, _)| *y);
    PixelBox {
        left: columns().min().expect("a painted pixel"),
        top: rows().min().expect("a painted pixel"),
        right: columns().max().expect("a painted pixel") + 1,
        bottom: rows().max().expect("a painted pixel") + 1,
    }
}

/// The number of pixels that the cursor covers.
fn painted_area(painted: &[(u32, u32, f64)]) -> f64 {
    painted.iter().map(|(_, _, part)| part).sum()
}

/// Asserts that `pixel` is a mix of `below` and `above`, with `part` of `above`. A
/// channel can differ by 2, because each step of the draw rounds it.
#[track_caller]
fn assert_mix(pixel: Rgb<u8>, below: Rgb<u8>, above: Rgb<u8>, part: f64) {
    for ((channel, below), above) in pixel.0.into_iter().zip(below.0).zip(above.0) {
        let expected = f64::from(below) * (1.0 - part) + f64::from(above) * part;
        assert!(
            (f64::from(channel) - expected).abs() <= 2.0,
            "{pixel:?} is not {part} of {above} on {below}"
        );
    }
}

#[test]
fn a_rounded_block_fills_its_cell_but_not_the_corners_of_it() {
    let (frame, cell) = (frame("\x1b[2 q|shape=rounded-block"), cell());
    let painted = painted(&frame);

    assert_eq!(bounds(&painted), cell);
    let corners = [
        (cell.left, cell.top),
        (cell.right - 1, cell.top),
        (cell.left, cell.bottom - 1),
        (cell.right - 1, cell.bottom - 1),
    ];
    for (x, y) in corners {
        assert_eq!(*frame.get_pixel(x, y), BACKGROUND, "the corner at {x}, {y}");
    }
    let (middle_x, middle_y) = (cell.left + 11, cell.top + 26);
    for (x, y) in [
        (middle_x, middle_y),
        (cell.left, middle_y),
        (cell.right - 1, middle_y),
        (middle_x, cell.top),
        (middle_x, cell.bottom - 1),
    ] {
        assert_eq!(*frame.get_pixel(x, y), CURSOR, "the edge at {x}, {y}");
    }
    let area = painted_area(&painted);
    assert!(
        (1100.0..1219.0).contains(&area),
        "{area} of the 1219 pixels"
    );
}

#[test]
fn a_circle_is_in_the_middle_of_its_cell_and_as_wide_as_the_cell() {
    let (frame, cell) = (frame("\x1b[2 q|shape=circle"), cell());
    let painted = painted(&frame);

    // The cell is 23 px wide and 53 px high.
    let top = cell.top + 15;
    let expected = PixelBox {
        top,
        bottom: top + 23,
        ..cell
    };
    assert_eq!(bounds(&painted), expected);
    let area = painted_area(&painted);
    let circle = std::f64::consts::PI * 11.5 * 11.5;
    assert!((area - circle).abs() < 5.0, "{area} is not {circle}");
}

#[test]
fn a_custom_shape_replaces_each_shape_of_decscusr_and_ignores_the_size() {
    for custom in ["rounded-block", "circle"] {
        let expected = frame(&format!("\x1b[2 q|shape={custom}"));
        for style in ["\x1b[4 q", "\x1b[6 q"] {
            let look = format!("{style}|shape={custom};size=half");
            assert!(frame(&look) == expected, "{look:?}");
        }
    }
    for style in ["\x1b[2 q", "\x1b[4 q", "\x1b[6 q"] {
        let standard = format!("{style}|shape=standard");
        assert!(frame(&standard) == frame(style), "{standard:?}");
    }
}

#[test]
fn a_custom_shape_shows_its_part_of_the_character_in_the_background_color() {
    let (block, plain) = (frame_at(BLOCK, 'g', 0.0, FPS), plain('g'));
    for look in ["\x1b[2 q|shape=rounded-block", "\x1b[6 q|shape=circle"] {
        let shape: HashMap<(u32, u32), f64> = painted(&frame(look))
            .into_iter()
            .map(|(x, y, part)| ((x, y), part))
            .collect();
        let frame = frame_at(look, 'g', 0.0, FPS);
        for (x, y, pixel) in frame.enumerate_pixels() {
            let part = shape.get(&(x, y)).copied().unwrap_or(0.0);
            assert_mix(*pixel, *plain.get_pixel(x, y), *block.get_pixel(x, y), part);
        }
    }
}

#[test]
fn an_outline_is_a_line_along_the_edge_inside_the_shape() {
    let cell = cell();
    let inner = PixelBox {
        left: cell.left + 4,
        top: cell.top + 4,
        right: cell.right - 4,
        bottom: cell.bottom - 4,
    };
    // The character keeps its color, below the line and in the shape.
    for character in [' ', 'g'] {
        let plain = plain(character);
        for look in ["\x1b[2 q|fill=outline", "\x1b[4 q|fill=outline;size=full"] {
            let frame = frame_at(look, character, 0.0, FPS);
            for (x, y, pixel) in frame.enumerate_pixels() {
                let expected = if is_in(cell, x, y) && !is_in(inner, x, y) {
                    CURSOR
                } else {
                    *plain.get_pixel(x, y)
                };
                assert_eq!(*pixel, expected, "{look:?}: the pixel at {x}, {y}");
            }
        }
    }
}

#[test]
fn an_outline_of_a_round_shape_has_the_edge_of_the_filled_shape() {
    for shape in ["rounded-block", "circle"] {
        let filled = painted(&frame(&format!("\x1b[2 q|shape={shape}")));
        let outline = frame(&format!("\x1b[2 q|shape={shape};fill=outline"));
        let line = painted(&outline);

        assert_eq!(bounds(&line), bounds(&filled), "{shape}");
        let (left, top) = (cell().left, cell().top + 26);
        assert_eq!(*outline.get_pixel(left + 11, top), BACKGROUND, "{shape}");
        assert_eq!(*outline.get_pixel(left + 1, top), CURSOR, "{shape}");
        // Each pixel of the line is a pixel of the shape.
        let shape_pixels: HashMap<(u32, u32), f64> = filled
            .into_iter()
            .map(|(x, y, part)| ((x, y), part))
            .collect();
        for (x, y, part) in line {
            let most = shape_pixels.get(&(x, y)).copied().unwrap_or(0.0);
            assert!(part <= most + 0.01, "{shape}: {part} at {x}, {y}");
        }
    }
}

#[test]
fn an_outline_of_a_thin_line_is_the_line() {
    for style in ["\x1b[4 q", "\x1b[6 q"] {
        let look = format!("{style}|fill=outline");
        assert!(frame(&look) == frame(style), "{look:?}");
    }
}

/// Asserts that `frame` is a mix of `below` and `above`, with `part` of `above`.
#[track_caller]
fn assert_mix_of_frames(frame: &RgbImage, below: &RgbImage, above: &RgbImage, part: f64) {
    for (x, y, pixel) in frame.enumerate_pixels() {
        assert_mix(*pixel, *below.get_pixel(x, y), *above.get_pixel(x, y), part);
    }
}

#[test]
fn an_opacity_mixes_a_thin_line_and_an_outline_with_the_cell() {
    let plain = plain('g');
    for look in ["\x1b[4 q|", "\x1b[6 q|", "\x1b[2 q|fill=outline;"] {
        let full = frame_at(look, 'g', 0.0, FPS);
        for opacity in [0.0, 0.25, 0.5, 1.0] {
            let look = format!("{look}opacity={opacity}");
            let frame = frame_at(&look, 'g', 0.0, FPS);
            assert_mix_of_frames(&frame, &plain, &full, opacity);
        }
    }
}

/// The DECSCUSR sequence that gives a blinking block.
const BLINKING_BLOCK: &str = "\x1b[1 q";

/// Asserts that the cursor of `look`, a blinking block, has the opacity `expected`
/// in the frame `since_output` seconds after the last output, at `fps` frames each
/// second.
#[track_caller]
fn assert_opacity(look: &str, since_output: f64, fps: u32, expected: f64) {
    let frame = frame_at(look, ' ', since_output, fps);
    assert_mix_of_frames(&frame, &plain(' '), &self::frame(BLOCK), expected);
}

#[test]
fn a_smooth_blink_fades_out_and_in_again_in_each_blink() {
    for (time, opacity) in [
        (0.0, 1.0),
        (0.25, 0.5),
        (0.5, 0.0),
        (0.75, 0.5),
        (1.0, 1.0),
        // 1/6 of a blink is 60 degrees of a cosine.
        (2.0 + 1.0 / 6.0, 0.75),
    ] {
        let look = format!("{BLINKING_BLOCK}|blink-style=smooth");
        assert_opacity(&look, time, FPS, opacity);
        // The rate sets the length of the fade too.
        let fast = format!("{BLINKING_BLOCK}|blink-style=smooth;blink-rate=2");
        assert_opacity(&fast, time / 2.0, FPS, opacity);
        // The opacity of the cursor is the most that the fade gives.
        let light = format!("{BLINKING_BLOCK}|blink-style=smooth;opacity=0.5");
        assert_opacity(&light, time, FPS, opacity / 2.0);
    }
}

#[test]
fn a_hard_blink_is_on_and_then_off() {
    for (time, opacity) in [(0.0, 1.0), (0.49, 1.0), (0.5, 0.0), (0.99, 0.0), (1.0, 1.0)] {
        let look = format!("{BLINKING_BLOCK}|blink-style=hard");
        assert_opacity(&look, time, FPS, opacity);
    }
}

#[test]
fn a_smooth_blink_needs_a_cursor_that_blinks_and_two_frames_for_each_blink() {
    let steady = format!("{BLOCK}|blink-style=smooth");
    let fast = format!("{BLINKING_BLOCK}|blink-style=smooth;blink-rate=4");
    for (look, fps) in [(&steady, FPS), (&fast, 7)] {
        for time in [0.0, 0.125, 0.5] {
            assert_opacity(look, time, fps, 1.0);
        }
    }
    assert_opacity(&fast, 0.125, 8, 0.0);
}

/// The pixels `distance` pixels outside each side of the cell of the cursor, at
/// the middle of that side: left, right, above, and below.
fn beside(frame: &RgbImage, distance: u32) -> [Rgb<u8>; 4] {
    let cell = cell();
    let (middle_x, middle_y) = (cell.left + 11, cell.top + 26);
    [
        (cell.left - distance, middle_y),
        (cell.right - 1 + distance, middle_y),
        (middle_x, cell.top - distance),
        (middle_x, cell.bottom - 1 + distance),
    ]
    .map(|(x, y)| *frame.get_pixel(x, y))
}

#[test]
fn a_glow_puts_the_color_of_the_cursor_around_it() {
    let glow = frame("\x1b[2 q|effect=glow");
    let mut last = f64::from(CURSOR.0[0]);
    for distance in [1, 4, 8, 11] {
        let sides = beside(&glow, distance);
        assert!(
            sides.iter().all(|side| *side == sides[0]),
            "at {distance} px: {sides:?}"
        );
        let red = f64::from(sides[0].0[0]);
        assert!(red < last, "{red} at {distance} px is not below {last}");
        // The glow is a mix of the background and the cursor.
        let part = (red - 60.0) / 190.0;
        assert_mix(sides[0], BACKGROUND, CURSOR, part);
        last = red;
    }
    assert!(last > 60.0, "no glow at 11 px");
    assert_eq!(beside(&glow, 13), [BACKGROUND; 4]);
}

#[test]
fn a_shadow_is_black_and_to_the_right_of_the_cursor_and_below_it() {
    let shadow = frame("\x1b[2 q|effect=shadow");
    for distance in [1, 4, 7] {
        let [left, right, above, below] = beside(&shadow, distance);
        assert_eq!([left, above], [BACKGROUND; 2], "at {distance} px");
        assert_eq!(right, below, "at {distance} px");
        let part = 1.0 - f64::from(right.0[0]) / 60.0;
        assert!(part > 0.0, "no shadow at {distance} px");
        assert_mix(right, BACKGROUND, Rgb([0, 0, 0]), part);
    }
    assert_eq!(beside(&shadow, 9), [BACKGROUND; 4]);
}

#[test]
fn an_effect_also_shows_inside_an_outline() {
    let look = |effect| frame(&format!("\x1b[2 q|fill=outline;effect={effect}"));
    let cell = cell();
    let middle_y = cell.top + 26;
    // The pixels `distance` pixels inside the left line and the right line.
    let inside = |frame: &RgbImage, distance: u32| {
        [cell.left + 3 + distance, cell.right - 4 - distance].map(|x| *frame.get_pixel(x, middle_y))
    };

    // A line has the same glow at its two sides.
    let glow = look("glow");
    for distance in [1, 4, 7] {
        let [left, right, ..] = beside(&glow, distance);
        assert_ne!(left, BACKGROUND, "at {distance} px");
        assert_eq!(inside(&glow, distance), [left, right], "at {distance} px");
    }

    // The shadow of each line is to the right of the line.
    let shadow = look("shadow");
    let [_, right_of_line, ..] = beside(&shadow, 1);
    assert_ne!(right_of_line, BACKGROUND);
    assert_eq!(inside(&shadow, 1), [right_of_line, BACKGROUND]);
}

#[test]
fn an_effect_changes_no_pixel_of_the_cursor_and_no_character_of_another_cell() {
    let plain = plain('g');
    for look in [
        "\x1b[2 q|",
        "\x1b[2 q|shape=circle;",
        "\x1b[6 q|",
        "\x1b[2 q|fill=outline;",
    ] {
        let none = frame_at(look, 'g', 0.0, FPS);
        let ink: Vec<(u32, u32)> = painted(&frame(look))
            .into_iter()
            .filter(|(.., part)| *part == 1.0)
            .map(|(x, y, _)| (x, y))
            .collect();
        assert!(!ink.is_empty(), "{look:?}");
        for effect in ["glow", "shadow"] {
            let look = format!("{look}effect={effect}");
            let frame = frame_at(&look, 'g', 0.0, FPS);
            assert!(frame != none, "{look:?} shows no effect");
            for (x, y) in &ink {
                assert_eq!(frame.get_pixel(*x, *y), none.get_pixel(*x, *y), "{look:?}");
            }
            let text = plain
                .enumerate_pixels()
                .filter(|(.., pixel)| **pixel == TEXT);
            for (x, y, _) in text.filter(|(x, y, _)| !is_in(cell(), *x, *y)) {
                assert_eq!(*frame.get_pixel(x, y), TEXT, "{look:?}: at {x}, {y}");
            }
        }
    }
}

#[test]
fn an_effect_has_the_opacity_of_the_cursor() {
    let plain = plain(' ');
    for effect in ["glow", "shadow"] {
        for fill in ["filled", "outline"] {
            let look = format!("{BLINKING_BLOCK}|fill={fill};effect={effect}");
            let full = frame(&look);
            let half = frame(&format!("{look};opacity=0.5"));
            assert_mix_of_frames(&half, &plain, &full, 0.5);
            let off = frame_at(&look, ' ', 0.5, FPS);
            assert!(off == plain, "{look:?} shows while the blink is off");
        }
    }
}

#[test]
fn an_effect_at_the_edge_of_the_frame_shows_only_its_part_in_the_frame() {
    // The frame ends in the cell of the cursor, or directly after it.
    let cell = cell();
    for size in [
        (cell.left + 3, cell.top + 3),
        (cell.right + 2, cell.bottom + 2),
    ] {
        let mut terminal = TerminalState::new(
            usize::from(COLUMNS),
            usize::from(ROWS),
            TerminalTheme::dracula(),
        );
        terminal
            .process_output("\x1b[2;3H\x1b]7990;effect=glow\x07")
            .expect("a feed");
        let no_band = Bands {
            above: 0.0,
            below: 0.0,
        };
        let layout = FrameLayout::new(COLUMNS, ROWS, no_band, Some(size));
        let cursor = Cursor::at(&terminal, 0.0, FPS).expect("a cursor");
        let mut image = RgbImage::new(size.0, size.1);
        cursor.draw_below_text(&mut image, &layout);
        let lit = image.pixels().filter(|pixel| **pixel != Rgb([0, 0, 0]));
        assert!(lit.count() > 0, "{size:?}");
    }
}

/// Each shape of the cursor, in the form that [`frame_at`] takes.
const SHAPES: [&str; 9] = [
    "\x1b[2 q|",
    "\x1b[4 q|size=thin;",
    "\x1b[4 q|size=half;",
    "\x1b[4 q|size=full;",
    "\x1b[6 q|size=thin;",
    "\x1b[6 q|size=half;",
    "\x1b[6 q|size=full;",
    "\x1b[2 q|shape=rounded-block;",
    "\x1b[2 q|shape=circle;",
];

#[test]
fn a_pulse_changes_the_size_around_the_middle_of_the_cell() {
    let cell = cell();
    for shape in SHAPES {
        let look = format!("{shape}animation=pulse");
        let at = |time| frame_at(&look, ' ', time, FPS);
        let still = frame(shape);
        assert!(at(0.0) == still && at(1.0) == still, "{look:?}: the start");
        assert!(at(0.25) == at(0.75), "{look:?}: the two halves");

        let areas = [0.0, 0.25, 0.5].map(|time| painted_area(&painted(&at(time))));
        assert!(
            areas[0] > areas[1] && areas[1] > areas[2],
            "{look:?}: {areas:?}"
        );
        // Each side is 0.6 of its full length at the smallest size.
        let part = areas[2] / areas[0];
        assert!((part - 0.36).abs() < 0.03, "{look:?}: {part} of the area");
    }
    // A block of 13.8 x 31.8 px, and each side of it is as far from the cell.
    let block = bounds(&painted(&frame_at(
        "\x1b[2 q|animation=pulse",
        ' ',
        0.5,
        FPS,
    )));
    let expected = PixelBox {
        left: cell.left + 4,
        top: cell.top + 10,
        right: cell.right - 4,
        bottom: cell.bottom - 10,
    };
    assert_eq!(block, expected);
}

#[test]
fn a_bounce_moves_a_smaller_cursor_from_the_bottom_of_the_cell_to_its_top() {
    let cell = cell();
    for shape in SHAPES {
        let look = format!("{shape}animation=bounce");
        let at = |time| painted(&frame_at(&look, ' ', time, FPS));
        let full = painted_area(&painted(&frame(shape)));
        for time in [0.0, 0.1, 0.25, 0.5, 0.9] {
            // Each side is 0.75 of its full length.
            let part = painted_area(&at(time)) / full;
            assert!((part - 0.5625).abs() < 0.04, "{look:?} at {time} s: {part}");
        }
        assert_eq!(bounds(&at(0.0)).bottom, cell.bottom, "{look:?}");
        assert_eq!(bounds(&at(0.5)).top, cell.top, "{look:?}");
        assert_eq!(at(1.0), at(0.0), "{look:?}");
        let rows = [0.0, 0.1, 0.25, 0.5].map(|time| {
            let rows = at(time);
            rows.iter()
                .map(|(_, y, part)| f64::from(*y) * part)
                .sum::<f64>()
                / painted_area(&rows)
        });
        assert!(
            rows.windows(2).all(|pair| pair[0] > pair[1]),
            "{look:?} does not rise: {rows:?}"
        );
    }
}

#[test]
fn no_shape_leaves_its_cell_at_any_time_of_an_animation() {
    let cell = cell();
    for shape in SHAPES {
        for fill in ["filled", "outline"] {
            for animation in ["none", "pulse", "bounce"] {
                let look = format!("{shape}fill={fill};animation={animation}");
                for time in [0.0, 0.17, 0.5, 0.83] {
                    let painted = painted(&frame_at(&look, ' ', time, FPS));
                    assert!(!painted.is_empty(), "{look:?} at {time} s: no cursor");
                    for (x, y, _) in painted {
                        assert!(is_in(cell, x, y), "{look:?} at {time} s: {x}, {y}");
                    }
                }
            }
        }
    }
}

/// The sequence that takes its own color away from the cursor. The cursor then has
/// the text color of its cell.
const DEFAULT_COLOR: &str = "\x1b]112\x07";

/// Each shape of [`SHAPES`] that fills a part of its cell, and thus is not a thin
/// line.
fn filled_shapes() -> impl Iterator<Item = &'static str> {
    SHAPES
        .into_iter()
        .filter(|shape| !shape.contains("size=thin"))
}

/// The pixels of a filled cursor, by what they show of a cell with a 'g'.
struct Parts {
    /// The pixels that the ink covers fully, at a full part of the glyph.
    glyph: Vec<(u32, u32)>,
    /// The pixels that the ink covers fully, outside the glyph.
    ground: Vec<(u32, u32)>,
    /// The pixels that the ink does not touch.
    outside: Vec<(u32, u32)>,
}

fn parts(shape: &str) -> Parts {
    let ink: HashMap<(u32, u32), f64> = painted(&frame(shape))
        .into_iter()
        .map(|(x, y, part)| ((x, y), part))
        .collect();
    let plain = plain('g');
    let covered = |color: Rgb<u8>| -> Vec<(u32, u32)> {
        let pixels: Vec<(u32, u32)> = plain
            .enumerate_pixels()
            .filter(|(x, y, pixel)| **pixel == color && ink.get(&(*x, *y)) == Some(&1.0))
            .map(|(x, y, _)| (x, y))
            .collect();
        assert!(!pixels.is_empty(), "{shape:?}: no pixel of {color:?}");
        pixels
    };
    Parts {
        glyph: covered(TEXT),
        ground: covered(BACKGROUND),
        outside: plain
            .enumerate_pixels()
            .map(|(x, y, _)| (x, y))
            .filter(|place| !ink.contains_key(place))
            .collect(),
    }
}

/// The Manhattan distance of two colors.
fn distance(first: Rgb<u8>, second: Rgb<u8>) -> u32 {
    first
        .0
        .into_iter()
        .zip(second.0)
        .map(|(first, second)| u32::from(first.abs_diff(second)))
        .sum()
}

#[test]
fn a_character_is_readable_below_a_cursor_with_the_text_color() {
    // Half of the normal contrast, less the rounding of the draw.
    let least = distance(TEXT, BACKGROUND) / 2 - 6;
    for shape in filled_shapes() {
        let parts = parts(shape);
        for opacity in [0.1, 0.25, 0.4, 0.5, 0.6, 0.75, 0.9] {
            let look = format!("{DEFAULT_COLOR}{shape}opacity={opacity}");
            let frame = frame_at(&look, 'g', 0.0, FPS);
            for (x, y) in &parts.ground {
                assert_mix(*frame.get_pixel(*x, *y), BACKGROUND, TEXT, opacity);
            }
            let (x, y) = parts.glyph[0];
            let glyph = *frame.get_pixel(x, y);
            for (x, y) in &parts.glyph {
                assert_eq!(*frame.get_pixel(*x, *y), glyph, "{look:?}: at {x}, {y}");
            }
            let (x, y) = parts.ground[0];
            let contrast = distance(glyph, *frame.get_pixel(x, y));
            assert!(contrast >= least, "{look:?}: a contrast of {contrast}");
        }
    }
}

#[test]
fn a_character_has_its_text_color_below_a_light_cursor_of_a_different_color() {
    let plain = plain('g');
    for shape in filled_shapes() {
        let parts = parts(shape);
        for (opacity, glyph) in [
            (0.0, TEXT),
            (0.25, TEXT),
            (0.5, TEXT),
            (0.74, TEXT),
            (0.75, BACKGROUND),
            (0.9, BACKGROUND),
            (1.0, BACKGROUND),
        ] {
            let look = format!("{shape}opacity={opacity}");
            let frame = frame_at(&look, 'g', 0.0, FPS);
            for (x, y) in &parts.glyph {
                assert_eq!(*frame.get_pixel(*x, *y), glyph, "{look:?}: at {x}, {y}");
            }
            for (x, y) in &parts.ground {
                assert_mix(*frame.get_pixel(*x, *y), BACKGROUND, CURSOR, opacity);
            }
            for (x, y) in &parts.outside {
                let expected = plain.get_pixel(*x, *y);
                assert_eq!(frame.get_pixel(*x, *y), expected, "{look:?}: at {x}, {y}");
            }
        }
    }
}

#[test]
fn a_black_character_on_black_stays_below_the_cursor() {
    // A black 'g' on black in the cell of the cursor. The terminal draws a character
    // of each other background color in black or in white.
    let hidden = "\x1b[38;2;0;0;0;48;2;0;0;0mg\x1b[2;3H";
    // A full block reaches out of its cell, thus the blocks around the cursor put
    // pixels into the cell of the cursor.
    let neighbor = '\u{2588}';
    let off = format!("{hidden}\x1b[?25l");
    let (blocks, blanks) = (
        frame_at(&off, neighbor, 0.0, FPS),
        frame_at(&off, ' ', 0.0, FPS),
    );
    let reached: Vec<(u32, u32)> = blocks
        .enumerate_pixels()
        .filter(|(x, y, pixel)| is_in(cell(), *x, *y) && *pixel != blanks.get_pixel(*x, *y))
        .map(|(x, y, _)| (x, y))
        .collect();
    assert!(!reached.is_empty(), "no block reaches into the cell");
    for (x, y, pixel) in blanks.enumerate_pixels() {
        if is_in(cell(), x, y) {
            assert_eq!(*pixel, Rgb([0, 0, 0]), "the 'g' shows at {x}, {y}");
        }
    }
    for opacity in [0.5, 1.0] {
        let look = format!("{hidden}{BLOCK}|opacity={opacity}");
        let frame = frame_at(&look, neighbor, 0.0, FPS);
        let expected = frame_at(&look, ' ', 0.0, FPS);
        for (x, y) in &reached {
            assert_eq!(
                frame.get_pixel(*x, *y),
                expected.get_pixel(*x, *y),
                "{look:?}: at {x}, {y}"
            );
        }
    }
}

#[test]
fn a_smooth_blink_changes_the_color_of_the_character_one_time_in_each_fade() {
    let (x, y) = parts(SHAPES[0]).glyph[0];
    for color in ["", DEFAULT_COLOR] {
        let look = format!("{color}{BLINKING_BLOCK}|blink-style=smooth");
        // From the start of a blink to its middle, in steps of 0.05 s.
        let colors: Vec<Rgb<u8>> = (0..=10)
            .map(|step| {
                let time = f64::from(step) / 20.0;
                *frame_at(&look, 'g', time, FPS).get_pixel(x, y)
            })
            .collect();
        assert_eq!(colors.first(), Some(&BACKGROUND), "{look:?}: {colors:?}");
        assert_eq!(colors.last(), Some(&TEXT), "{look:?}: {colors:?}");
        assert!(
            colors
                .iter()
                .all(|color| [BACKGROUND, TEXT].contains(color)),
            "{look:?}: {colors:?}"
        );
        let changes = colors.windows(2).filter(|pair| pair[0] != pair[1]).count();
        assert_eq!(changes, 1, "{look:?}: {colors:?}");
    }
}

#[test]
fn an_underline_has_the_color_of_its_character_below_a_filled_cursor() {
    // An underlined 'g' in the cell of the cursor.
    let underlined = "\x1b[4mg\x1b[2;3H";
    let line = layout().underline(CELL.0, CELL.1);
    let mut covered = 0;
    for shape in filled_shapes() {
        let parts = parts(shape);
        let (x, y) = parts.glyph[0];
        for color in ["", DEFAULT_COLOR] {
            for opacity in [0.25, 0.45, 0.6, 0.75, 1.0] {
                let look = format!("{underlined}{color}{shape}opacity={opacity}");
                let frame = frame_at(&look, 'g', 0.0, FPS);
                let glyph = *frame.get_pixel(x, y);
                for (x, y) in parts.glyph.iter().chain(&parts.ground) {
                    if is_in(line, *x, *y) {
                        covered += 1;
                        assert_eq!(*frame.get_pixel(*x, *y), glyph, "{look:?}: at {x}, {y}");
                    }
                }
                for (x, y) in &parts.outside {
                    if is_in(line, *x, *y) {
                        assert_eq!(*frame.get_pixel(*x, *y), TEXT, "{look:?}: at {x}, {y}");
                    }
                }
            }
        }
    }
    assert!(covered > 0, "no cursor covers the underline");
}

//! Tests of the cursor of a frame.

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

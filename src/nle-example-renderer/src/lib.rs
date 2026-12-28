//! An example renderer. It draws a bar with a caption at the bottom of each
//! frame. A renderer draws on the frame of an exported video, over the terminal.
//!
//! The grid of the context moves with a zoom, and the size of the frame does not.
//! The bar must not move, thus it takes its size and its place from the frame only.

use nle_plugin_guest::{
    Frame, OptionEntry, OptionValue, Rect, RenderContext, Renderer, Rgba, TerminalState, TextStyle,
};

/// The height of the bar, as a part of the height of the frame.
const BAR_PART: f64 = 1.0 / 20.0;

/// The limits of the height of the bar, in pixels. The largest height is 1.5 cells
/// of a terminal with no zoom and no scale. A text size must be above 0, thus the
/// bar has at least one row.
const BAR_HEIGHTS: (f64, f64) = (1.0, 80.0);

/// The size of the caption, as a part of the height of the bar.
const TEXT_PART: f64 = 0.6;

struct CaptionBar;

impl Renderer for CaptionBar {
    fn render(
        _state: TerminalState,
        frame: &Frame,
        _context: RenderContext,
        options: Vec<OptionEntry>,
    ) -> Result<(), String> {
        let (text, opacity) = settings(&options)?;
        let bar = Bar::new(frame.width(), frame.height());
        frame.fill_rect(
            bar.area,
            Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: alpha(opacity),
            },
        );
        let style = TextStyle {
            size: bar.text_size,
            color: Rgba {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
            bold: true,
        };
        let (x, y) = bar.text;
        frame.draw_text(x, y, text, style)
    }
}

nle_plugin_guest::export_renderer!(CaptionBar);

/// The options `text` and `opacity`.
fn settings(options: &[OptionEntry]) -> Result<(&str, f64), String> {
    let value = |key| {
        let option = options.iter().find(|option| option.key == key);
        option.map(|option| &option.value)
    };
    match (value("text"), value("opacity")) {
        (Some(OptionValue::Text(text)), Some(OptionValue::Number(opacity))) => Ok((text, *opacity)),
        _ => Err("the options `text` and `opacity` are not a text and a number".to_owned()),
    }
}

/// Where the bar and its caption go in a frame.
#[derive(Debug, PartialEq)]
struct Bar {
    area: Rect,
    /// The top-left corner of the caption.
    text: (i32, i32),
    /// The size of the caption, in pixels.
    text_size: f64,
}

impl Bar {
    /// A bar of the full width at the bottom of a frame of `width` and `height`
    /// pixels. The caption is in the middle of the height of the bar. The space to
    /// its left is the height of the bar.
    fn new(width: u32, height: u32) -> Self {
        let (lowest, highest) = BAR_HEIGHTS;
        let height = f64::from(height);
        let bar_height = (height * BAR_PART).round().clamp(lowest, highest);
        let top = height - bar_height;
        let text_size = bar_height * TEXT_PART;
        Self {
            area: Rect {
                x: 0,
                y: pixel(top),
                width,
                height: pixel(bar_height).unsigned_abs(),
            },
            text: (
                pixel(bar_height),
                pixel(top + (bar_height - text_size) / 2.0),
            ),
            text_size,
        }
    }
}

/// The alpha of a color with `opacity` from 0 to 1.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the manifest keeps the opacity from 0 to 1, and the float cast saturates"
)]
fn alpha(opacity: f64) -> u8 {
    (opacity * f64::from(u8::MAX)).round() as u8
}

/// Rounds a place to a whole pixel.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the float cast saturates, and a place that is too far is outside the frame"
)]
fn pixel(place: f64) -> i32 {
    place.round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A terminal of 80 columns and 24 rows gives the first frame.
    #[test]
    fn the_bar_ends_at_the_bottom_of_the_frame() {
        for (width, height, bar_height, text, text_size) in [
            (2160, 1592, 80, (80, 1528), 48.0),
            (1920, 1080, 54, (54, 1037), 32.4),
            (1000, 4000, 80, (80, 3936), 48.0),
        ] {
            let bar = Bar::new(width, height);
            let area = Rect {
                x: 0,
                y: i32::try_from(height - bar_height).expect("a small frame"),
                width,
                height: bar_height,
            };
            assert_eq!((bar.area, bar.text), (area, text), "{width} x {height}");
            assert!((bar.text_size - text_size).abs() < 1e-9, "{bar:?}");
        }
    }

    /// The host refuses a text with the size 0.
    #[test]
    fn the_bar_of_the_smallest_frame_has_one_row_and_a_text_size_above_0() {
        let bar = Bar::new(1, 1);
        assert_eq!((bar.area.y, bar.area.height), (0, 1));
        assert!(bar.text_size > 0.0, "{bar:?}");
    }

    #[test]
    fn the_opacity_gives_the_alpha_of_the_bar() {
        assert_eq!([0.0, 0.6, 1.0].map(alpha), [0, 153, 255]);
    }

    #[test]
    fn an_option_of_a_different_type_is_an_error() {
        let option = |key: &str, value| OptionEntry {
            key: key.to_owned(),
            value,
        };
        let text = option("text", OptionValue::Text("日本語".to_owned()));
        let opacity = option("opacity", OptionValue::Number(0.5));
        let options = [text.clone(), opacity.clone()];
        assert_eq!(settings(&options), Ok(("日本語", 0.5)));
        for options in [vec![], vec![text], vec![opacity]] {
            assert!(settings(&options).is_err(), "{options:?}");
        }
    }
}

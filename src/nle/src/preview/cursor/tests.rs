use termstate::{TerminalState, TerminalTheme};
use termvideo::cursor::Cursor;

use super::*;

/// The colors of the cell of the cursor, and the color of the cursor, as CSS.
const TEXT: &str = "#0af0c8";
const BACKGROUND: &str = "#3c5028";
const CURSOR: &str = "#fa1464";

/// The style of the cell of the cursor.
const STYLE: Style = Style {
    foreground: (0x0a, 0xf0, 0xc8),
    background: (0x3c, 0x50, 0x28),
    bold: true,
    italic: false,
    underline: false,
};

/// The DECSCUSR sequences that give a steady block, underline, and bar.
const BLOCK: &str = "\x1b[2 q";
const UNDERLINE: &str = "\x1b[4 q";
const BAR: &str = "\x1b[6 q";

/// The thickness of a thin line in CSS.
const LINE: &str = "max(1px, 0.0833em)";

/// The mark of the cursor on a cell with `character`, `since_output` seconds after the
/// output `look` that sets it. `look` has a DECSCUSR sequence, and then the fields of
/// the private sequence after a `|`.
fn mark_at(look: &str, character: char, since_output: f64) -> Mark {
    let (shape, fields) = look.split_once('|').unwrap_or((look, ""));
    let mut terminal = TerminalState::new(4, 2, TerminalTheme::dracula());
    let output = format!(
        "\x1b[38;2;10;240;200m\x1b[48;2;60;80;40m{character}\r\x1b]12;{CURSOR}\x07{shape}\
         \x1b]7990;{fields}\x07"
    );
    terminal.process_output(&output).expect("a feed");
    let cursor = Cursor::at(&terminal, since_output, 30).expect("the frame shows a cursor");
    Mark::new(&cursor, STYLE, character, 0)
}

/// The CSS of the shape of the cursor of `look` on a blank cell, at the time of the
/// output.
fn shape(look: &str) -> String {
    mark_at(look, ' ', 0.0).shape
}

/// The CSS of a shape that has the distances `inset` from the sides of its cell, and
/// then `rest`.
fn css(inset: &str, rest: &str) -> String {
    format!("inset:{inset};{rest}")
}

#[test]
fn each_standard_shape_has_its_place_in_the_cell() {
    let rest = format!("border-radius:0;background-color:{CURSOR};opacity:1");
    for (look, inset) in [
        (BLOCK.to_string(), "0% 0% 0% 0%".to_string()),
        (
            UNDERLINE.to_string(),
            format!("calc(100% + -1 * {LINE}) 0% 0% 0%"),
        ),
        (
            BAR.to_string(),
            format!("0% calc(100% + -1 * {LINE}) 0% 0%"),
        ),
        (format!("{UNDERLINE}|size=half"), "50% 0% 0% 0%".to_string()),
        (format!("{BAR}|size=half"), "0% 50% 0% 0%".to_string()),
        (format!("{UNDERLINE}|size=full"), "0% 0% 0% 0%".to_string()),
        (format!("{BAR}|size=full"), "0% 0% 0% 0%".to_string()),
        // The size of a block is always its cell.
        (format!("{BLOCK}|size=half"), "0% 0% 0% 0%".to_string()),
    ] {
        assert_eq!(shape(&look), css(&inset, &rest), "{look:?}");
    }
}

#[test]
fn a_custom_shape_replaces_the_standard_shape() {
    let color = format!("background-color:{CURSOR};opacity:1");
    for style in [BLOCK, UNDERLINE, BAR] {
        assert_eq!(
            shape(&format!("{style}|shape=rounded-block")),
            css("0% 0% 0% 0%", &format!("border-radius:0.125em;{color}")),
            "{style:?}"
        );
        // A circle is as wide as the cell, and it is in the middle of the cell. The web
        // view makes a radius that is too large half of the width.
        assert_eq!(
            shape(&format!("{style}|shape=circle")),
            css(
                "calc(50% + -0.5ch) 0% calc(50% + -0.5ch) 0%",
                &format!("border-radius:1ch;{color}")
            ),
            "{style:?}"
        );
    }
}

#[test]
fn an_outline_is_a_line_along_the_edge_of_the_shape() {
    let line = format!("border:{LINE} solid {CURSOR};opacity:1");
    for character in [' ', 'g'] {
        let mark = mark_at(&format!("{BLOCK}|fill=outline"), character, 0.0);
        assert_eq!(
            mark.shape,
            css("0% 0% 0% 0%", &format!("border-radius:0;{line}"))
        );
        assert_eq!(
            mark.text, "",
            "the character keeps its color below the line"
        );
    }
    // A thin line has no room for an outline.
    assert_eq!(
        shape(&format!("{BAR}|fill=outline")),
        shape(BAR),
        "a thin line"
    );
}

#[test]
fn a_thin_line_goes_over_the_character() {
    let mark = mark_at(BAR, 'g', 0.0);
    assert_eq!(mark, mark_at(BAR, ' ', 0.0));
    assert_eq!(mark.text, "");
}

#[test]
fn a_filled_shape_shows_its_part_of_the_character_in_the_background_color() {
    for (look, clip) in [
        (BLOCK, "inset(0% 0% 0% 0% round 0)"),
        ("\x1b[4 q|size=half", "inset(50% 0% 0% 0% round 0)"),
        (
            "\x1b[2 q|shape=circle",
            "inset(calc(50% + -0.5ch) 0% calc(50% + -0.5ch) 0% round 1ch)",
        ),
    ] {
        let mark = mark_at(look, 'g', 0.0);
        assert_eq!(mark.text, "g", "{look:?}");
        assert_eq!(
            mark.shape,
            format!(
                "color:{BACKGROUND};background-color:{CURSOR};font-weight:bold;clip-path:{clip}"
            ),
            "{look:?}"
        );
    }
}

#[test]
fn an_opacity_mixes_the_color_of_the_cursor_with_the_cell() {
    assert_eq!(
        shape(&format!("{BLOCK}|opacity=0.25")),
        css(
            "0% 0% 0% 0%",
            &format!("border-radius:0;background-color:{CURSOR};opacity:0.25")
        )
    );
    // On a character, the opacity is in the two colors: a quarter of the way from
    // 3c5028 to fa1464. The character keeps its text color, which has more contrast.
    let mark = mark_at(&format!("{BLOCK}|opacity=0.25"), 'g', 0.0);
    assert_eq!(
        mark.shape,
        format!(
            "color:{TEXT};background-color:#6c4137;font-weight:bold;\
             clip-path:inset(0% 0% 0% 0% round 0)"
        )
    );
}

/// The CSS of the shape on a blank cell, `since_output` seconds after the output, without
/// its color.
fn moved(look: &str, since_output: f64) -> String {
    let css = mark_at(look, ' ', since_output).shape;
    let (place, _) = css
        .split_once(";background-color")
        .expect("the shape has a color");
    place.to_string()
}

#[test]
fn a_pulse_changes_the_size_around_the_middle_of_the_cell() {
    for (look, time, place) in [
        (BLOCK, 0.0, "inset:0% 0% 0% 0%;border-radius:0".to_string()),
        (BLOCK, 0.25, "inset:10% 10% 10% 10%;border-radius:0".into()),
        (BLOCK, 0.5, "inset:20% 20% 20% 20%;border-radius:0".into()),
        (BLOCK, 1.0, "inset:0% 0% 0% 0%;border-radius:0".into()),
        (
            UNDERLINE,
            0.5,
            format!("inset:calc(80% + -0.6 * {LINE}) 20% 20% 20%;border-radius:0"),
        ),
    ] {
        let look = format!("{look}|animation=pulse");
        assert_eq!(moved(&look, time), place, "{look:?} at {time} s");
    }
    assert_eq!(
        moved("\x1b[2 q|animation=pulse;shape=rounded-block", 0.5),
        "inset:20% 20% 20% 20%;border-radius:0.075em"
    );
    assert_eq!(
        moved("\x1b[2 q|animation=pulse;shape=circle", 0.5),
        "inset:calc(50% + -0.3ch) 20% calc(50% + -0.3ch) 20%;border-radius:1ch"
    );
}

#[test]
fn a_bounce_moves_a_smaller_shape_from_the_bottom_of_the_cell_to_its_top() {
    for (look, time, inset) in [
        (BLOCK, 0.0, "25% 12.5% 0% 12.5%".to_string()),
        // The sine of 30 degrees is a half.
        (BLOCK, 1.0 / 6.0, "12.5% 12.5% 12.5% 12.5%".into()),
        (BLOCK, 0.5, "0% 12.5% 25% 12.5%".into()),
        (
            UNDERLINE,
            0.0,
            format!("calc(100% + -0.75 * {LINE}) 12.5% 0% 12.5%"),
        ),
        (
            UNDERLINE,
            0.5,
            format!("0% 12.5% calc(100% + -0.75 * {LINE}) 12.5%"),
        ),
    ] {
        let look = format!("{look}|animation=bounce");
        let place = format!("inset:{inset};border-radius:0");
        assert_eq!(moved(&look, time), place, "{look:?} at {time} s");
    }
}

#[test]
fn an_effect_is_a_shadow_around_the_shape() {
    let place = "inset:0% 0% 0% 0%;border-radius:0";
    let line = format!("border:{LINE} solid transparent");
    // The light of CSS starts 0.05em from the edge, and its opacity is 0.8 there. It
    // looks like the light of the video, which has the opacity 0.6 at the edge.
    let glow = format!("0 0 0.15em 0.05em {CURSOR}");
    let shadow = "0.0833em 0.0833em 0.1333em #000000";
    for (fields, css) in [
        (
            "effect=glow",
            format!("{place};box-shadow:{glow};opacity:0.8"),
        ),
        (
            "effect=shadow",
            format!("{place};box-shadow:{shadow};opacity:0.6"),
        ),
        // An outline is empty, thus its effect is also on its inner side.
        (
            "effect=glow;fill=outline",
            format!("{place};{line};box-shadow:{glow}, inset {glow};opacity:0.8"),
        ),
        // The effect has the opacity of the cursor.
        (
            "effect=shadow;opacity=0.5",
            format!("{place};box-shadow:{shadow};opacity:0.3"),
        ),
        // It moves with the shape.
        (
            "effect=shadow;animation=pulse",
            format!("{place};box-shadow:{shadow};opacity:0.6"),
        ),
    ] {
        for character in [' ', 'g'] {
            let mark = mark_at(&format!("{BLOCK}|{fields}"), character, 0.0);
            assert_eq!(mark.effect.as_deref(), Some(css.as_str()), "{fields:?}");
        }
    }
    let moved = mark_at(&format!("{BLOCK}|effect=glow;animation=pulse"), 'g', 0.5);
    let effect = moved.effect.expect("an effect");
    assert!(effect.starts_with("inset:20% 20% 20% 20%;"), "{effect}");
    assert_eq!(mark_at(BLOCK, 'g', 0.0).effect, None);
}

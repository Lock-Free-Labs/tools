//! Tests of the cursor that the player shows.

use std::collections::BTreeSet;

use serde_json::{json, Value};
use termstate::cursor_settings::{Values, RULES};
use termstate::{CursorShape, TerminalState, TerminalTheme};
use termvideo::{cursor_design, Event, EventType};

use super::{css_rule, page, recording, run_node};
use crate::Recording;

/// A recording of 80 by 24 with one output event for each of `outputs`: the
/// first at 0 s, and each next one a second later.
fn recording_with_outputs(outputs: &[&str]) -> Recording {
    let mut recording = recording(Vec::new());
    recording.events = outputs
        .iter()
        .zip(0_u32..)
        .map(|(data, second)| Event {
            time: f64::from(second),
            event_type: EventType::Output,
            data: (*data).to_string(),
        })
        .collect();
    recording.duration = outputs.len() as f64;
    recording
}

/// The sequences that give each part of the cursor a value that is not the default.
const CHANGED: &str =
    "\x1b[?25l\x1b[3 q\x1b]12;#010203\x07\x1b]7990;shape=circle;size=half;fill=outline;\
     opacity=0.25;effect=shadow;blink-rate=3;blink-style=smooth;animation=bounce\x07";

/// Defines `look()`. It parses each write that waits in the terminal of the player,
/// and then it gives the cursor that the style sheet reads: each attribute
/// `data-cursor-…` and each property `--cursor-…` of the terminal, the color, and the
/// visibility.
const LOOK: &str = r"const look = () => {
    player.terminal.parseQueue();
    const { attributes, style } = document.getElementById('terminal');
    const found = {
        color: player.cursor?.color ?? null,
        visible: String(!player.terminal._core.coreService.isCursorHidden),
    };
    for (const [name, value] of Object.entries({ ...attributes, ...style })) {
        const [, setting] = /^(?:data|-)-cursor-(.*)$/.exec(name) || [];
        if (setting) { found[setting] = String(value); }
    }
    return JSON.stringify(found);
};";

/// The answer of `look()` for the cursor of `terminal`.
fn look_json(terminal: &TerminalState) -> Value {
    let look = terminal.cursor_look();
    let settings = look.settings;
    json!({
        "visible": terminal.is_cursor_visible().to_string(),
        "color": look.color.map(super::super::css_hex),
        "style": match look.shape {
            CursorShape::Block => "block",
            CursorShape::Underline => "underline",
            CursorShape::Bar => "bar",
        },
        "blink": look.blink.to_string(),
        "shape": settings.shape.to_string(),
        "size": settings.size.to_string(),
        "fill": settings.fill.to_string(),
        "opacity": settings.opacity.to_string(),
        "effect": settings.effect.to_string(),
        "blink-rate": settings.blink_rate.to_string(),
        "blink-style": settings.blink_style.to_string(),
        "animation": settings.animation.to_string(),
    })
}

/// The cursor that the emulator of the video has after `output`.
fn emulated_look(output: &str) -> Value {
    let mut terminal = TerminalState::new(80, 24, TerminalTheme::auto());
    terminal.process_output(output).expect("a feed");
    look_json(&terminal)
}

/// Runs the player of a recording of `outputs`, and then `epilogue`, which can call
/// `look()`. Gives each line that it prints as JSON.
fn run_looks(recording: &Recording, epilogue: &str) -> Vec<Value> {
    run_node(recording, &format!("{LOOK}\n{epilogue}"))
        .iter()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|error| panic!("{line}: {error}")))
        .collect()
}

/// Makes sure that the player has the cursor of the emulator after each of `changes`.
/// Each change comes after [`CHANGED`], thus its result does not depend on the
/// changes before it.
fn assert_same_look(changes: &[String]) {
    let outputs: Vec<String> = changes
        .iter()
        .map(|change| format!("{CHANGED}{change}"))
        .collect();
    let outputs: Vec<&str> = outputs.iter().map(String::as_str).collect();
    let looks = run_looks(
        &recording_with_outputs(&outputs),
        &format!(
            "for (let time = 0; time < {}; time++) {{
                player.seekTo(time);
                console.log(look());
            }}",
            outputs.len()
        ),
    );
    assert_eq!(looks.len(), outputs.len());
    let wrong: Vec<String> = outputs
        .iter()
        .zip(&looks)
        .map(|(output, look)| (output, look, emulated_look(output)))
        .filter(|(_, look, expected)| *look != expected)
        .map(|(output, look, expected)| format!("{output:?}:\n  {look}\n  {expected}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "player, then emulator:\n{}",
        wrong.join("\n")
    );
}

/// The private sequence with `fields`.
fn private(fields: &str) -> String {
    format!("\x1b]7990;{fields}\x07")
}

#[test]
fn the_player_starts_with_the_cursor_of_a_new_terminal_under_node() {
    let looks = run_looks(&recording_with_outputs(&["a"]), "console.log(look());");
    assert_eq!(looks, [emulated_look("")]);
}

#[test]
fn the_player_reads_the_shape_and_the_blink_as_the_emulator_does_under_node() {
    let mut changes: Vec<String> = (0..8).map(|style| format!("\x1b[{style} q")).collect();
    changes.extend(
        [
            "\x1b[ q",
            "\x1b[5;2 q",
            "\x1b[5q",
            "\x1b[?12h",
            "\x1b[?12l",
            "\x1b[?25;12l",
            "\x1b[?12;25l\x1b[?12h",
            "\x1b[12l",
            "\x1b[?25l",
            "\x1b[?25h",
            "\x1b[2 q\x1b[?12h",
            "\x1b[1 q\x1b[?12l",
        ]
        .map(String::from),
    );
    assert_same_look(&changes);
}

#[test]
fn the_player_reads_the_color_as_the_emulator_does_under_node() {
    let mut changes: Vec<String> = [
        "#ff8000",
        "#FA0",
        "rgb:ff/80/00",
        "rgb:ffff/8080/0000",
        "rgb:f/8/0",
        "orange",
        "Dark Orange",
        "green",
        "blurple",
        "日本語",
        "?",
        "",
        "#ff",
        "orange;red",
        "__proto__",
    ]
    .iter()
    .map(|color| format!("\x1b]12;{color}\x07"))
    .collect();
    changes.extend(["\x1b]112\x07", "\x1b]112\x1b\\", "\x1b]12;orange\x1b\\"].map(String::from));
    assert_same_look(&changes);
}

#[test]
fn the_player_reads_the_cursor_color_of_a_list_as_xterm_does_under_node() {
    // The emulator of the video does not read the cursor color of a list.
    let looks = run_looks(
        &recording_with_outputs(&[
            "\x1b]10;red;blue;orange\x07",
            "\x1b]11;red;#00ff00\x07",
            "\x1b]10;red\x07\x1b]11;blue\x07",
        ]),
        "for (const time of [0, 1, 2]) {
            player.seekTo(time);
            console.log(JSON.stringify(JSON.parse(look()).color));
        }",
    );
    assert_eq!(
        looks,
        [json!("#ffa500"), json!("#00ff00"), json!("#00ff00")]
    );
}

#[test]
fn the_player_reads_each_setting_as_the_emulator_does_under_node() {
    let mut changes: Vec<String> = [
        (
            "shape",
            vec!["standard", "rounded-block", "circle", "Circle", "block", ""],
        ),
        ("size", vec!["thin", "half", "full", "2"]),
        ("fill", vec!["filled", "outline", "none"]),
        ("effect", vec!["none", "glow", "shadow", "blur"]),
        ("blink-style", vec!["hard", "smooth", "soft"]),
        (
            "animation",
            vec!["none", "pulse", "bounce", "spin", "constructor"],
        ),
        (
            "opacity",
            vec!["0", "0.0", "0.5", "1", "1.0", "1.1", "-0", "-0.5", ".5"],
        ),
        (
            "blink-rate",
            vec![
                "4",
                "0.1",
                "0.3",
                "2.50",
                "10",
                "04",
                "",
                "0",
                "0.09",
                "10.1",
                "-1",
                "+2",
                "1e0",
                "2.",
                ".5",
                "2.5.1",
                " 2",
                "2 ",
                "0x2",
                "inf",
                "Infinity",
                "NaN",
                "fast",
                "2=4",
                "日本語",
                "２",
            ],
        ),
    ]
    .iter()
    .flat_map(|(name, values)| {
        values
            .iter()
            .map(move |value| private(&format!("{name}={value}")))
    })
    .collect();
    changes.extend(
        [
            "",
            ";",
            "blink-rate",
            "blink-rate2",
            "blink-rates=4",
            "BLINK-RATE=4",
            "constructor=4",
            "tilt=45;shape=rounded-block;effect=glow",
            "opacity=0.5;blink-rate=4;shape=circle",
            "blink-rate=5;blink-rate=4",
            "blink-rate=4;blink-rate=fast",
        ]
        .map(private),
    );
    changes.extend(
        [
            "\x1b]7990\x07",
            "\x1b]7990\x1b\\",
            "\x1b]7990;blink-rate=4\x1b\\",
        ]
        .map(String::from),
    );
    assert_same_look(&changes);
}

#[test]
fn a_reset_in_the_recording_gives_the_cursor_that_the_emulator_has_under_node() {
    assert_same_look(
        &[
            "\x1bc",
            "\x1b[!p",
            "\x1b[61\"p",
            "\x1b[64;1\"p",
            "\x1b[60\"p",
            "\x1b[65\"p",
            "\x1b[\"p",
        ]
        .map(String::from),
    );
}

#[test]
fn a_seek_and_a_restart_start_with_the_cursor_of_a_new_terminal_under_node() {
    let looks = run_looks(
        &recording_with_outputs(&["a", CHANGED, "b"]),
        "player.seekTo(2);
        console.log(look());
        player.seekTo(0);
        console.log(look());
        player.seekTo(1);
        console.log(look());
        player.restart();
        console.log(look());",
    );
    let (new, changed) = (emulated_look(""), emulated_look(CHANGED));
    assert_ne!(new, changed);
    assert_eq!(looks, [&changed, &new, &changed, &new].map(Clone::clone));
}

#[test]
fn a_seek_back_and_a_restart_drop_the_output_that_the_terminal_did_not_parse_yet_under_node() {
    // No `look()` is between the two steps, thus the old output still waits.
    let looks = run_looks(
        &recording_with_outputs(&["a", CHANGED, "b"]),
        "player.seekTo(2);
        player.seekTo(0);
        console.log(look());
        player.seekTo(2);
        player.restart();
        console.log(look());",
    );
    assert_eq!(looks, [emulated_look(""), emulated_look("")]);
}

#[test]
fn a_seek_back_and_a_restart_write_a_reset_after_the_old_output_under_node() {
    // RIS keeps the palette and the three colors that a recording can set, and the
    // cursor takes its colors from them. Thus the player resets them too.
    let lines = run_node(
        &recording_with_outputs(&["a", "b"]),
        r"const shown = () => JSON.stringify(player.terminal.queue.join('').split('b').pop());
        player.seekTo(1);
        player.seekTo(0);
        console.log(shown());
        player.seekTo(1);
        player.restart();
        console.log(shown());",
    );
    let reset = "\x1b]104\x07\x1b]110\x07\x1b]111\x07\x1b]112\x07\x1bc";
    let expected = [format!("{reset}a"), String::from(reset)].map(|text| json!(text));
    let written: Vec<Value> = lines
        .iter()
        .map(|line| serde_json::from_str(line).expect("a string"))
        .collect();
    assert_eq!(written, expected);
}

#[test]
fn the_player_finds_a_sequence_that_two_events_split_under_node() {
    let mut recording =
        recording_with_outputs(&["\x1b]12;ora", "nge\x07\x1b]79", "90;fill=outline\x07"]);
    // An input event between two of them is not a part of the output.
    recording.events.insert(
        1,
        Event {
            time: 0.5,
            event_type: EventType::Input,
            data: String::from("q"),
        },
    );
    let looks = run_looks(&recording, "player.seekTo(2); console.log(look());");
    assert_eq!(
        looks,
        [emulated_look(
            "\x1b]12;orange\x07\x1b]7990;fill=outline\x07"
        )]
    );
}

/// Defines `drawn(text, computed)`. It gives the terminal a new cell for the cursor
/// with that text and that computed style, and it calls the observers as the browser
/// does. Then it gives what the script sets on the cell.
const DRAWN: &str = "const drawn = (text, computed) => {
    player.terminal.parseQueue();
    const cell = makeElement('span');
    cell.textContent = text;
    cell.computed = { width: '8.4px', ...computed };
    player.terminal.cursorCell = cell;
    for (const { target, options, fn } of observers) {
        if (target === player.terminal.element && options.childList && options.subtree) { fn(); }
    }
    const value = (name) => cell.style.getPropertyValue(`--cursor-${name}`);
    return JSON.stringify([value('color'), value('ground'), value('character'),
        value('width'), cell.dataset.character ?? '']);
};";

/// The text color of a cell, and its background color.
const TEXT: &str = "rgb(10, 240, 200)";
const CELL: &str = "rgb(60, 80, 40)";
/// The color that [`light`] gives the cursor.
const CURSOR: &str = "rgb(250, 20, 100)";

/// The output that gives the cursor the color [`CURSOR`] and `opacity`.
fn light(opacity: &str) -> String {
    format!(
        "\x1b]12;#fa1464\x07{}",
        private(&format!("opacity={opacity}"))
    )
}

/// Makes sure that after `output`, the cell of the cursor with `character` and the
/// colors `text` and `cell` gets the `colors`: the cursor, its ground, and the
/// character on it.
fn assert_drawn(output: &str, character: &str, [text, cell]: [&str; 2], colors: [&str; 3]) {
    let drawn = run_node(
        &recording_with_outputs(&[output]),
        &format!(
            "{DRAWN}
            player.seekTo(0);
            console.log(drawn('{character}', {{ color: '{text}', backgroundColor: '{cell}' }}));"
        ),
    );
    let [cursor, ground, character_color] = colors;
    let expected = json!([cursor, ground, character_color, "8.4px", character]).to_string();
    assert_eq!(
        drawn,
        [expected],
        "{output:?} on {character:?} in {text} and {cell}"
    );
}

#[test]
fn the_underline_of_a_blank_cell_has_the_color_of_the_cursor_as_in_the_video_under_node() {
    // A video draws no character on a blank cell. It paints the cursor over the
    // underline, thus a light cursor mixes with it. xterm.js writes a space with an
    // underline as a no-break space.
    for blank in [" ", "\u{a0}"] {
        assert_drawn(&light("1"), blank, [TEXT, CELL], [CURSOR, CURSOR, CURSOR]);
        let mixed = [CURSOR, "rgb(155, 50, 70)", "rgb(130, 130, 150)"];
        assert_drawn(&light("0.5"), blank, [TEXT, CELL], mixed);
        assert_drawn(&light("0"), blank, [TEXT, CELL], [CURSOR, CELL, TEXT]);
    }
}

#[test]
fn the_player_colors_the_cursor_and_its_character_as_the_video_does_under_node() {
    const NO_CELL: &str = "rgba(0, 0, 0, 0)";
    const SCREEN: &str = "rgb(0, 0, 0)";
    // The output, the text and the background of the cell, and then the cursor, its
    // ground, and the character on it.
    let cases = [
        // With no color of its own, the cursor has the color of the text.
        (String::new(), TEXT, NO_CELL, [TEXT, TEXT, SCREEN]),
        (String::new(), TEXT, CELL, [TEXT, TEXT, CELL]),
        (light("1"), TEXT, CELL, [CURSOR, CURSOR, CELL]),
        // A light cursor mixes with the background. The character has the color with
        // more contrast to that ground.
        (light("0.5"), TEXT, CELL, [CURSOR, "rgb(155, 50, 70)", TEXT]),
        (light("0"), TEXT, CELL, [CURSOR, CELL, TEXT]),
        (
            light("0.5"),
            "rgb(150, 50, 70)",
            CELL,
            [CURSOR, "rgb(155, 50, 70)", CELL],
        ),
        // Near the full opacity, the character has the background color.
        (
            light("0.75"),
            TEXT,
            CELL,
            [CURSOR, "rgb(203, 35, 85)", CELL],
        ),
        // A dim text and a light background are not opaque.
        (
            String::new(),
            "rgba(200, 100, 50, 0.5)",
            "rgba(100, 100, 100, 0.2)",
            ["rgb(110, 60, 35)", "rgb(110, 60, 35)", "rgb(20, 20, 20)"],
        ),
    ];
    for (output, text, cell, colors) in cases {
        assert_drawn(&output, "g", [text, cell], colors);
    }
}

#[test]
fn a_screen_with_no_cursor_draws_none_under_node() {
    let lines = run_node(
        &recording_with_outputs(&["\x1b[?25l"]),
        "player.seekTo(0);
        player.terminal.parseQueue();
        for (const { fn } of observers) { fn(); }
        console.log(observers.length);",
    );
    assert_eq!(lines, ["1"]);
}

#[test]
fn the_second_cell_of_a_wide_character_shows_the_cursor_on_the_character_under_node() {
    // The row holds a wide character and then a narrow one.
    let lines = run_node(
        &recording_with_outputs(&["a"]),
        "const widths = [2, 0, 1];
        const line = { length: widths.length, getWidth: (x) => widths[x] };
        const drawn = (isCursorRow, cursorX) => JSON.stringify(
            player.terminal.rowFactory.createRow(line, 7, isCursorRow, 'bar', 'none', cursorX, false, 8.4));
        for (const cursorX of [0, 1, 2]) { console.log(drawn(true, cursorX)); }
        console.log(drawn(false, 1));",
    );
    let drawn: Vec<Value> = lines
        .iter()
        .map(|line| serde_json::from_str(line).expect("a row"))
        .collect();
    let expected = [vec![0], vec![0], vec![2], vec![]].map(|marked: Vec<u32>| {
        json!({
            "row": 7, "style": "bar", "inactiveStyle": "none", "marked": marked,
            "sizes": [false, 8.4],
        })
    });
    assert_eq!(drawn, expected);
}

/// The style sheet of a page, with its end tag, which [`css_rule`] reads.
fn style_sheet() -> String {
    let html = page(&recording_with_outputs(&["a"]), false);
    let (_, rest) = html.split_once("<style>").expect("the page has a style");
    let (style, _) = rest.split_once("</style>").expect("the style ends");
    format!("{style}</style>")
}

#[test]
fn xterm_only_marks_the_cell_of_the_cursor_under_node() {
    // The rows of xterm.js then have no color and no animation of a cursor, with the
    // focus and without it. DECSCUSR must not change that, thus its handler gives `true`.
    let lines = run_node(
        &recording_with_outputs(&["a"]),
        "const { options, handlers } = player.terminal;
        console.log(options.cursorStyle, options.cursorInactiveStyle, options.cursorBlink);
        console.log(options.theme.cursor);
        console.log([1, 2, 5, 9].map((style) => handlers['[ q']([style])).join());",
    );
    assert_eq!(
        lines,
        ["bar none false", "undefined", "true,true,true,true"]
    );
    let cell = css_rule(&style_sheet(), "#terminal .xterm-cursor").to_string();
    assert!(cell.contains("box-shadow: none;"), "{cell}");
}

#[test]
fn the_style_sheet_has_a_rule_for_each_word_of_a_cursor_setting() {
    let style = style_sheet();
    let mut words: Vec<(&str, &str)> =
        vec![("style", "underline"), ("style", "bar"), ("blink", "true")];
    for rule in RULES {
        if let Values::Words([_, others @ ..]) = rule.values {
            words.extend(others.iter().map(|word| (rule.name, *word)));
        }
    }
    let missing: Vec<String> = words
        .iter()
        .map(|(name, word)| format!("[data-cursor-{name}=\"{word}\"]"))
        .filter(|selector| !style.contains(selector))
        .collect();
    assert!(missing.is_empty(), "no rule for {missing:?}");
}

/// The value of `property` for the pseudo-element `part` of the cursor, in a player with
/// the attributes `look`. As in a browser, the rule with the most attributes gives the
/// value, and then the last rule. This reads only selectors of the form
/// `#terminal[name="value"]:not([name="value"]) .xterm-cursor::part`.
fn drawn_value(style: &str, look: &[(&str, &str)], part: &str, property: &str) -> String {
    let has = |attribute: &str| {
        look.iter()
            .any(|(name, value)| attribute == format!("data-cursor-{name}=\"{value}\""))
    };
    let suffix = format!(" .xterm-cursor::{part}");
    let mut best = (0, String::new());
    for (selectors, declarations) in style.split('}').filter_map(|rule| rule.split_once('{')) {
        let value = declarations
            .split(';')
            .filter_map(|declaration| declaration.trim().split_once(": "))
            .filter_map(|(name, value)| (name == property).then_some(value))
            .next_back();
        // A comment can be before the selectors.
        let selectors = selectors.rsplit("*/").next().unwrap_or_default();
        for selector in selectors.split(',') {
            let attributes = selector
                .trim()
                .strip_prefix("#terminal")
                .and_then(|rest| rest.strip_suffix(suffix.as_str()));
            let (Some(attributes), Some(value)) = (attributes, value) else {
                continue;
            };
            let conditions: Vec<&str> = attributes
                .split(']')
                .map(|condition| condition.trim_start_matches(')'))
                .filter(|condition| !condition.is_empty())
                .collect();
            let applies =
                conditions
                    .iter()
                    .all(|condition| match condition.strip_prefix(":not([") {
                        Some(attribute) => !has(attribute),
                        None => has(condition.trim_start_matches('[')),
                    });
            if applies && conditions.len() >= best.0 {
                best = (conditions.len(), value.to_string());
            }
        }
    }
    best.1
}

#[test]
fn the_outline_of_a_thin_line_is_the_line() {
    // The two borders of an outline are thicker than the box of a thin line. A video
    // shows the same line for the two fills.
    let style = style_sheet();
    let value = |look: [&str; 4], part, property| {
        let [shape, size, style_word, fill] = look;
        let look = [
            ("shape", shape),
            ("size", size),
            ("style", style_word),
            ("fill", fill),
        ];
        drawn_value(&style, &look, part, property)
    };
    let border = "var(--cursor-line) solid var(--cursor-color)";
    for line in ["bar", "underline"] {
        let outline = ["standard", "thin", line, "outline"];
        let filled = ["standard", "thin", line, "filled"];
        assert_eq!(value(outline, "after", "border"), "none", "{line}");
        for property in ["content", "background-color", "opacity"] {
            let drawn = value(outline, "after", property);
            assert_eq!(
                drawn,
                value(filled, "after", property),
                "{line}: {property}"
            );
        }
        // The effect goes around the line, and not into it.
        assert_eq!(value(outline, "before", "border"), "none", "{line}");
        let halo = value(outline, "before", "box-shadow");
        assert_eq!(halo, "var(--cursor-halo)", "{line}");
    }
    for look in [
        ["standard", "thin", "block", "outline"],
        ["standard", "half", "bar", "outline"],
        ["circle", "thin", "bar", "outline"],
    ] {
        assert_eq!(value(look, "after", "border"), border, "{look:?}");
        let halo = value(look, "before", "box-shadow");
        assert_eq!(
            halo, "var(--cursor-halo), inset var(--cursor-halo)",
            "{look:?}"
        );
    }
}

#[test]
fn the_style_sheet_uses_each_number_of_the_cursor_and_no_unknown_variable() {
    let style = style_sheet();
    let numbers: Vec<String> = RULES
        .iter()
        .filter(|rule| matches!(rule.values, Values::Number { .. }))
        .map(|rule| rule.name.to_string())
        .collect();
    // The script sets these on the cell of the cursor.
    let drawn = ["color", "ground", "character", "width"].map(String::from);
    let used: BTreeSet<&str> = style
        .split("var(--cursor-")
        .skip(1)
        .filter_map(|rest| rest.split([')', ',']).next())
        .collect();
    for name in numbers.iter().chain(&drawn) {
        assert!(used.contains(name.as_str()), "nothing uses --cursor-{name}");
    }
    for name in used {
        let is_known = numbers.iter().chain(&drawn).any(|known| known == name)
            || style.contains(&format!(" --cursor-{name}:"));
        assert!(is_known, "nothing sets --cursor-{name}");
    }
}

#[test]
fn the_style_sheet_moves_and_blinks_the_cursor_with_the_times_of_the_video() {
    let style = style_sheet();
    // An animation keeps the values that it starts with. It must thus start after the
    // script gave the cell its width, and the script sets this attribute with the width.
    let cell = css_rule(&style, "#terminal .xterm-cursor[data-character]");
    let motion = format!("var(--cursor-motion) {:?}s", cursor_design::ANIMATION_TIME);
    for part in [
        motion.as_str(),
        "var(--cursor-fade) calc(1s / var(--cursor-blink-rate))",
    ] {
        assert!(cell.contains(part), "{part}: {cell}");
    }
    for (selector, animation) in [
        (
            "[data-cursor-animation=\"pulse\"]",
            "--cursor-motion: cursor-pulse;",
        ),
        (
            "[data-cursor-animation=\"bounce\"]",
            "--cursor-motion: cursor-bounce;",
        ),
        (
            "[data-cursor-blink=\"true\"]",
            "--cursor-fade: cursor-blink-hard;",
        ),
        (
            "[data-cursor-blink=\"true\"][data-cursor-blink-style=\"smooth\"]",
            "--cursor-fade: cursor-blink-smooth;",
        ),
    ] {
        let rule = css_rule(&style, &format!("#terminal{selector} .xterm-cursor"));
        assert!(rule.contains(animation), "{selector}: {rule}");
        let (_, name) = animation.split_once(": ").expect("a property");
        let keyframes = format!("@keyframes {} {{", name.trim_end_matches(';'));
        assert!(style.contains(&keyframes), "{keyframes}");
    }
}

#[test]
fn a_hard_blink_never_shows_a_part_of_the_cursor() {
    // CSS gives a timing function only to the values of its own keyframe, and not to
    // those of a different keyframe for the same time.
    let style = style_sheet();
    let (_, blink) = style
        .split_once("@keyframes cursor-blink-hard {")
        .expect("the hard blink has keyframes");
    let (blink, _) = blink.split_once("\n}").expect("the keyframes end");
    let keyframes: Vec<(&str, &str)> = blink
        .split('}')
        .filter_map(|keyframe| keyframe.split_once('{'))
        .map(|(times, values)| (times.trim(), values))
        .collect();
    for (time, level) in [("0%", 1), ("50%", 0)] {
        let sets_the_level = keyframes.iter().any(|(times, values)| {
            *times == time
                && values.contains(&format!("--cursor-level: {level};"))
                && values.contains("animation-timing-function: step-end;")
        });
        assert!(sets_the_level, "{time}: {blink}");
    }
}

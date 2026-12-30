use termstate::{TerminalState, TerminalTheme};

use super::*;

const WHITE: Rgb = (255, 255, 255);
const BLACK: Rgb = (0, 0, 0);
const RED: Rgb = (255, 85, 85);

fn terminal(columns: usize, rows: usize, output: &str) -> TerminalState {
    let mut state = TerminalState::new(columns, rows, TerminalTheme::auto());
    state.process_output(output).expect("the output parses");
    state
}

fn plain() -> Style {
    Style {
        foreground: WHITE,
        background: BLACK,
        bold: false,
        italic: false,
        underline: false,
    }
}

/// The screen of `state` at the time of its last output.
fn screen_of(state: &TerminalState) -> Screen {
    Screen::of(state, 0.0)
}

/// The place of the cursor in `row`: the index of its run, the offset in that run, and
/// the text that the cursor shows.
fn cursors(row: &Row) -> Vec<(usize, usize, &str)> {
    row.runs
        .iter()
        .enumerate()
        .filter_map(|(index, run)| {
            let cursor = run.cursor.as_ref()?;
            Some((index, cursor.offset, cursor.text.as_str()))
        })
        .collect()
}

fn texts(row: &Row) -> Vec<&str> {
    row.runs.iter().map(|run| run.text.as_str()).collect()
}

#[test]
fn plain_text_is_one_run_in_each_row() {
    let screen = screen_of(&terminal(4, 2, "\x1b[?25lab"));
    assert_eq!(screen.columns, 4);
    assert_eq!(screen.background, BLACK);
    assert_eq!(screen.row_texts(), ["ab  ", "    "]);
    assert_eq!(screen.rows.len(), 2);
    for (row, text) in screen.rows.iter().zip(["ab  ", "    "]) {
        assert_eq!(
            row.runs,
            [Run {
                text: text.to_string(),
                style: plain(),
                single_cell: false,
                wide: false,
                cursor: None,
            }]
        );
    }
}

#[test]
fn a_change_of_style_splits_the_run() {
    let screen = screen_of(&terminal(5, 1, "\x1b[?25la\x1b[31;1mb\x1b[0mc"));
    let row = &screen.rows[0];
    assert_eq!(texts(row), ["a", "b", "c  "]);
    assert_eq!(row.runs[0].style, plain());
    assert_eq!(
        row.runs[1].style,
        Style {
            foreground: RED,
            bold: true,
            ..plain()
        }
    );
    assert_eq!(row.runs[2].style, plain());
}

#[test]
fn underline_and_italic_show_in_the_style() {
    let screen = screen_of(&terminal(3, 1, "\x1b[?25l\x1b[4mu\x1b[0m\x1b[3mi"));
    let row = &screen.rows[0];
    assert_eq!(texts(row), ["u", "i", " "]);
    assert!(row.runs[0].style.underline && !row.runs[0].style.italic);
    assert!(row.runs[1].style.italic && !row.runs[1].style.underline);
}

#[test]
fn a_visible_cursor_is_a_mark_on_a_run_of_its_own() {
    let screen = screen_of(&terminal(4, 1, "ab"));
    let row = &screen.rows[0];
    assert_eq!(texts(row), ["ab", " ", " "]);
    assert_eq!(cursors(row), [(1, 0, "")]);
    // The mark holds the colors of the cursor, and the cell keeps its own colors.
    for run in &row.runs {
        assert_eq!(run.style, plain());
    }
    let mark = row.runs[1].cursor.as_ref().expect("a cursor");
    assert!(
        mark.shape.contains("background-color:#ffffff"),
        "{}",
        mark.shape
    );
}

#[test]
fn a_cursor_on_a_character_shows_the_character() {
    let screen = screen_of(&terminal(4, 1, "abc\x1b[1;2H"));
    let row = &screen.rows[0];
    assert_eq!(texts(row), ["a", "b", "c "]);
    assert_eq!(cursors(row), [(1, 0, "b")]);
}

#[test]
fn the_cursor_is_only_in_its_own_row() {
    let screen = screen_of(&terminal(3, 2, "ab\r\nc"));
    assert_eq!(texts(&screen.rows[0]), ["ab "]);
    assert_eq!(cursors(&screen.rows[0]), []);
    assert_eq!(texts(&screen.rows[1]), ["c", " ", " "]);
    assert_eq!(cursors(&screen.rows[1]), [(1, 0, "")]);
}

#[test]
fn a_cursor_on_a_wide_character_is_on_one_of_its_two_cells() {
    for (column, cursor) in [(1, (0, 0, "日")), (2, (0, 1, ""))] {
        let screen = screen_of(&terminal(4, 1, &format!("日a\x1b[1;{column}H")));
        let row = &screen.rows[0];
        assert_eq!(texts(row), ["日", "a "], "column {column}");
        assert!(row.runs[0].wide);
        assert_eq!(cursors(row), [cursor], "column {column}");
    }
}

#[test]
fn the_screen_shows_the_cursor_of_the_time_after_the_output() {
    let blinking = terminal(4, 1, "\x1b[1 qab");
    for (since_output, shown) in [(0.0, 1), (0.49, 1), (0.5, 0), (0.99, 0), (1.0, 1)] {
        let screen = Screen::of(&blinking, since_output);
        let row = &screen.rows[0];
        assert_eq!(cursors(row).len(), shown, "{since_output} s");
        assert_eq!(screen.row_texts(), ["ab  "], "{since_output} s");
    }
}

/// Whether each row of `screen` is near the effect of the cursor.
fn near_effect(screen: &Screen) -> Vec<bool> {
    screen.rows.iter().map(|row| row.near_effect).collect()
}

#[test]
fn an_effect_can_go_over_the_row_of_the_cursor_and_the_two_rows_next_to_it() {
    let on_row = |row: usize, effect: &str| {
        let output = format!("\x1b[{row};1H\x1b]7990;effect={effect}\x07");
        near_effect(&screen_of(&terminal(3, 5, &output)))
    };
    for effect in ["glow", "shadow"] {
        assert_eq!(on_row(3, effect), [false, true, true, true, false]);
        assert_eq!(on_row(1, effect), [true, true, false, false, false]);
        assert_eq!(on_row(5, effect), [false, false, false, true, true]);
    }
    assert_eq!(on_row(3, "none"), [false; 5]);
    let hidden = terminal(3, 1, "\x1b[?25l\x1b]7990;effect=glow\x07");
    assert_eq!(near_effect(&screen_of(&hidden)), [false]);
}

#[test]
fn the_preview_shows_a_blink_at_each_rate() {
    // At the largest rate, a video needs 20 frames each second.
    let fast = terminal(4, 1, "\x1b[1 q\x1b]7990;blink-rate=10\x07");
    let shown = |since_output| cursors(&Screen::of(&fast, since_output).rows[0]).len();
    assert_eq!([0.0, 0.05, 0.1].map(shown), [1, 0, 1]);
}

#[test]
fn a_hidden_cursor_changes_no_cell() {
    let screen = screen_of(&terminal(4, 1, "\x1b[?25lab"));
    assert_eq!(texts(&screen.rows[0]), ["ab  "]);
}

#[test]
fn a_wide_character_is_a_run_of_its_own() {
    let screen = screen_of(&terminal(6, 1, "\x1b[?25l日本ab"));
    let row = &screen.rows[0];
    assert_eq!(texts(row), ["日", "本", "ab"]);
    assert_eq!(
        row.runs
            .iter()
            .map(|run| run.single_cell)
            .collect::<Vec<_>>(),
        [true, true, false]
    );
    assert_eq!(
        row.runs.iter().map(|run| run.wide).collect::<Vec<_>>(),
        [true, true, false]
    );
}

#[test]
fn a_control_character_shows_as_a_space() {
    let mut state = terminal(3, 1, "\x1b[?25lab");
    state.grid[0][0].ch = '\0';
    let screen = screen_of(&state);
    assert_eq!(screen.row_texts(), [" b "]);
}

#[test]
fn hex_is_lowercase_with_two_digits_each() {
    assert_eq!(hex((40, 42, 54)), "#282a36");
    assert_eq!(hex((0, 0, 0)), "#000000");
    assert_eq!(hex((255, 171, 1)), "#ffab01");
}

#[test]
fn css_of_a_plain_style_gives_the_colors() {
    assert_eq!(plain().css(), "color:#ffffff;background-color:#000000");
}

#[test]
fn css_adds_a_declaration_for_each_flag() {
    let style = Style {
        bold: true,
        italic: true,
        underline: true,
        ..plain()
    };
    assert_eq!(
        style.css(),
        "color:#ffffff;background-color:#000000;font-weight:bold;font-style:italic;text-decoration:underline"
    );
}

#[test]
fn the_background_of_the_screen_follows_the_theme() {
    let state = TerminalState::new(2, 1, TerminalTheme::dracula());
    assert_eq!(screen_of(&state).background, (40, 42, 54));
}

#[test]
fn the_background_of_the_screen_follows_an_osc_11_change() {
    let state = terminal(2, 1, "\x1b]11;rgb:10/20/30\x07");
    assert_eq!(screen_of(&state).background, (0x10, 0x20, 0x30));
}

#[test]
fn each_pair_of_cell_colors_resolves_one_time() {
    let state = terminal(
        200,
        60,
        "\x1b[?25l\x1b[31mred\x1b[0m plain \x1b[42mgreen\x1b[0m\r\n\x1b[1;34mblue\x1b[0m",
    );
    let pairs: std::collections::HashSet<_> = state
        .get_grid()
        .iter()
        .flatten()
        .map(|cell| (cell.fg_color, cell.bg_color))
        .collect();
    let foregrounds: std::collections::HashSet<_> = pairs.iter().map(|&(fg, _)| fg).collect();
    assert!(
        foregrounds.len() < pairs.len(),
        "the grid holds one foreground on two backgrounds"
    );
    let mut colors = Colors::new(&state);
    let screen = Screen::of_with(&mut colors, None);
    // The `+ 1` is the blank cell that gives the background of the screen.
    assert!(
        colors.resolutions() <= pairs.len() + 1,
        "{} resolutions for {} pairs of colors",
        colors.resolutions(),
        pairs.len()
    );
    assert_eq!(screen.rows.len(), state.get_grid().len());
    for (row_index, (cells, row)) in state.get_grid().iter().zip(&screen.rows).enumerate() {
        let drawn: Vec<ColorPair> = row
            .runs
            .iter()
            .flat_map(|run| {
                run.text
                    .chars()
                    .map(move |_| (run.style.foreground, run.style.background))
            })
            .collect();
        let resolved: Vec<ColorPair> = cells
            .iter()
            .map(|cell| state.resolve_cell_colors(cell))
            .collect();
        assert_eq!(drawn, resolved, "the colors of row {row_index}");
    }
}

//! Tests of the zooms: the dim of the cells outside a region.

use termvideo::zoom::{Zoom, ZoomRegion};

use super::*;

/// The region of the cells from `first_row` to `last_row` and from `first_column`
/// to `last_column`.
fn region([first_row, last_row, first_column, last_column]: [u16; 4]) -> ZoomRegion {
    ZoomRegion {
        first_row,
        last_row,
        first_column,
        last_column,
    }
}

/// The rows and the columns of the region of [`zoom`].
const REGION: [u16; 4] = [1, 2, 5, 9];

/// A zoom into [`REGION`] from 1 s to 5 s, with a transition of 1 s.
fn zoom() -> Zoom {
    Zoom {
        start: 1.0,
        duration: 4.0,
        level: 2.0,
        region: region(REGION),
        transition_duration: 1.0,
    }
}

/// A viewer with a terminal of the size of the recording, who plays a recording
/// with the output `screen` at 0 s, no other output, and `zooms`.
fn viewer_of(screen: &str, zooms: Vec<Zoom>) -> Viewer {
    let mut recording = recording(vec![output(0.0, screen)]);
    recording.zooms = zooms;
    Viewer::of(EXACT_VIEWER, recording)
}

/// The text color and the background of a cell.
type Colors = (ColorSource, ColorSource);

/// The colors of a cell with two 24-bit colors.
fn rgb_colors(text: (u8, u8, u8), background: (u8, u8, u8)) -> Colors {
    let rgb = |(red, green, blue)| ColorSource::Rgb(red, green, blue);
    (rgb(text), rgb(background))
}

/// The sequence that gives each cell of a screen the colors `(200, 100, 50)` and
/// `(40, 60, 120)`.
const COLORED: &str = "\u{1b}[38;2;200;100;50;48;2;40;60;120m";

/// A screen that fills the recording with the colors of [`COLORED`].
fn colored_screen() -> String {
    format!("{COLORED}{FULL_SCREEN}")
}

/// The colors of a cell of [`colored_screen`] that a zoom of the weight 0, 0.15625,
/// 0.5, or 1 dims. The black over the cell has the opacity `0.6 * weight`.
fn dimmed(weight: f64) -> Colors {
    let shades = [
        (0.0, (200, 100, 50), (40, 60, 120)),
        (0.15625, (181, 91, 45), (36, 54, 109)),
        (0.5, (140, 70, 35), (28, 42, 84)),
        (1.0, (80, 40, 20), (16, 24, 48)),
    ];
    let (_, text, background) = shades
        .into_iter()
        .find(|(of, ..)| (of - weight).abs() < 1e-9)
        .expect("a weight of the list");
    rgb_colors(text, background)
}

/// Asserts that each cell of `viewer` has its text of [`FULL_SCREEN`] and the
/// colors that `expected` gives for its row and its column.
#[track_caller]
fn assert_cells(viewer: &Viewer, expected: impl Fn(u16, u16) -> Colors) {
    let time = viewer.player.time;
    assert_eq!(viewer.rows(), full_rows(), "at {time} s");
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            assert_eq!(
                viewer.colors(row.into(), column.into()),
                expected(row, column),
                "at {time} s, row {row}, column {column}"
            );
        }
    }
}

/// Tells if the cell at `row` and `column` is in the region.
fn is_in(
    [first_row, last_row, first_column, last_column]: [u16; 4],
    row: u16,
    column: u16,
) -> bool {
    (first_row..=last_row).contains(&row) && (first_column..=last_column).contains(&column)
}

/// Asserts that `viewer` shows [`colored_screen`] with one [`zoom`] of `weight`.
#[track_caller]
fn assert_dim(viewer: &Viewer, weight: f64) {
    assert_cells(viewer, |row, column| {
        dimmed(if is_in(REGION, row, column) {
            0.0
        } else {
            weight
        })
    });
}

#[test]
fn a_zoom_dims_each_cell_outside_its_region_with_the_ease() {
    let mut viewer = viewer_of(&colored_screen(), vec![zoom()]);

    // At a quarter of a transition, the ease is at 0.15625 of the way.
    for (time, weight) in [
        (0.5, 0.0),
        (1.0, 0.0),
        (1.25, 0.15625),
        (1.5, 0.5),
        (2.0, 1.0),
        (3.0, 1.0),
        (4.0, 1.0),
        (4.5, 0.5),
        (4.75, 0.15625),
        // No event comes after the output at 0 s.
        (5.0, 0.0),
    ] {
        viewer.play_to(time);
        assert_dim(&viewer, weight);
    }
}

/// Two zooms at the same time share the dim by their weights. A cell outside the
/// two regions stays at the full dim.
#[test]
fn the_view_goes_from_one_zoom_to_the_next_with_the_weights_of_the_two() {
    const NEXT: [u16; 4] = [0, 1, 8, 12];
    let next = Zoom {
        start: 3.0,
        region: region(NEXT),
        ..zoom()
    };
    let mut viewer = viewer_of(&colored_screen(), vec![zoom(), next]);

    // The first zoom ends at 5 s, and the second one ends at 7 s.
    for (time, first, second) in [
        (3.0, 1.0, 0.0),
        (3.5, 0.5, 0.5),
        (4.0, 0.0, 1.0),
        (4.5, 0.0, 1.0),
        (6.5, 0.0, 0.5),
        (7.0, 0.0, 0.0),
    ] {
        viewer.play_to(time);
        assert_cells(&viewer, |row, column| {
            let weight_outside = |region, weight| {
                if is_in(region, row, column) {
                    0.0
                } else {
                    weight
                }
            };
            dimmed(weight_outside(REGION, first) + weight_outside(NEXT, second))
        });
    }
}

/// A row with a cell of each kind of color: the default colors, the base colors 1
/// and 4, the bright colors 9 and 12, the entries 3 and 6 of the palette, which are
/// base colors too, and the entries 200 and 240.
const EACH_KIND: &str = "\u{1b}[0ma\u{1b}[31;44mb\u{1b}[91;104mc\u{1b}[38;5;3;48;5;6md\u{1b}[38;5;200;48;5;240me\u{1b}[0m";

/// The colors of each cell of [`EACH_KIND`], as a playback with no zoom gives them.
const KINDS: [Colors; 5] = [
    (ColorSource::Default, ColorSource::Default),
    (ColorSource::Base(1), ColorSource::Base(4)),
    (ColorSource::Base(9), ColorSource::Base(12)),
    (ColorSource::Indexed(3), ColorSource::Indexed(6)),
    (ColorSource::Indexed(200), ColorSource::Indexed(240)),
];

/// The colors of the first cells of `row`.
fn first_colors<const N: usize>(viewer: &Viewer, row: usize) -> [Colors; N] {
    std::array::from_fn(|column| viewer.colors(row, column))
}

/// Decision D-1018-1: the player does not know the colors of the terminal of the
/// viewer. Thus the dim of such a color starts from the theme `auto`, and each cell
/// that the zoom does not dim keeps the color of the viewer.
#[test]
fn a_dim_cell_takes_the_colors_that_the_recording_did_not_set_from_the_theme() {
    let zoom = Zoom {
        region: region([1, 1, 0, COLUMNS - 1]),
        ..zoom()
    };
    let screen = format!("{EACH_KIND}\r\n{EACH_KIND}");
    let mut viewer = viewer_of(&screen, vec![zoom]);
    assert_eq!(first_colors(&viewer, 0), KINDS);

    viewer.play_to(3.0);

    assert_eq!(first_colors(&viewer, 1), KINDS, "in the region");
    let dim = [
        rgb_colors((102, 102, 102), (0, 0, 0)),
        rgb_colors((102, 34, 34), (34, 34, 102)),
        rgb_colors((102, 34, 34), (34, 34, 102)),
        rgb_colors((102, 102, 34), (34, 102, 102)),
        rgb_colors((102, 0, 86), (35, 35, 35)),
    ];
    assert_eq!(first_colors(&viewer, 0), dim, "outside the region");

    viewer.play_to(5.0);
    assert_eq!(first_colors(&viewer, 0), KINDS, "after the zoom");
}

#[test]
fn a_dim_cell_takes_the_colors_that_the_recording_set() {
    // The default colors, then the entries 1 and 200 of the palette.
    let set = "\u{1b}]10;#0a141e\u{7}\u{1b}]11;#643219\u{7}\u{1b}]4;1;#c89664\u{7}\u{1b}]4;200;#50643c\u{7}";
    let screen = format!("{set}a\u{1b}[31mb\u{1b}[38;5;200mc");
    let mut viewer = viewer_of(&screen, vec![zoom()]);

    viewer.play_to(3.0);

    let background = (40, 20, 10);
    let dim = [(4, 8, 12), (80, 60, 40), (32, 40, 24)].map(|text| rgb_colors(text, background));
    assert_eq!(first_colors(&viewer, 0), dim);
}

#[test]
fn the_playback_goes_on_after_the_last_event_until_the_last_zoom_ends() {
    let short = Zoom {
        start: 2.0,
        duration: 1.0,
        ..zoom()
    };
    let mut viewer = viewer_of(&colored_screen(), vec![zoom(), short]);
    assert!(!viewer.player.is_complete());

    viewer.play_to(4.5);
    assert!(!viewer.player.is_complete());

    viewer.play_to(5.0);
    assert!(viewer.player.is_complete());
    assert_dim(&viewer, 0.0);
}

#[test]
fn the_playback_ends_after_the_last_zoom_and_the_last_annotation() {
    // The annotation shows from 1 s to 3 s, and it does not end the zoom.
    for (annotation_start, end) in [(1.0, 5.0), (6.0, 8.0)] {
        let mut recording = recording(vec![output(0.0, "text")]);
        let mut note = note("HI", over(0, 0));
        note.start = annotation_start;
        recording.annotations = texts(vec![note]);
        recording.zooms = vec![zoom()];
        let mut viewer = Viewer::of(EXACT_VIEWER, recording);

        viewer.play_to(end - 0.5);
        assert!(!viewer.player.is_complete(), "before {end} s");
        viewer.play_to(end);
        assert!(viewer.player.is_complete(), "at {end} s");
    }
}

#[test]
fn a_zoom_does_not_make_the_playback_longer_than_the_duration() {
    let mut recording = recording(vec![output(0.0, "text")]);
    recording.duration = 2.0;
    recording.zooms = vec![zoom()];
    let mut viewer = Viewer::of(EXACT_VIEWER, recording);

    viewer.play_to(1.5);
    assert!(!viewer.player.is_complete());
    viewer.play_to(2.0);
    assert!(viewer.player.is_complete());
}

#[test]
fn a_recording_whose_zooms_do_not_show_plays_its_raw_bytes() {
    let mut recording = recording(vec![output(0.0, "\u{1b}]0;title\u{7}a")]);
    let before_the_start = Zoom {
        start: -1.0,
        ..zoom()
    };
    let no_time = Zoom {
        duration: 0.0,
        ..zoom()
    };
    recording.zooms = vec![before_the_start, no_time];
    let mut player = Player::new(recording, 1.0, false, EXACT_VIEWER).expect("a player");

    assert_eq!(drawn(&mut player), "\u{1b}]0;title\u{7}a");
}

/// A terminal gives the two cells of a wide character the look of the first one.
/// Thus a character with one half in the region stays clear.
#[test]
fn a_wide_character_on_the_edge_of_the_region_stays_clear() {
    // The region holds the columns 5 to 9. The second character is on the columns 4
    // and 5, and the last one is on the columns 9 and 10.
    let screen = format!("{COLORED}\r\n日aa本bbb日c");
    let mut viewer = viewer_of(&screen, vec![zoom()]);

    viewer.play_to(3.0);

    assert_eq!(viewer.rows()[1], "日aa本bbb日c");
    for column in 0..12 {
        let weight = if (4..=10).contains(&column) { 0.0 } else { 1.0 };
        assert_eq!(viewer.colors(1, column), dimmed(weight), "column {column}");
    }
}

/// A fade starts from the background that its cell shows. A zoom dims that
/// background on a cell of the recording outside the region, and on no other cell.
#[test]
fn a_fade_starts_from_the_background_that_the_zoom_dims() {
    let mut recording = recording(vec![output(
        0.0,
        &format!("\u{1b}]11;#f0f0f0\u{7}{FULL_SCREEN}"),
    )]);
    recording.zooms = vec![zoom()];
    let fading = |text, position| {
        let mut note = faded(note(text, position), 0.5);
        (note.start, note.duration) = (2.0, 2.0);
        note
    };
    // The text above moves the recording down by one row, and the last text goes
    // past the right edge of the recording.
    recording.annotations = texts(vec![
        fading("up", AnnotationPosition::Above),
        fading("Hi", over(2, 4)),
        fading("abc", over(2, 19)),
    ]);
    let mut viewer = Viewer::of((COLUMNS + 2, ROWS + 1), recording);

    let dim = rgb_colors((58, 68, 78), (148, 98, 73));
    let clear = rgb_colors((130, 140, 150), (220, 170, 145));
    for time in [2.25, 3.75] {
        viewer.play_to(time);
        for (row, column, expected) in [
            (3, 4, dim),
            (3, 19, dim),
            // A cell of the region.
            (3, 5, clear),
            // Cells outside the recording.
            (0, 9, clear),
            (3, 20, clear),
            (3, 21, clear),
        ] {
            assert_eq!(
                viewer.colors(row, column),
                expected,
                "at {time} s, ({row}, {column})"
            );
        }
    }
}

/// A wide character with one cell in the region shows clear in its two cells.
/// Thus a fade over each of the two starts from the clear background.
#[test]
fn a_fade_over_a_wide_character_on_the_edge_starts_from_its_clear_background() {
    // The region ends at column 9. The last wide character is on the columns 9 and
    // 10, and `c` is on column 11.
    let mut recording = recording(vec![output(0.0, "\u{1b}]11;#f0f0f0\u{7}\r\n日aa本bbb日c")]);
    recording.zooms = vec![zoom()];
    let mut note = faded(note("abc", over(1, 9)), 0.5);
    (note.start, note.duration) = (2.0, 2.0);
    recording.annotations = texts(vec![note]);
    let mut viewer = Viewer::of(EXACT_VIEWER, recording);

    viewer.play_to(2.25);

    let dim = rgb_colors((58, 68, 78), (148, 98, 73));
    let clear = rgb_colors((130, 140, 150), (220, 170, 145));
    for (column, expected) in [(9, clear), (10, clear), (11, dim)] {
        assert_eq!(viewer.colors(1, column), expected, "column {column}");
    }
}

// The tests below hold rules that the draw from the emulator already gives.

#[test]
fn a_pause_keeps_the_dim_of_its_time() {
    let mut viewer = viewer_of(&colored_screen(), vec![zoom()]);
    viewer.play_to(1.5);
    viewer.press(KeyCode::Char(' '));

    viewer.player.advance(Duration::from_secs(60));
    viewer.draw();
    assert_dim(&viewer, 0.5);

    viewer.press(KeyCode::Char(' '));
    viewer.play_to(2.0);
    assert_dim(&viewer, 1.0);
}

#[test]
fn a_seek_shows_the_dim_of_its_time() {
    let mut viewer = viewer_of(&colored_screen(), vec![zoom()]);
    viewer.play_to(1.25);

    for (code, weight) in [
        (KeyCode::Right, 0.0),
        (KeyCode::Left, 0.15625),
        (KeyCode::Left, 0.0),
    ] {
        viewer.press(code);
        assert_dim(&viewer, weight);
    }
}

#[test]
fn a_change_of_speed_moves_the_dim_too() {
    let mut viewer = viewer_of(&colored_screen(), vec![zoom()]);
    viewer.press(KeyCode::Up);

    // One real second is now 1.5 s of the recording.
    for weight in [0.5, 1.0, 0.5, 0.0] {
        viewer.player.advance(Duration::from_secs(1));
        viewer.draw();
        assert_dim(&viewer, weight);
    }
}

#[test]
fn a_new_size_of_the_terminal_keeps_the_dim_on_its_cells() {
    let mut viewer = viewer_of(&colored_screen(), vec![zoom()]);
    viewer.play_to(3.0);

    viewer.terminal = TerminalState::new(30, 6, TerminalTheme::auto());
    viewer.player.resize((30, 6));
    viewer.draw();

    let outside = (ColorSource::Default, ColorSource::Default);
    for (row, column, expected) in [
        (0, 0, dimmed(1.0)),
        (1, 5, dimmed(0.0)),
        (3, 19, dimmed(1.0)),
        // A cell outside the recording is not in the view of the zoom.
        (0, 20, outside),
        (4, 0, outside),
    ] {
        assert_eq!(viewer.colors(row, column), expected, "({row}, {column})");
    }
}

/// The dim is over the cells of the recording and under the texts. A text above the
/// recording moves the recording down, and the region moves with it.
#[test]
fn a_zoom_dims_no_annotation_and_moves_with_the_recording() {
    let mut recording = recording(vec![output(0.0, &colored_screen())]);
    let mut no_box = note("clear", over(0, 10));
    no_box.style.background = String::from("none");
    recording.annotations = texts(vec![
        note("up", AnnotationPosition::Above),
        note("HI", over(0, 0)),
        no_box,
    ]);
    recording.zooms = vec![zoom()];
    let mut viewer = Viewer::of((COLUMNS, ROWS + 1), recording);

    viewer.play_to(2.0);

    assert_eq!(
        viewer.rows()[..2],
        owned(&["         up", "HIaaaaaaaaclearaaaaa"])
    );
    let (_, dim_background) = dimmed(1.0);
    let default = (ColorSource::Default, ColorSource::Default);
    for (row, column, expected) in [
        (0, 0, default),
        (0, 9, (NOTE_FOREGROUND, NOTE_BACKGROUND)),
        (1, 0, (NOTE_FOREGROUND, NOTE_BACKGROUND)),
        (1, 5, dimmed(1.0)),
        (1, 10, (NOTE_FOREGROUND, dim_background)),
        // The first row and the last row of the region.
        (2, 5, dimmed(0.0)),
        (3, 9, dimmed(0.0)),
        (4, 5, dimmed(1.0)),
    ] {
        assert_eq!(viewer.colors(row, column), expected, "({row}, {column})");
    }
}

/// `beta` does not check the values of a zoom. A region outside the screen gets the
/// last row and the last column, as in each other player.
#[test]
fn a_region_outside_the_recording_keeps_its_last_cell_clear() {
    let zoom = Zoom {
        region: region([90, 95, 90, 95]),
        ..zoom()
    };
    let mut viewer = viewer_of(&colored_screen(), vec![zoom]);

    viewer.play_to(3.0);

    let last_cell = [ROWS - 1, ROWS - 1, COLUMNS - 1, COLUMNS - 1];
    assert_cells(&viewer, |row, column| {
        dimmed(if is_in(last_cell, row, column) {
            0.0
        } else {
            1.0
        })
    });
}

#[test]
fn a_recording_with_no_cells_plays_its_zooms() {
    let mut recording = recording(vec![output(0.0, "a\tb\r\n\u{1b}[5;5Hc")]);
    (recording.width, recording.height) = (0, 0);
    recording.zooms = vec![zoom()];
    let mut viewer = Viewer::of((10, 4), recording);

    viewer.play_to(3.0);

    // The emulator has one cell at least, and that cell is the region.
    assert_eq!(viewer.rows(), owned(&["c", "", "", ""]));
    let default = (ColorSource::Default, ColorSource::Default);
    assert_eq!(viewer.colors(0, 0), default);
}

//! Tests for the view at a time. The tests of the web export in
//! `src/beta/src/export/web.rs` hold the same cases in pixels.

use super::*;
use crate::annotation::DIM_OPACITY;

/// The size of the screen of each test.
const COLUMNS: u16 = 80;
const ROWS: u16 = 24;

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

/// A zoom from 1 s for 4 s, with a transition of 1 s, into rows 6 to 11 and
/// columns 20 to 39. At the level 2, the center of the region, which is at column
/// 30 and row 9, goes to the center of the view, which is at column 40 and row
/// 12. Thus the screen moves by -20 columns and -6 rows.
fn zoom() -> Zoom {
    Zoom {
        start: 1.0,
        duration: 4.0,
        level: 2.0,
        region: region([6, 11, 20, 39]),
        transition_duration: 1.0,
    }
}

/// The scale, the left edge, and the top edge of the view of `zooms` at `time`.
fn place_at(zooms: &[Zoom], time: f64) -> [f64; 3] {
    let view = ZoomTrack::new(zooms, COLUMNS, ROWS).view_at(time);
    [view.scale, view.left, view.top]
}

/// The place of the view at the full screen.
const FULL_SCREEN: [f64; 3] = [1.0, 0.0, 0.0];

/// Asserts that two lists of numbers are the same, but for the rounding of a
/// float.
#[track_caller]
fn assert_near<const N: usize>(actual: [f64; N], expected: [f64; N], case: &str) {
    let is_near = actual
        .iter()
        .zip(expected)
        .all(|(actual, expected)| (actual - expected).abs() < 1e-9);
    assert!(is_near, "{case}: {actual:?} is not {expected:?}");
}

#[test]
fn the_view_moves_into_the_region_and_back_with_the_ease() {
    // At a quarter of the transition, the ease is at 0.15625 of the way.
    let eased = [1.15625, -3.125, -0.9375];
    let middle = [1.5, -10.0, -3.0];
    let target = [2.0, -20.0, -6.0];
    for (time, expected) in [
        (0.5, FULL_SCREEN),
        (1.0, FULL_SCREEN),
        (1.25, eased),
        (1.5, middle),
        (2.0, target),
        (3.0, target),
        (4.0, target),
        (4.5, middle),
        (4.75, eased),
        (5.0, FULL_SCREEN),
        (9.0, FULL_SCREEN),
    ] {
        assert_near(place_at(&[zoom()], time), expected, &format!("{time} s"));
    }
}

#[test]
fn the_target_obeys_the_level_the_region_and_the_edges_of_the_screen() {
    let to = |cells| Zoom {
        region: region(cells),
        ..zoom()
    };
    let at = |level, cells| Zoom { level, ..to(cells) };
    let inside = [6, 11, 20, 39];
    for (case, zoom, expected) in [
        ("the top left corner", to([0, 1, 0, 3]), [2.0, 0.0, 0.0]),
        (
            "the bottom right corner",
            to([22, 23, 76, 79]),
            [2.0, -80.0, -24.0],
        ),
        (
            "a region that is too wide for the level",
            at(8.0, [10, 15, 0, 63]),
            [1.25, 0.0, -4.25],
        ),
        (
            "a region that is too high for the level",
            at(8.0, [0, 15, 20, 39]),
            [1.5, -5.0, 0.0],
        ),
        (
            "a region outside the screen",
            to([50, 60, 100, 200]),
            [2.0, -80.0, -24.0],
        ),
        (
            "a region that ends before its start",
            to([11, 2, 40, 3]),
            [2.0, -41.0, -11.0],
        ),
        ("a level of 1", at(1.0, inside), FULL_SCREEN),
        ("a level below 1", at(0.5, inside), FULL_SCREEN),
        ("a level above 8", at(20.0, [0, 0, 0, 0]), [8.0, 0.0, 0.0]),
        (
            "the full screen",
            at(8.0, [0, u16::MAX, 0, u16::MAX]),
            FULL_SCREEN,
        ),
    ] {
        assert_near(place_at(&[zoom], 3.0), expected, case);
    }
}

#[test]
fn a_transition_lasts_at_most_half_the_zoom_and_0_s_gives_a_jump() {
    let scale_at = |seconds, time| {
        let zoom = Zoom {
            transition_duration: seconds,
            ..zoom()
        };
        [place_at(&[zoom], time)[0]]
    };
    // Half of the 4 s is 2 s, thus 3 s is at the full level.
    for (seconds, scales) in [
        (9.0, [1.0, 1.5, 2.0, 1.5, 1.15625]),
        (0.0, [2.0; 5]),
        (-1.0, [2.0; 5]),
    ] {
        for (time, scale) in [1.0, 2.0, 3.0, 4.0, 4.5].into_iter().zip(scales) {
            let case = format!("a transition of {seconds} s at {time} s");
            assert_near(scale_at(seconds, time), [scale], &case);
        }
    }
}

/// The opacities at `time` over a cell in the region of [`zoom`], over a cell in
/// the first 6 rows and 20 columns, and over a cell outside the two regions.
fn dims_at(zooms: &[Zoom], time: f64) -> [f64; 3] {
    let view = ZoomTrack::new(zooms, COLUMNS, ROWS).view_at(time);
    [(20, 6), (19, 5), (79, 23)].map(|(column, row)| view.dim(column, row))
}

#[test]
fn a_zoom_dims_each_cell_outside_its_region_with_the_ease() {
    for (time, weight) in [(0.5, 0.0), (1.25, 0.15625), (1.5, 0.5), (3.0, 1.0)] {
        let dim = DIM_OPACITY * weight;
        assert_near(dims_at(&[zoom()], time), [0.0, dim, dim], "one zoom");
    }

    // The last row and the last column are in the region.
    let view = ZoomTrack::new(&[zoom()], COLUMNS, ROWS).view_at(3.0);
    let is_clear = |column, row| view.dim(column, row) == 0.0;
    for (column, row) in [(20, 6), (39, 6), (20, 11), (39, 11)] {
        assert!(is_clear(column, row), "({column}, {row}) is dim");
    }
    for (column, row) in [(19, 6), (40, 11), (20, 5), (39, 12)] {
        assert!(!is_clear(column, row), "({column}, {row}) is clear");
    }
}

/// The view moves from the region of the first zoom to the region of the second
/// one, and a cell outside the two regions stays dim.
#[test]
fn a_later_zoom_goes_over_an_earlier_one_with_no_jump() {
    // The first zoom ends at 5 s, and the second one is then at its full level.
    // The list holds them in the reverse order.
    let second = Zoom {
        start: 3.0,
        duration: 5.0,
        level: 4.0,
        region: region([0, 5, 0, 19]),
        ..zoom()
    };
    let zooms = [second, zoom()];
    for (time, place, dims) in [
        (3.0, [2.0, -20.0, -6.0], [0.0, 1.0, 1.0]),
        (3.5, [3.0, -10.0, -3.0], [0.5, 0.5, 1.0]),
        (4.0, [4.0, 0.0, 0.0], [1.0, 0.0, 1.0]),
        (4.5, [4.0, 0.0, 0.0], [1.0, 0.0, 1.0]),
        (6.0, [4.0, 0.0, 0.0], [1.0, 0.0, 1.0]),
        (7.5, [2.5, 0.0, 0.0], [0.5, 0.0, 0.5]),
    ] {
        let case = format!("{time} s");
        assert_near(place_at(&zooms, time), place, &case);
        let dims = dims.map(|weight| weight * DIM_OPACITY);
        assert_near(dims_at(&zooms, time), dims, &case);
    }
}

#[test]
fn each_of_three_zooms_shares_the_rest_of_the_later_ones() {
    let zooms = [
        Zoom {
            duration: 8.0,
            ..zoom()
        },
        Zoom {
            start: 3.0,
            region: region([0, 5, 0, 19]),
            ..zoom()
        },
        Zoom {
            start: 3.25,
            transition_duration: 0.5,
            region: region([18, 23, 60, 79]),
            ..zoom()
        },
    ];
    // At 3.5 s the progress is 1, 0.5, and 0.5. Thus the weight of the last zoom
    // is 0.5, then 0.5 of the rest 0.5, then all of the rest 0.25. Each cell is
    // clear in one zoom.
    let clear = [0.25, 0.25, 0.5].map(|weight| (1.0 - weight) * DIM_OPACITY);
    assert_near(dims_at(&zooms, 3.5), clear, "three zooms");
}

#[test]
fn of_two_zooms_with_one_start_the_last_one_of_the_list_is_on_top() {
    let last = Zoom {
        region: region([0, 5, 0, 19]),
        ..zoom()
    };
    let dim = DIM_OPACITY;
    assert_near(dims_at(&[zoom(), last], 3.0), [dim, 0.0, dim], "the last");
}

#[test]
fn a_zoom_with_no_time_does_not_show() {
    for (start, duration) in [(-1.0, 9.0), (1.0, 0.0), (5.0, -4.0)] {
        let zoom = Zoom {
            start,
            duration,
            ..zoom()
        };
        let track = ZoomTrack::new(&[zoom], COLUMNS, ROWS);
        let full_screen = ZoomTrack::new(&[], COLUMNS, ROWS).view_at(3.0);
        assert_eq!(track.view_at(3.0), full_screen, "{start} s, {duration} s");
        assert!(!track.moves());
        assert_eq!(track.end(), None);
    }
}

#[test]
fn a_track_ends_with_the_zoom_that_ends_last() {
    // The zoom that starts last ends first.
    let short = Zoom {
        start: 2.0,
        duration: 0.5,
        ..zoom()
    };
    let end = |zooms: &[Zoom]| ZoomTrack::new(zooms, COLUMNS, ROWS).end();
    assert_eq!(end(&[short.clone(), zoom()]), Some(5.0));
    assert_eq!(end(&[short]), Some(2.5));
}

#[test]
fn a_track_moves_only_with_a_zoom_that_is_larger_than_the_screen() {
    let moves = |zoom| ZoomTrack::new(&[zoom], COLUMNS, ROWS).moves();
    assert!(moves(zoom()));
    let level_1 = Zoom {
        level: 1.0,
        ..zoom()
    };
    assert!(!moves(level_1));
    let each_row = Zoom {
        region: region([0, 23, 0, 0]),
        ..zoom()
    };
    assert!(!moves(each_row));
}

/// A frame can cut the terminal. The region then fits into the part that the
/// frame shows, and its center goes to the center of that part.
#[test]
fn the_region_fits_and_centers_in_the_part_of_the_screen_that_shows() {
    for (case, level, cells, expected, moves) in [
        (
            "a region inside",
            2.0,
            [6, 11, 20, 39],
            [2.0, -40.0, -12.0],
            true,
        ),
        (
            "the bottom right corner",
            2.0,
            [22, 23, 76, 79],
            [2.0, -120.0, -36.0],
            true,
        ),
        (
            "a region that is wider than the view",
            2.0,
            [10, 11, 30, 79],
            [1.0, -30.0, -5.0],
            true,
        ),
        ("the full screen", 8.0, [0, 23, 0, 79], FULL_SCREEN, false),
        ("a level of 1", 1.0, [22, 23, 76, 79], FULL_SCREEN, false),
    ] {
        let zoom = Zoom {
            level,
            region: region(cells),
            ..zoom()
        };
        let track = ZoomTrack::in_view(&[zoom], (COLUMNS, ROWS), (40.0, 12.0));
        let view = track.view_at(3.0);
        assert_near([view.scale, view.left, view.top], expected, case);
        assert_eq!(track.moves(), moves, "{case}");
    }
}

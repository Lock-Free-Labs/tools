//! A zoom is a time when the view of a recording moves into a region of the
//! terminal, and the cells outside the region become dim.
//!
//! `specs/2026-12-24-nle-zoom-design.md` holds the rules of the view. The web
//! export has the same rules in the JavaScript of its page (`zoomProgress`,
//! `zoomTarget`, and `ZoomLayer` in `src/beta/src/export/web.rs`).

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::annotation::{ramp_at, shows_for_a_time, DIM_OPACITY};
use crate::layout::cells;

/// A zoom of a recording: the view moves into `region` at `start`, and it is
/// back at the full screen after `duration` seconds.
///
/// `beta` does not check the values. A player limits each one at the draw.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zoom {
    /// The time in seconds from the start of the recording when the view starts
    /// to move.
    pub start: f64,
    /// The time in seconds from the start of the zoom until the view is back at
    /// the full screen. It holds the two transitions.
    pub duration: f64,
    /// The largest scale of the terminal, from 1 to 8. A region that does not fit
    /// into the view at this scale gets a smaller one. `beta play` ignores it.
    pub level: f64,
    /// The cells that stay clear.
    pub region: ZoomRegion,
    /// The length in seconds of the move into the region, and of the move back.
    /// Each move lasts at most half the `duration`.
    pub transition_duration: f64,
}

/// The region of a zoom. Row 0 is the top row, and column 0 is the left column.
/// The last row and the last column are in the region.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ZoomRegion {
    /// The top row.
    pub first_row: u16,
    /// The bottom row.
    pub last_row: u16,
    /// The left column.
    pub first_column: u16,
    /// The right column.
    pub last_column: u16,
}

/// The limits of the level of a zoom, as in the web export.
const LEVELS: (f64, f64) = (1.0, 8.0);

/// The zooms of a recording, ready to give the view of its screen at each time.
#[derive(Debug, Clone)]
pub struct ZoomTrack {
    /// The zooms that show. The latest start is first. Of two zooms with one
    /// start, the last one of the recording is first.
    items: Vec<Item>,
}

/// One zoom of a track.
#[derive(Debug, Clone)]
struct Item {
    /// The start and the duration, in seconds.
    time: (f64, f64),
    transition_duration: f64,
    region: Region,
    target: Target,
}

/// The cells of the region of a zoom that are on the screen.
#[derive(Debug, Clone, PartialEq)]
struct Region {
    columns: RangeInclusive<u16>,
    rows: RangeInclusive<u16>,
}

/// The view of a zoom at its full level. The fields have the units of the fields
/// of [`View`].
#[derive(Debug, Clone, Copy)]
struct Target {
    scale: f64,
    left: f64,
    top: f64,
}

impl ZoomTrack {
    /// The track of `zooms`, in any order, for a screen of `columns` and `rows`.
    ///
    /// A zoom whose start is below 0 or whose duration is not above 0 does not
    /// show. A row or a column of a region outside the screen becomes the last
    /// one, and a region that ends before its start gets its first cell.
    pub fn new(zooms: &[Zoom], columns: u16, rows: u16) -> Self {
        let view = (f64::from(columns), f64::from(rows));
        Self::in_view(zooms, (columns, rows), view)
    }

    /// The track of `zooms` for a `screen` of columns and rows, when the player
    /// shows only the columns and the rows of `view`, from the top-left cell.
    ///
    /// Each region fits into that view, and its center goes to the center of that
    /// view. [`new`](Self::new) gives the rules of the zooms.
    pub fn in_view(zooms: &[Zoom], screen: (u16, u16), view: (f64, f64)) -> Self {
        let (columns, rows) = screen;
        let mut shown: Vec<&Zoom> = zooms
            .iter()
            .filter(|zoom| shows_for_a_time(zoom.start, zoom.duration))
            .collect();
        // The sort is stable, thus the last one of two equal starts stays the last.
        shown.sort_by(|one, other| one.start.total_cmp(&other.start));
        let items = shown.into_iter().rev().map(|zoom| {
            let region = Region {
                columns: cells(zoom.region.first_column, zoom.region.last_column, columns),
                rows: cells(zoom.region.first_row, zoom.region.last_row, rows),
            };
            Item {
                time: (zoom.start, zoom.duration),
                transition_duration: zoom.transition_duration,
                target: Target::new(zoom.level, &region, screen, view),
                region,
            }
        });
        Self {
            items: items.collect(),
        }
    }

    /// Tells if the view leaves the full screen at a time of the recording. It
    /// can then scale the screen, move it, or both.
    pub fn moves(&self) -> bool {
        self.items
            .iter()
            .any(|item| !is_full_screen(item.target.scale, item.target.left, item.target.top))
    }

    /// The time when the last zoom ends, in seconds from the start of the recording,
    /// or `None` when no zoom shows.
    pub fn end(&self) -> Option<f64> {
        self.items
            .iter()
            .map(|item| item.time.0 + item.time.1)
            .reduce(f64::max)
    }

    /// The view at `time`, in seconds from the start of the recording.
    ///
    /// A zoom goes over each zoom that starts before it: it gets its progress, and
    /// the earlier zooms share the rest. Thus the view goes from one region to the
    /// next one with no jump, except for a transition of 0 s.
    pub fn view_at(&self, time: f64) -> View {
        let mut view = View {
            scale: 1.0,
            left: 0.0,
            top: 0.0,
            dims: Vec::new(),
        };
        let mut rest = 1.0;
        for item in &self.items {
            let weight = rest * item.progress(time);
            if weight <= 0.0 {
                continue;
            }
            rest -= weight;
            view.scale += weight * (item.target.scale - 1.0);
            view.left += weight * item.target.left;
            view.top += weight * item.target.top;
            view.dims.push((item.region.clone(), DIM_OPACITY * weight));
        }
        view
    }
}

impl Item {
    /// How far the view is on its way into the region at `time`, from 0 to 1. It
    /// starts slowly and stops slowly.
    fn progress(&self, time: f64) -> f64 {
        let part = ramp_at(self.time, self.transition_duration, time);
        part * part * (3.0 - 2.0 * part)
    }
}

impl Region {
    /// Tells if the cell at `column` and `row` is in the region.
    fn holds(&self, column: u16, row: u16) -> bool {
        self.columns.contains(&column) && self.rows.contains(&row)
    }
}

impl Target {
    /// The view of a zoom of `level` into `region` of a screen of `columns` and
    /// `rows`, when the player shows `view_columns` and `view_rows` of it, from
    /// the top-left cell.
    ///
    /// A level of 1 or less gives the full screen. Else the scale is the level,
    /// or less for a region that does not fit into the view at the level, and it
    /// is never below 1. The center of the region goes to the center of the view,
    /// but the view never shows a place outside the screen. A region that is
    /// larger than the view shows from its first row or its first column.
    fn new(
        level: f64,
        region: &Region,
        (columns, rows): (u16, u16),
        (view_columns, view_rows): (f64, f64),
    ) -> Self {
        let (lowest, highest) = LEVELS;
        if level <= lowest {
            return Self {
                scale: lowest,
                left: 0.0,
                top: 0.0,
            };
        }
        // The number of times that the region fits into the view in one axis.
        let fit = |view: f64, (start, end): (f64, f64)| view / (end - start);
        let (across, down) = (edges(&region.columns), edges(&region.rows));
        let scale = level
            .min(highest)
            .min(fit(view_columns, across))
            .min(fit(view_rows, down))
            .max(lowest);
        // The limits are in this order: the first cell of the region, then the
        // far edge of the screen, then the near edge of the screen.
        let place = |view: f64, count: u16, (start, end): (f64, f64)| {
            (view / 2.0 - scale * (start + end) / 2.0)
                .max(-scale * start)
                .max(view - scale * f64::from(count))
                .min(0.0)
        };
        Self {
            scale,
            left: place(view_columns, columns, across),
            top: place(view_rows, rows, down),
        }
    }
}

/// Tells if a view with this scale and these edges shows the screen as it is.
fn is_full_screen(scale: f64, left: f64, top: f64) -> bool {
    scale <= 1.0 && left >= 0.0 && top >= 0.0
}

/// The place where the first cell of `cells` starts, and the place where the last
/// one ends.
fn edges(cells: &RangeInclusive<u16>) -> (f64, f64) {
    (f64::from(*cells.start()), f64::from(*cells.end()) + 1.0)
}

/// What a player shows of the screen at one time. The view starts at the top-left
/// cell. It has the size of the screen, or of the part of the screen that the
/// player shows, and it cuts the part of the scaled screen that is outside it.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// The scale of the screen. It is 1 at the full screen, and never below 1.
    pub scale: f64,
    /// The left edge of the scaled screen, from the left edge of the view. The
    /// unit is the width of a column with no zoom. It is never above 0.
    pub left: f64,
    /// The top edge of the scaled screen, from the top edge of the view. The unit
    /// is the height of a row with no zoom. It is never above 0.
    pub top: f64,
    /// The region of each zoom that shows, and the opacity of the black over each
    /// cell outside that region.
    dims: Vec<(Region, f64)>,
}

impl View {
    /// Tells if the view shows the screen as it is, with no scale and no move.
    pub fn is_full_screen(&self) -> bool {
        is_full_screen(self.scale, self.left, self.top)
    }

    /// The opacity of the black over the cell at `column` and `row`, from 0 to
    /// [`DIM_OPACITY`]. A cell outside the regions of two zooms gets the sum of the
    /// two opacities, thus it stays dim while the view goes from one region to the
    /// next one.
    pub fn dim(&self, column: u16, row: u16) -> f64 {
        self.dims
            .iter()
            .filter(|(region, _)| !region.holds(column, row))
            .map(|(_, opacity)| opacity)
            .sum()
    }
}

#[cfg(test)]
mod tests;

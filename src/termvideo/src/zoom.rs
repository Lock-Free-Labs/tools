//! A zoom is a time when the view of a recording moves into a region of the
//! terminal, and the cells outside the region become dim.
//!
//! `specs/2026-12-24-nle-zoom-design.md` holds the rules of the view. The web
//! export has the same rules in the JavaScript of its page (`zoomProgress`,
//! `zoomTarget`, and `ZoomLayer` in `src/beta/src/export/web.rs`).

use serde::{Deserialize, Serialize};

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
    /// into the view at this scale gets a smaller one.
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

/// The zooms of a recording, ready to give the view of its screen at each time.
#[derive(Debug, Clone)]
pub struct ZoomTrack;

impl ZoomTrack {
    /// The track of `zooms`, in any order, for a screen of `columns` and `rows`.
    pub fn new(_zooms: &[Zoom], _columns: u16, _rows: u16) -> Self {
        Self
    }

    /// Tells if the view scales the screen at a time of the recording.
    pub fn scales(&self) -> bool {
        false
    }

    /// The view at `time`, in seconds from the start of the recording.
    pub fn view_at(&self, _time: f64) -> View {
        View {
            scale: 1.0,
            left: 0.0,
            top: 0.0,
        }
    }
}

/// What a player shows of the screen at one time. The view has the size of the
/// screen, and it cuts the part of the scaled screen that is outside it.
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
}

impl View {
    /// The opacity of the black over the cell at `column` and `row`, from 0 to
    /// [`DIM_OPACITY`](crate::annotation::DIM_OPACITY).
    pub fn dim(&self, _column: u16, _row: u16) -> f64 {
        0.0
    }
}

#[cfg(test)]
mod tests;

//! The samples of a time window, in columns that stay in place from one frame to
//! the next.
//!
//! A live view that draws a trend must keep what it saw, because its source
//! usually gives only the value of now. [`History`] keeps those samples, and it
//! puts them into the columns of a picture.
//!
//! ```
//! use std::time::{Duration, Instant};
//! use timeseries::History;
//!
//! let epoch = Instant::now();
//! let mut history = History::new(Duration::from_secs(4), epoch);
//! history.push(epoch + Duration::from_millis(500), 3);
//! history.push(epoch + Duration::from_millis(2200), 9);
//! history.push(epoch + Duration::from_millis(2700), 5);
//!
//! let now = epoch + Duration::from_secs(4);
//! assert_eq!(history.bucket_last(now, 4), [Some(&3), None, Some(&5), None]);
//!
//! let peaks: Vec<Option<i32>> = history
//!     .columns(now, 4)
//!     .iter()
//!     .map(|column| column.iter().copied().max())
//!     .collect();
//! assert_eq!(peaks, [Some(3), None, Some(9), None]);
//! ```
//!
//! # A window of time, and not a count of samples
//!
//! A sample stays because it is inside the window, and not because it is one of
//! the last *n* samples. Thus the interval of the samples and the width of the
//! picture do not depend on each other: one sample each second in a window of 15
//! minutes gives approximately 900 samples, and a picture of 40 columns or of 200
//! columns shows the same 15 minutes.
//!
//! # A grid that an epoch anchors
//!
//! If the columns started at `now - window`, their edges would move with each
//! frame. A sample near an edge would then go into a different column with no new
//! data, and the picture would flicker. Thus the edges are on a fixed grid,
//! `epoch + k * (window / columns)`, and the right edge of the picture is the
//! first grid point that is not before `now`:
//!
//! - Between two grid points, each sample stays in its column.
//! - When `now` goes past a grid point, the whole picture moves one column to the
//!   left.
//! - The last column is the one in progress. It gets each new sample until `now`
//!   goes past its right edge.
//!
//! # The clock stays with the caller
//!
//! Each instant is a parameter, thus a test needs no sleep and no real clock. An
//! [`Instant`] does not go back, but the time of day does: after a correction of
//! the clock, or at the end of daylight saving time.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The samples of the last `window` of time, oldest first.
#[derive(Debug, Clone)]
pub struct History<T> {
    /// How long a sample stays.
    window: Duration,
    /// The anchor of the grid.
    epoch: Instant,
    /// The samples, oldest at the front.
    samples: VecDeque<(Instant, T)>,
}

impl<T> History<T> {
    /// Makes an empty history.
    pub fn new(window: Duration, epoch: Instant) -> Self {
        Self {
            window,
            epoch,
            samples: VecDeque::new(),
        }
    }

    /// Adds a sample.
    pub fn push(&mut self, _at: Instant, _value: T) {}

    /// The samples of each column.
    pub fn columns(&self, _now: Instant, _columns: usize) -> Vec<Column<'_, T>> {
        Vec::new()
    }

    /// The last sample of each column.
    pub fn bucket_last(&self, _now: Instant, _columns: usize) -> Vec<Option<&T>> {
        Vec::new()
    }
}

/// The samples of one column.
#[derive(Debug, Clone)]
pub struct Column<'a, T> {
    /// The samples, oldest first.
    samples: Vec<&'a T>,
}

impl<'a, T> Column<'a, T> {
    /// The last sample.
    pub fn last(&self) -> Option<&'a T> {
        None
    }

    /// The samples, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &'a T> + use<'_, 'a, T> {
        self.samples.iter().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sample with no more than a number, so that a test can name the sample
    /// that a column holds. It has no `Clone` and no `Copy`, because a history
    /// needs none of them.
    #[derive(Debug, PartialEq, Eq)]
    struct Sample(u64);

    /// The number of the sample in each column, or `None` for an empty column.
    fn tags(buckets: &[Option<&Sample>]) -> Vec<Option<u64>> {
        buckets
            .iter()
            .map(|bucket| bucket.map(|sample| sample.0))
            .collect()
    }

    #[test]
    fn push_prunes_samples_older_than_the_window() {
        // window = 10s. The first sample is 20s before the last push, thus it is
        // 10s out of the window. One column over [10s, 20s] shows only the second.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(10), base);

        history.push(base, Sample(1));
        history.push(base + Duration::from_secs(20), Sample(2));

        let buckets = history.bucket_last(base + Duration::from_secs(20), 1);
        assert_eq!(
            tags(&buckets),
            vec![Some(2)],
            "the old sample must be gone, and the sample in the window must stay",
        );
        assert_eq!(
            history.samples.len(),
            1,
            "a push must remove the old sample from the storage, and not only hide it",
        );
    }

    #[test]
    fn push_keeps_a_sample_that_is_exactly_one_window_old() {
        // The window includes its lower edge, in `push` as in `columns`.
        let base = Instant::now();
        let window = Duration::from_secs(4);
        let mut history = History::new(window, base);

        history.push(base, Sample(1));
        history.push(base + window, Sample(2));

        let buckets = history.bucket_last(base + window, 4);
        assert_eq!(
            tags(&buckets),
            vec![Some(1), None, None, Some(2)],
            "a sample at `at - window` is not older than the window, thus it stays",
        );
    }

    #[test]
    fn columns_gives_each_sample_of_a_column_oldest_first() {
        // window = 4s over 4 columns, thus 1s for each. The largest sample of
        // column 1 is not its last one, and `dca` draws the largest one.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(4), base);
        history.push(base + Duration::from_millis(500), Sample(10)); // column 0
        history.push(base + Duration::from_millis(1100), Sample(20)); // column 1
        history.push(base + Duration::from_millis(1500), Sample(90)); // column 1
        history.push(base + Duration::from_millis(1900), Sample(30)); // column 1
        history.push(base + Duration::from_millis(3500), Sample(40)); // column 3

        let columns = history.columns(base + Duration::from_secs(4), 4);

        let samples: Vec<Vec<u64>> = columns
            .iter()
            .map(|column| column.iter().map(|sample| sample.0).collect())
            .collect();
        assert_eq!(
            samples,
            vec![vec![10], vec![20, 90, 30], vec![], vec![40]],
            "each column must hold all of its samples, oldest first",
        );

        let largest: Vec<Option<u64>> = columns
            .iter()
            .map(|column| column.iter().map(|sample| sample.0).max())
            .collect();
        assert_eq!(largest, vec![Some(10), Some(90), None, Some(40)]);

        let last: Vec<Option<&Sample>> = columns.iter().map(Column::last).collect();
        assert_eq!(tags(&last), vec![Some(10), Some(30), None, Some(40)]);
    }

    #[test]
    fn bucket_last_places_known_samples_in_known_slots_newest_wins() {
        // window = 4s over 4 columns, thus [0,1) [1,2) [2,3) [3,4]. Column 1 has
        // two samples, column 2 has none, and the last sample is exactly at `now`.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(4), base);
        let now = base + Duration::from_secs(4);

        history.push(base, Sample(10)); // column 0
        history.push(base + Duration::from_millis(1200), Sample(20)); // column 1
        history.push(base + Duration::from_millis(1800), Sample(21)); // column 1, newer
        history.push(now, Sample(40)); // column 3

        let buckets = history.bucket_last(now, 4);
        assert_eq!(
            tags(&buckets),
            vec![Some(10), Some(21), None, Some(40)],
            "each sample must be in its column, the newest sample of a column wins, \
             and an empty column is None",
        );
    }

    #[test]
    fn bucket_last_empty_buffer_is_all_none_of_length_columns() {
        // This is the state at the start of a tool. The picture then has its full
        // width, with no sample in it.
        let now = Instant::now();
        let history: History<Sample> = History::new(Duration::from_secs(10), now);

        let buckets = history.bucket_last(now, 5);
        assert_eq!(
            tags(&buckets),
            vec![None, None, None, None, None],
            "an empty history must give `columns` empty columns",
        );
    }

    #[test]
    fn bucket_last_zero_columns_is_empty_vec() {
        // A picture with no room has no columns, and the width of a column must
        // not become a division by zero.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(10), base);
        history.push(base, Sample(1));

        let now = base + Duration::from_secs(1);
        let buckets = history.bucket_last(now, 0);
        assert!(
            buckets.is_empty(),
            "no columns must give an empty list, got {:?}",
            tags(&buckets),
        );
        assert!(history.columns(now, 0).is_empty());
    }

    #[test]
    fn bucket_last_boundary_now_lands_in_last_bucket() {
        // window = 3s over 3 columns, and `now` is on a grid point. A sample at the
        // right edge must not go into a column after the last one.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(3), base);
        let now = base + Duration::from_secs(3);
        history.push(now, Sample(99));

        let buckets = history.bucket_last(now, 3);
        assert_eq!(
            tags(&buckets),
            vec![None, None, Some(99)],
            "a sample exactly at `now` must be in the last column",
        );
    }

    #[test]
    fn bucket_last_boundary_now_minus_window_lands_in_first_bucket() {
        // The opposite edge: `now - window` is `base`, and the window includes it.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(3), base);
        history.push(base, Sample(7));

        let buckets = history.bucket_last(base + Duration::from_secs(3), 3);
        assert_eq!(
            tags(&buckets),
            vec![Some(7), None, None],
            "a sample exactly at `now - window` must be in the first column",
        );
    }

    #[test]
    fn bucket_assignment_is_invariant_as_now_advances_within_a_slice() {
        // window = 4s over 4 columns, thus 1s for each. Both instants are between
        // the grid points base+4s and base+5s, thus the right edge is base+5s for
        // both of them.
        //
        // Columns that start at `now - window` fail here: the sample at 1.2s is in
        // column 1 of [0.1s, 4.1s], and in column 0 of [0.5s, 4.5s].
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(4), base);
        history.push(base + Duration::from_millis(1200), Sample(42));

        let first = history.bucket_last(base + Duration::from_millis(4100), 4);
        let second = history.bucket_last(base + Duration::from_millis(4500), 4);

        assert_eq!(
            tags(&first),
            tags(&second),
            "a sample must stay in its column while `now` is between two grid points",
        );
        // The column itself, so that the two calls cannot agree on a wrong one: the
        // sample is 0.2s after the left edge, base+1s.
        assert_eq!(
            tags(&first),
            vec![Some(42), None, None, None],
            "the right edge is base+5s, thus the sample is in column 0",
        );
    }

    #[test]
    fn crossing_a_grid_point_shifts_the_whole_row_exactly_one_column_left() {
        // window = 4s over 4 columns, with one sample in the middle of each column.
        // At 4.0s the right edge is base+4s, and at 4.5s it is base+5s.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(4), base);
        history.push(base + Duration::from_millis(500), Sample(10));
        history.push(base + Duration::from_millis(1500), Sample(20));
        history.push(base + Duration::from_millis(2500), Sample(30));
        history.push(base + Duration::from_millis(3500), Sample(40));

        let before = history.bucket_last(base + Duration::from_secs(4), 4);
        assert_eq!(
            tags(&before),
            vec![Some(10), Some(20), Some(30), Some(40)],
            "before the grid point, the four samples are in columns 0 to 3",
        );

        let after = history.bucket_last(base + Duration::from_millis(4500), 4);
        assert_eq!(
            tags(&after),
            vec![Some(20), Some(30), Some(40), None],
            "after one grid point, each sample must be one column to the left, the \
             oldest one is gone, and the last column is empty",
        );
    }

    #[test]
    fn bucket_last_excludes_a_retained_sample_below_the_leading_window() {
        // A frame can come a long time after the last push, and only a push removes
        // a sample. window = 100s over 10 columns. At base+200s the picture shows
        // [100s, 200s], thus the sample at 5s is out of it, and the sample at 100s
        // is exactly on its left edge.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(100), base);
        history.push(base + Duration::from_secs(5), Sample(1));
        history.push(base + Duration::from_secs(100), Sample(2));

        let buckets = history.bucket_last(base + Duration::from_secs(200), 10);
        assert_eq!(
            tags(&buckets),
            vec![
                Some(2),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None
            ],
            "a sample before the left edge must not be in the picture, and a sample \
             on that edge must be in the first column",
        );
    }

    #[test]
    fn bucket_last_excludes_a_sample_newer_than_the_leading_edge() {
        // A caller can ask for a picture of an earlier instant. window = 100s over
        // 10 columns. At base+50s the right edge is base+50s, thus the sample at
        // 95s is after the picture.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(100), base);
        history.push(base + Duration::from_secs(50), Sample(1));
        history.push(base + Duration::from_secs(95), Sample(2));

        let buckets = history.bucket_last(base + Duration::from_secs(50), 10);
        assert_eq!(
            tags(&buckets),
            vec![
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(1)
            ],
            "a sample after the right edge must not be in the last column, and a \
             sample on that edge must be in it",
        );
    }

    #[test]
    fn bucket_last_sample_in_the_in_progress_slice_lands_in_the_final_bucket() {
        // window = 4s over 4 columns. At 4.5s the right edge is base+5s, thus the
        // last column is [4s, 5s], and it already shows the sample at 4.3s.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(4), base);
        history.push(base + Duration::from_millis(4300), Sample(77));

        let buckets = history.bucket_last(base + Duration::from_millis(4500), 4);
        assert_eq!(
            tags(&buckets),
            vec![None, None, None, Some(77)],
            "a sample after the last grid point must be in the last column",
        );
    }

    #[test]
    fn bucket_last_degenerate_sub_columns_ns_window_falls_back_without_panicking() {
        // 2ns over 5 columns gives a column of 0ns, and a grid of 0ns does not
        // exist. The right edge is then `now` itself.
        let epoch = Instant::now();
        let mut history = History::new(Duration::from_nanos(2), epoch);
        let now = epoch + Duration::from_secs(1);
        history.push(now, Sample(55));

        let buckets = history.bucket_last(now, 5);
        assert_eq!(
            tags(&buckets),
            vec![None, None, None, None, Some(55)],
            "a window with no grid must not panic, and a sample at `now` must be in \
             the last column",
        );
    }

    #[test]
    fn a_window_of_zero_shows_only_the_samples_of_now() {
        // A window of zero is one instant, and its position in the window would be
        // a division by zero.
        let epoch = Instant::now();
        let now = epoch + Duration::from_secs(1);
        let mut history = History::new(Duration::ZERO, epoch);
        history.push(epoch, Sample(1));
        history.push(now, Sample(2));

        let buckets = history.bucket_last(now, 3);
        assert_eq!(tags(&buckets), vec![None, None, Some(2)]);
    }
}

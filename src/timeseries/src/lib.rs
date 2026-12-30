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
//! A long window with a short interval gives many samples.
//! [`History::push_merged`] then puts samples that are close into one, and the
//! window stays the same.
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
use std::num::NonZeroUsize;
use std::time::{Duration, Instant};

/// The samples of the last `window` of time, oldest first.
///
/// [`push`](Self::push) adds a sample, [`push_merged`](Self::push_merged) limits
/// the count of the samples, and [`columns`](Self::columns) and
/// [`bucket_last`](Self::bucket_last) read the samples as the columns of a
/// picture. The [crate documentation](crate) gives the reasons for the rules.
#[derive(Debug)]
pub struct History<T> {
    /// How long a sample stays. A sample at `t` stays after a push at `at` when
    /// `t >= at - window`.
    window: Duration,
    /// The anchor of the grid. The grid points are `epoch + k * (window / columns)`.
    epoch: Instant,
    /// The samples, oldest at the front. The order of the pushes is the order of
    /// time, thus a push removes old samples only from the front.
    samples: VecDeque<(Instant, T)>,
}

impl<T> History<T> {
    /// Makes an empty history that keeps each sample for `window`.
    ///
    /// `epoch` anchors the grid of the columns. Take it one time, at the start of
    /// the tool, because a different epoch moves the edges of the columns.
    pub fn new(window: Duration, epoch: Instant) -> Self {
        Self {
            window,
            epoch,
            samples: VecDeque::new(),
        }
    }

    /// Adds a sample, and removes each sample older than the window.
    ///
    /// `at` is the instant of the sample. Push the samples in the order of time. A
    /// loop that reads [`Instant::now`] for each sample does this.
    ///
    /// The window ends at `at`, thus the history does not grow without a limit,
    /// also when no one reads it. A sample that is exactly one window old stays.
    pub fn push(&mut self, at: Instant, value: T) {
        self.samples.push_back((at, value));
        self.remove_old(at);
    }

    /// Removes each sample older than the window that ends at `at`.
    fn remove_old(&mut self, at: Instant) {
        // With no such instant, the window is longer than the clock can go back,
        // and no sample is older than it.
        let Some(oldest) = at.checked_sub(self.window) else {
            return;
        };
        while self
            .samples
            .front()
            .is_some_and(|&(sample_at, _)| sample_at < oldest)
        {
            self.samples.pop_front();
        }
    }

    /// Adds a sample as [`push`](Self::push) does, but puts it into the newest
    /// sample when less than `step` is between the two.
    ///
    /// `merge` gets the newest sample and `value`. The sample keeps its instant,
    /// thus a group of merged values never becomes longer than `step`. A step of
    /// zero never merges. Each push of a history must use the same method and
    /// step for this limit: for a window and a step above zero, the history never
    /// holds more than `window / step + 1` samples.
    ///
    /// A merged value shows at the instant of the first sample of its group, which
    /// is less than `step` too early. It also leaves the window that much early.
    /// Thus give a step that is much shorter than the window.
    pub fn push_merged(
        &mut self,
        at: Instant,
        value: T,
        step: Duration,
        merge: impl FnOnce(&mut T, T),
    ) {
        match self.samples.back_mut() {
            Some((newest_at, newest)) if at.saturating_duration_since(*newest_at) < step => {
                merge(newest, value);
            }
            _ => self.samples.push_back((at, value)),
        }
        self.remove_old(at);
    }

    /// Each sample of the window, oldest first.
    ///
    /// The window ends at the last push, and not at the time of this call. Use this
    /// method for a value of the whole window, for example a sum. A merged value is
    /// one sample.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.samples.iter().map(|(_, value)| value).take(0)
    }

    /// The samples of each of `columns` equal parts of the window, oldest column
    /// first.
    ///
    /// The list has `columns` items, and a column with no sample is empty. The
    /// right edge of the picture is the first grid point that is not before `now`,
    /// and the left edge is one window before it. The picture includes a sample on
    /// each of the two edges, and it leaves out each sample that is not between
    /// them.
    ///
    /// Two windows have no grid, and the right edge is then `now`: a window with
    /// less than one nanosecond for each column, and a window so long that its next
    /// grid point is out of the range of an [`Instant`].
    pub fn columns(&self, now: Instant, columns: usize) -> Vec<Column<'_, T>> {
        let Some(count) = NonZeroUsize::new(columns) else {
            return Vec::new();
        };
        let right_edge = self.right_edge(now, count);
        let mut parts: Vec<Column<'_, T>> = (0..columns)
            .map(|_| Column {
                samples: Vec::new(),
            })
            .collect();
        for (at, value) in &self.samples {
            let part = self
                .column_of(*at, right_edge, count)
                .and_then(|index| parts.get_mut(index));
            if let Some(part) = part {
                part.samples.push(value);
            }
        }
        parts
    }

    /// The last sample of each column, or `None` for a column with no sample.
    ///
    /// The columns are those of [`columns`](Self::columns).
    pub fn bucket_last(&self, now: Instant, columns: usize) -> Vec<Option<&T>> {
        self.columns(now, columns)
            .iter()
            .map(Column::last)
            .collect()
    }

    /// The first grid point that is not before `now`, or `now` when no grid
    /// exists.
    ///
    /// The integers are nanoseconds in a `u128`, thus no rounding error grows with
    /// the number of the grid point.
    fn right_edge(&self, now: Instant, columns: NonZeroUsize) -> Instant {
        let width = self.window.as_nanos() / columns.get() as u128;
        if width == 0 {
            return now;
        }
        let to_grid_point = if let Some(after) = now.checked_duration_since(self.epoch) {
            let after = after.as_nanos();
            after.next_multiple_of(width) - after
        } else {
            self.epoch.saturating_duration_since(now).as_nanos() % width
        };
        duration_of_nanos(to_grid_point)
            .and_then(|wait| now.checked_add(wait))
            .unwrap_or(now)
    }

    /// The column of a sample at `at`, when the picture ends at `right_edge`, or
    /// `None` for a sample that is not in the picture.
    fn column_of(&self, at: Instant, right_edge: Instant, columns: NonZeroUsize) -> Option<usize> {
        let age = right_edge.checked_duration_since(at)?;
        // The time from the left edge to the sample. A sample before the left edge
        // is older than the window, and it has no such time.
        let from_left = self.window.checked_sub(age)?;

        let last = columns.get() - 1;
        // The product comes before the division, thus the width of a column is not
        // rounded. A window of zero is one instant, and that is the right edge.
        let index = (from_left.as_nanos() * columns.get() as u128)
            .checked_div(self.window.as_nanos())
            .and_then(|index| usize::try_from(index).ok())
            .unwrap_or(last);
        // A sample on the right edge gives `columns`, and it is in the last column.
        Some(index.min(last))
    }
}

/// The [`Duration`] of a count of nanoseconds, or `None` for a count that is more
/// than [`Duration::MAX`].
fn duration_of_nanos(nanos: u128) -> Option<Duration> {
    let nanos_per_sec = Duration::from_secs(1).as_nanos();
    let secs = u64::try_from(nanos / nanos_per_sec).ok()?;
    let subsec_nanos = u32::try_from(nanos % nanos_per_sec).ok()?;
    Some(Duration::new(secs, subsec_nanos))
}

/// The samples of one column of a [`History`].
#[derive(Debug)]
pub struct Column<'a, T> {
    /// The samples, oldest first.
    samples: Vec<&'a T>,
}

impl<'a, T> Column<'a, T> {
    /// The newest sample of the column, or `None` when the column is empty.
    pub fn last(&self) -> Option<&'a T> {
        self.samples.last().copied()
    }

    /// Each sample of the column, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &'a T> + use<'_, 'a, T> {
        self.samples.iter().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sample with no more than a number, so that a test can name the sample
    /// that a column holds. It has no `Clone`, because a history needs none.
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
    fn push_merged_limits_the_count_of_samples() {
        // 1,000 samples in 99.9 s, with a step of 10 s in a window of 100 s.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(100), base);

        for tenth in 0..1_000 {
            history.push_merged(
                base + Duration::from_millis(tenth * 100),
                Sample(tenth),
                Duration::from_secs(10),
                |_, _| {},
            );
        }

        let count = history.samples.len();
        assert!(
            count <= 11,
            "a window of 100 s holds at most 11 samples that are 10 s apart, got {count}",
        );
    }

    /// Puts `later` behind the digits of `held`, thus a test sees each merge and
    /// its order.
    fn append(held: &mut Sample, later: Sample) {
        held.0 = held.0 * 10 + later.0;
    }

    /// The number of each sample of `history`, with its time after `base`.
    fn held(history: &History<Sample>, base: Instant) -> Vec<(Duration, u64)> {
        history
            .samples
            .iter()
            .map(|(at, sample)| (at.duration_since(base), sample.0))
            .collect()
    }

    /// A history with a window of `window`, after a `push_merged` of each sample
    /// with its second.
    fn merged(base: Instant, window: u64, step: u64, samples: &[(u64, u64)]) -> History<Sample> {
        let mut history = History::new(Duration::from_secs(window), base);
        for &(second, tag) in samples {
            history.push_merged(
                base + Duration::from_secs(second),
                Sample(tag),
                Duration::from_secs(step),
                append,
            );
        }
        history
    }

    #[test]
    fn a_sample_a_full_step_after_the_newest_one_is_a_new_sample() {
        let base = Instant::now();
        let history = merged(base, 100, 10, &[(0, 1), (10, 2)]);
        assert_eq!(
            held(&history, base),
            [(Duration::ZERO, 1), (Duration::from_secs(10), 2)]
        );
    }

    #[test]
    fn a_merged_group_keeps_the_instant_of_its_first_sample() {
        // Each sample is less than a step after the one before it. A group that
        // took the instant of its last sample would merge without end.
        let base = Instant::now();
        let history = merged(base, 100, 10, &[(0, 1), (6, 2), (12, 3)]);
        assert_eq!(
            held(&history, base),
            [(Duration::ZERO, 12), (Duration::from_secs(12), 3)]
        );
    }

    #[test]
    fn a_push_that_merges_removes_the_old_samples() {
        let base = Instant::now();
        let history = merged(base, 10, 5, &[(0, 1), (8, 2), (12, 3)]);
        assert_eq!(held(&history, base), [(Duration::from_secs(8), 23)]);
    }

    #[test]
    fn a_step_of_zero_never_merges() {
        let base = Instant::now();
        let history = merged(base, 10, 0, &[(1, 1), (1, 2)]);
        assert_eq!(
            held(&history, base),
            [(Duration::from_secs(1), 1), (Duration::from_secs(1), 2)]
        );
    }

    /// The sum over a window needs each sample one time, and no sample that is older
    /// than the window.
    #[test]
    fn iter_gives_each_sample_of_the_window_oldest_first() {
        let base = Instant::now();
        assert_eq!(merged(base, 10, 0, &[]).iter().count(), 0);

        let history = merged(base, 10, 0, &[(0, 1), (5, 2), (12, 3), (15, 4)]);
        let numbers: Vec<u64> = history.iter().map(|sample| sample.0).collect();
        assert_eq!(
            numbers,
            [2, 3, 4],
            "the sample at 0 s is not in 5 s to 15 s"
        );

        let history = merged(base, 10, 2, &[(0, 1), (1, 2), (2, 3)]);
        let numbers: Vec<u64> = history.iter().map(|sample| sample.0).collect();
        assert_eq!(numbers, [12, 3], "a merged group is one sample");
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

        let now = base + Duration::from_secs(200);
        let buckets = history.bucket_last(now, 10);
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

        // `bucket_last` hides an older sample behind the newest one of its column,
        // thus only `columns` shows that the old sample is not in the first column.
        let first: Vec<Vec<u64>> = history
            .columns(now, 10)
            .iter()
            .take(1)
            .map(|column| column.iter().map(|sample| sample.0).collect())
            .collect();
        assert_eq!(first, vec![vec![2]]);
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
    fn a_picture_before_the_epoch_is_on_the_same_grid() {
        // 1s for each column, and the epoch is base+20s. At 10.6s the right edge is
        // base+11s, thus the grid point base+10s divides the two samples.
        let base = Instant::now();
        let mut history = History::new(Duration::from_secs(4), base + Duration::from_secs(20));
        history.push(base + Duration::from_millis(9950), Sample(1));
        history.push(base + Duration::from_millis(10_050), Sample(2));

        let buckets = history.bucket_last(base + Duration::from_millis(10_600), 4);
        assert_eq!(tags(&buckets), vec![None, None, Some(1), Some(2)]);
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

    #[test]
    fn a_window_longer_than_the_clock_can_count_does_not_panic() {
        // With 1 or 2 columns, the first grid point after the epoch is out of the
        // range of an `Instant`. Thus no grid exists, and the right edge is `now`.
        // With 3 columns, that grid point is in the range.
        let epoch = Instant::now();
        for window in [Duration::from_secs(u64::MAX), Duration::MAX] {
            for columns in [1, 2, 3] {
                let mut history = History::new(window, epoch);
                history.push(epoch + Duration::from_secs(1), Sample(1));
                history.push(epoch + Duration::from_secs(2), Sample(2));

                let buckets = history.bucket_last(epoch + Duration::from_secs(2), columns);
                let mut expected = vec![None; columns];
                expected[columns - 1] = Some(2);
                assert_eq!(tags(&buckets), expected, "{window:?} over {columns}");
            }
        }
    }
}

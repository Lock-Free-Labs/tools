//! The glyphs and the scales of a sparkline: a series of numbers as one row of
//! block glyphs.
//!
//! Three tools of this workspace drew a sparkline, and each one had its own
//! glyph table and its own scale. The scales did not agree, thus the same series
//! gave a different picture in each tool. This crate holds the one table,
//! [`GLYPHS`], and the one rule that puts a value on it, [`Scale`].
//!
//! ```
//! use sparkline::{bars, Scale};
//!
//! let trend = [10.0, 20.0, 30.0, 40.0];
//! let row: String = bars(&trend, &Scale::window(&trend)).into_iter().collect();
//! assert_eq!(row, "▁▃▅▇");
//! ```
//!
//! # The two scales
//!
//! - [`Scale::window`] goes from the smallest value to the largest value. It
//!   shows the shape of a trend, and not its height.
//! - [`Scale::from_zero`] goes from 0 to the largest value. It is for a rate or a
//!   level, where a value of half the peak must look like half the peak.
//!
//! # The rules
//!
//! - The scale has 7 equal shares, one for each glyph. The largest value is the
//!   end of the last share, and it draws the highest glyph.
//! - A value that is not finite draws the lowest glyph, and it does not change
//!   the scale. A caller can thus give `f64::NAN` for a value that is missing, and
//!   then put its own mark at that place.
//! - A finite value below the scale draws the lowest glyph, and a finite value
//!   above the scale draws the highest one.
//! - A scale with no range draws the lowest glyph for each value. A flat row at
//!   the top would show the quietest series as the loudest one.
//! - No input causes a panic.
//!
//! # What stays with the caller
//!
//! The colors, the marks for a missing value, and the step that puts a series
//! into columns. `repo_guards::sparkline_wall` refuses a second glyph table in
//! this workspace.

/// The glyphs of a sparkline, lowest first.
///
/// `█` is not one of them. It fills its whole cell, thus the highest bar of one
/// row touches the bar of the row above it, and a reader sees one shape. The
/// empty eighth at the top of `▇` keeps the two rows apart.
///
/// Each glyph takes one column of a terminal, thus a row of glyphs is as wide as
/// its count of values.
pub const GLYPHS: [char; 7] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇'];

/// The glyph of the largest value.
const HIGHEST: char = {
    let [.., highest] = GLYPHS;
    highest
};

/// The count of the equal shares of a scale.
const SHARES: f64 = GLYPHS.len() as f64;

/// The range of numbers that a row of glyphs covers.
///
/// A scale whose `high` is not above its `low` has no range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// The value at the bottom of the lowest share.
    low: f64,
    /// The value at the top of the highest share.
    high: f64,
}

impl Scale {
    /// The scale from the smallest to the largest finite value of `values`, for a
    /// trend.
    ///
    /// The scale has no range when `values` holds no finite value, one finite
    /// value, or finite values that are all equal.
    #[must_use]
    pub fn window(values: &[f64]) -> Self {
        Self {
            low: finite(values).reduce(f64::min).unwrap_or_default(),
            high: finite(values).reduce(f64::max).unwrap_or_default(),
        }
    }

    /// The scale from 0 to the largest finite value of `values`, for a rate or a
    /// level.
    ///
    /// The scale has no range when `values` holds no finite value above 0. One
    /// value above 0 gives a range, and that value draws the highest glyph.
    #[must_use]
    pub fn from_zero(values: &[f64]) -> Self {
        Self {
            low: 0.0,
            high: finite(values).fold(0.0, f64::max),
        }
    }

    /// The position of `value` on this scale, from 0 at the bottom to 1 at the
    /// top.
    ///
    /// A picture that is not a row of glyphs, for example an image, reads the
    /// position and does not need a scale of its own. The result is 0 for a value
    /// that is not finite, and for each value on a scale with no range.
    #[must_use]
    pub fn part(&self, value: f64) -> f64 {
        if !value.is_finite() || self.high <= self.low {
            return 0.0;
        }
        let range = self.high - self.low;
        let part = if range.is_finite() {
            (value - self.low) / range
        } else {
            // The range is more than an `f64` holds, and half of it is not.
            (value / 2.0 - self.low / 2.0) / (self.high / 2.0 - self.low / 2.0)
        };
        part.clamp(0.0, 1.0)
    }

    /// The glyph of `value` on this scale.
    #[must_use]
    pub fn glyph(&self, value: f64) -> char {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the part is from 0 to 1, thus the product is from 0 to the count of the \
                      glyphs. The cast drops the fraction, which is the floor of the rule"
        )]
        let level = (self.part(value) * SHARES) as usize;
        // The top of the scale is the end of the last share, and not a new one.
        GLYPHS.get(level).copied().unwrap_or(HIGHEST)
    }
}

/// One glyph for each value of `values`, in the same order.
#[must_use]
pub fn bars(values: &[f64], scale: &Scale) -> Vec<char> {
    values.iter().map(|value| scale.glyph(*value)).collect()
}

/// The values that a scale reads.
fn finite(values: &[f64]) -> impl Iterator<Item = f64> + '_ {
    values.iter().copied().filter(|value| value.is_finite())
}

#[cfg(test)]
mod tests {
    use super::{bars, Scale, GLYPHS};

    /// The row of `values` on the scale of their own window.
    fn window_row(values: &[f64]) -> String {
        bars(values, &Scale::window(values)).into_iter().collect()
    }

    /// The row of `values` on the scale from 0 to their peak.
    fn from_zero_row(values: &[f64]) -> String {
        bars(values, &Scale::from_zero(values))
            .into_iter()
            .collect()
    }

    /// Asserts that `actual` is `expected`, apart from the error of one step of an
    /// `f64`.
    fn assert_part(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= f64::EPSILON,
            "the part is {actual}, and not {expected}"
        );
    }

    #[test]
    fn the_glyphs_go_up_and_stop_below_the_full_block() {
        let row: String = GLYPHS.iter().collect();
        assert_eq!(row, "▁▂▃▄▅▆▇");
    }

    #[test]
    fn a_window_draws_each_glyph_for_a_ramp() {
        assert_eq!(window_row(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]), "▁▂▃▄▅▆▇");
    }

    #[test]
    fn a_scale_from_zero_draws_each_glyph_for_a_ramp() {
        // 7 is the peak, thus each step of 1 is one share. 0 to 5 start the shares
        // 0 to 5, and 6 starts the last one. The peak stays in the last share.
        assert_eq!(
            from_zero_row(&[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]),
            "▁▂▃▄▅▆▇▇"
        );
    }

    #[test]
    fn the_two_scales_put_the_same_series_on_different_glyphs() {
        // The window goes from 6 to 12, and 9 is at half of it. From 0 to 12, the
        // same values are at 0.5, 0.75 and 1.
        assert_eq!(window_row(&[6.0, 9.0, 12.0]), "▁▄▇");
        assert_eq!(from_zero_row(&[6.0, 9.0, 12.0]), "▄▆▇");
    }

    #[test]
    fn the_shares_are_equal_and_a_value_goes_down_to_its_share() {
        // Each share has the width 10. A value just below a limit stays in the
        // lower share, thus the scale does not round to the nearest glyph.
        let limits: [f64; 6] = [10.0, 20.0, 30.0, 40.0, 50.0, 60.0];
        for scale in [Scale::window(&[0.0, 70.0]), Scale::from_zero(&[25.0, 70.0])] {
            for (limit, pair) in limits.iter().zip(GLYPHS.windows(2)) {
                assert_eq!(
                    [scale.glyph(limit - 0.001), scale.glyph(*limit)],
                    pair,
                    "the two sides of {limit} on {scale:?}"
                );
            }
        }
    }

    #[test]
    fn a_value_that_is_not_finite_draws_the_lowest_glyph() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(Scale::window(&[1.0, 8.0]).glyph(value), '▁', "{value}");
            assert_eq!(Scale::from_zero(&[1.0, 8.0]).glyph(value), '▁', "{value}");
        }
    }

    #[test]
    fn a_value_that_is_not_finite_does_not_change_the_scale() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(window_row(&[1.0, value, 4.5, 8.0]), "▁▁▄▇", "{value}");
            assert_eq!(from_zero_row(&[1.0, value, 4.0, 8.0]), "▁▁▄▇", "{value}");
        }
    }

    #[test]
    fn a_value_outside_the_scale_draws_the_nearest_glyph() {
        let window = Scale::window(&[10.0, 20.0]);
        assert_eq!([window.glyph(9.0), window.glyph(21.0)], ['▁', '▇']);
        assert_eq!([window.glyph(f64::MIN), window.glyph(f64::MAX)], ['▁', '▇']);

        let from_zero = Scale::from_zero(&[20.0]);
        assert_eq!([from_zero.glyph(-1.0), from_zero.glyph(21.0)], ['▁', '▇']);
    }

    #[test]
    fn a_window_with_no_range_draws_the_lowest_glyph() {
        assert_eq!(window_row(&[f64::NAN, f64::INFINITY]), "▁▁");
        assert_eq!(window_row(&[42.0]), "▁");
        assert_eq!(window_row(&[5.0, 5.0, 5.0]), "▁▁▁");
        assert_eq!(window_row(&[0.0, 0.0]), "▁▁");
        assert_eq!(window_row(&[5.0, f64::NAN, 5.0]), "▁▁▁");

        // A value of a different series draws the same glyph on such a scale.
        assert_eq!(Scale::window(&[5.0]).glyph(6.0), '▁');
        assert_eq!(Scale::window(&[]).glyph(6.0), '▁');
    }

    #[test]
    fn a_scale_from_zero_with_no_peak_draws_the_lowest_glyph() {
        assert_eq!(from_zero_row(&[f64::NAN, f64::INFINITY]), "▁▁");
        assert_eq!(from_zero_row(&[0.0]), "▁");
        assert_eq!(from_zero_row(&[0.0, 0.0]), "▁▁");
        assert_eq!(from_zero_row(&[-3.0, -1.0]), "▁▁");

        assert_eq!(Scale::from_zero(&[0.0]).glyph(6.0), '▁');
        assert_eq!(Scale::from_zero(&[]).glyph(6.0), '▁');
    }

    #[test]
    fn a_scale_from_zero_shows_one_value_at_its_height() {
        // The scale starts at 0, thus one value above 0 is a peak and has a range.
        assert_eq!(from_zero_row(&[42.0]), "▇");
        assert_eq!(from_zero_row(&[5.0, 5.0]), "▇▇");
    }

    #[test]
    fn no_value_gives_no_glyph() {
        assert_eq!(window_row(&[]), "");
        assert_eq!(from_zero_row(&[]), "");
    }

    #[test]
    fn the_part_goes_from_zero_to_one() {
        let window = Scale::window(&[10.0, 30.0]);
        for (value, expected) in [(10.0, 0.0), (15.0, 0.25), (20.0, 0.5), (30.0, 1.0)] {
            assert_part(window.part(value), expected);
        }
        let from_zero = Scale::from_zero(&[10.0, 40.0]);
        for (value, expected) in [(0.0, 0.0), (10.0, 0.25), (20.0, 0.5), (40.0, 1.0)] {
            assert_part(from_zero.part(value), expected);
        }
    }

    #[test]
    fn the_part_stays_between_zero_and_one() {
        let window = Scale::window(&[10.0, 30.0]);
        assert_part(window.part(-1e300), 0.0);
        assert_part(window.part(1e300), 1.0);
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_part(window.part(value), 0.0);
        }
        assert_part(Scale::window(&[10.0]).part(11.0), 0.0);
        assert_part(Scale::from_zero(&[]).part(11.0), 0.0);
    }

    #[test]
    fn a_range_that_an_f64_cannot_hold_still_has_its_shape() {
        // `f64::MAX - f64::MIN` is infinite. The middle of the range is 0.
        let widest = [f64::MIN, 0.0, f64::MAX];
        assert_eq!(window_row(&widest), "▁▄▇");
        assert_part(Scale::window(&widest).part(0.0), 0.5);
    }

    #[test]
    fn the_smallest_range_that_an_f64_holds_still_has_its_shape() {
        let least = f64::from_bits(1);
        assert_eq!(window_row(&[0.0, least]), "▁▇");
        assert_eq!(from_zero_row(&[least, 0.0]), "▇▁");
        assert_eq!(Scale::window(&[0.0, least]).glyph(f64::MAX), '▇');
    }

    #[test]
    fn each_extreme_value_draws_a_glyph_of_the_table() {
        let extremes = [
            f64::MIN,
            f64::MAX,
            f64::MIN_POSITIVE,
            -f64::MIN_POSITIVE,
            f64::from_bits(1),
            -f64::from_bits(1),
            0.0,
            -0.0,
            1.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        for first in extremes {
            for second in extremes {
                let pair = [first, second];
                for scale in [Scale::window(&pair), Scale::from_zero(&pair)] {
                    for value in extremes {
                        let part = scale.part(value);
                        assert!(
                            (0.0..=1.0).contains(&part),
                            "{value} has the part {part} on {scale:?}"
                        );
                        assert!(GLYPHS.contains(&scale.glyph(value)));
                    }
                }
            }
        }
    }
}

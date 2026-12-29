//! The spark cells of one metric row: one glyph for each bucket, and the
//! direction color of a rate.
//!
//! sccache history is just a sequence of per-bucket metric values (produced by
//! [`crate::history::metric_series`]), and the watch view wants to show each
//! metric's *shape* over the window in a single row of glyphs. This module is the
//! bottom of that pipeline: it is pure, with no state, no clock, and no terminal.
//!
//! The glyphs and the scale come from the shared crate `sparkline`, thus the
//! same series draws the same row in each tool of this workspace. Each series is
//! on [`::sparkline::Scale::window`], the scale from its own smallest value to
//! its own largest value, because the metrics differ by orders of magnitude (a
//! handful of cache errors versus thousands of compile requests) and the point
//! of the sparkline is the *trend*, not the absolute height.
//!
//! This module keeps only the part that is about sccache: which metrics carry a
//! direction color, and what a direction is.

use ::sparkline::{bars, Scale};
use colored::{ColoredString, Colorize};

use crate::config::MetricKind;

/// Render the sparkline for a metric of `kind`: one glyph for each value, with
/// rate metrics direction-colored per bucket.
///
/// This is the kind-aware entrance the watch view draws spark cells through.
/// [`MetricKind::Rate`] (the hit rate) is a *quality* signal, so each of its
/// glyphs is colored by where the windowed rate moved relative to the previous
/// bucket — green for a rise, red for a fall, the terminal's default color for
/// flat / first / non-finite buckets (see [`metric_spark_cells`]). Counts and
/// sizes render plain: their movement is activity, not quality, so painting it
/// green/red would imply a judgment the data doesn't carry.
///
/// The coloring wraps each glyph in a [`ColoredString`]; whether that emits
/// ANSI is the `colored` crate's global decision (TTY detection, `NO_COLOR`,
/// the force-color override in `main`), so under `NO_COLOR` or a plain pipe
/// this degrades byte-for-byte to the uncolored glyph row. The glyph sequence
/// itself is always exactly the output of [`bars`] — coloring never adds,
/// drops, or changes a glyph, which keeps the spark column exactly as many
/// display columns wide as its budget.
pub(crate) fn metric_sparkline(kind: MetricKind, values: &[f64]) -> String {
    metric_spark_cells(kind, values)
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// The typed spark cells behind [`metric_sparkline`], one [`ColoredString`]
/// per value.
///
/// Kept separate from the string assembly so tests can assert each cell's
/// typed `fgcolor` directly instead of parsing ANSI bytes — the `colored`
/// crate gates ANSI emission on a process-global override that races under
/// parallel tests (the same reasoning as [`crate::render::banner_text`]).
fn metric_spark_cells(kind: MetricKind, values: &[f64]) -> Vec<ColoredString> {
    let glyphs = bars(values, &Scale::window(values));
    match kind {
        // Rates color each glyph by its direction vs the previous bucket.
        // `bars` gives exactly one glyph per value, so the zip is total.
        MetricKind::Rate => glyphs
            .into_iter()
            .zip(trends(values))
            .map(|(glyph, trend)| trend_cell(glyph, trend))
            .collect(),
        // Counts and sizes are plain — movement is activity, not quality.
        MetricKind::Count | MetricKind::Size => glyphs
            .into_iter()
            .map(|glyph| glyph.to_string().normal())
            .collect(),
    }
}

/// The direction one bucket's value moved relative to its predecessor — the
/// signal a rate sparkline colors by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trend {
    /// The value rose vs the previous bucket.
    Up,
    /// The value fell vs the previous bucket.
    Down,
    /// No direction: the first bucket (no predecessor), equal neighbors, or a
    /// comparison involving a non-finite value.
    Flat,
}

/// The per-position [`Trend`]s for `values` — element `i` is where `values[i]`
/// moved relative to `values[i - 1]`. The output length equals `values.len()`.
///
/// The first position is [`Trend::Flat`] (nothing to compare against), as is
/// any comparison where either side is non-finite — a `NaN`/`±inf` renders at
/// the baseline glyph, so coloring it (or its successor) by "direction" would
/// paint a movement the chart doesn't actually draw.
fn trends(values: &[f64]) -> Vec<Trend> {
    // The previous value, `None` only for the first position. Non-finite
    // values still become the next comparison's `previous` so the Flat
    // degradation stays local to the affected pair.
    let mut previous: Option<f64> = None;
    values
        .iter()
        .map(|&current| {
            let trend = match previous {
                Some(prev) if prev.is_finite() && current.is_finite() => {
                    match current.partial_cmp(&prev) {
                        Some(std::cmp::Ordering::Greater) => Trend::Up,
                        Some(std::cmp::Ordering::Less) => Trend::Down,
                        // Equal neighbors have no direction. (`None` is
                        // unreachable here — both sides are finite — but Flat
                        // is the only sane answer anyway.)
                        _ => Trend::Flat,
                    }
                }
                // First bucket, or a non-finite side: no direction to draw.
                _ => Trend::Flat,
            };
            previous = Some(current);
            trend
        })
        .collect()
}

/// One spark cell: `glyph` colored by `trend` — green for [`Trend::Up`], red
/// for [`Trend::Down`], and the terminal's default color for [`Trend::Flat`].
fn trend_cell(glyph: char, trend: Trend) -> ColoredString {
    let cell = glyph.to_string();
    match trend {
        Trend::Up => cell.green(),
        Trend::Down => cell.red(),
        Trend::Flat => cell.normal(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::sparkline::GLYPHS;

    /// The glyphs of `values`, with no color.
    fn plain_row(values: &[f64]) -> String {
        bars(values, &Scale::window(values)).into_iter().collect()
    }

    #[test]
    fn each_kind_draws_on_the_shared_scale_of_equal_shares() {
        // The window goes from 0 to 12, and it has 7 equal shares:
        //    1 -> floor(1/12 * 7) = floor(0.58) = 0 -> ▁
        //    5 -> floor(5/12 * 7) = floor(2.92) = 2 -> ▃
        // A scale that rounds to the nearest glyph draws ▂ and ▄ for the two.
        let shares: (&[f64], _) = (&[0.0, 1.0, 5.0, 12.0], "▁▁▃▇");
        // The window starts at 6 and not at 0. A scale from 0 draws ▄▆▇.
        let window: (&[f64], _) = (&[6.0, 9.0, 12.0], "▁▄▇");
        for kind in [MetricKind::Count, MetricKind::Rate, MetricKind::Size] {
            for (values, row) in [shares, window] {
                let cells = metric_spark_cells(kind, values);
                let glyphs: String = cells.iter().map(|cell| cell.input.as_str()).collect();
                assert_eq!(glyphs, row, "{kind:?} {values:?}");
            }
        }
    }

    // --- direction-colored rate sparklines --------------------------------
    //
    // Color assertions inspect the typed `ColoredString` cells directly (the
    // same pattern as `render::banner_text`'s test): the `colored` crate gates
    // ANSI emission on a process-global override that races under parallel
    // tests, so no test here ever asserts on escape bytes.

    use colored::Color;

    #[test]
    fn rate_cells_are_green_on_rise_red_on_fall_plain_on_flat_or_first() {
        // Windowed rate series [0, 50, 50, 25, 100]:
        //   bucket 0: first bucket, no predecessor -> plain
        //   bucket 1: 50 > 0,   rate rose          -> green
        //   bucket 2: 50 == 50, unchanged          -> plain
        //   bucket 3: 25 < 50,  rate fell          -> red
        //   bucket 4: 100 > 25, rate rose          -> green
        let values = [0.0, 50.0, 50.0, 25.0, 100.0];
        let cells = metric_spark_cells(MetricKind::Rate, &values);
        let colors: Vec<Option<Color>> = cells.iter().map(|c| c.fgcolor).collect();
        assert_eq!(
            colors,
            vec![
                None,
                Some(Color::Green),
                None,
                Some(Color::Red),
                Some(Color::Green),
            ],
            "each rate cell must be colored by its direction vs the previous bucket",
        );
        // The coloring must not disturb the shape: cell N's text is exactly the
        // plain scale's glyph N.
        let glyphs: String = cells.iter().map(|c| c.input.as_str()).collect();
        assert_eq!(glyphs, plain_row(&values));
    }

    #[test]
    fn count_and_size_cells_are_never_direction_colored() {
        // Direction coloring is a rate-only signal: a counter's per-bucket
        // delta or a size's absolute value going up is not inherently "good"
        // or "bad", so Count and Size cells stay uncolored regardless of shape.
        let values = [0.0, 50.0, 25.0, 100.0];
        for kind in [MetricKind::Count, MetricKind::Size] {
            let cells = metric_spark_cells(kind, &values);
            assert_eq!(cells.len(), values.len());
            assert!(
                cells.iter().all(|c| c.fgcolor.is_none()),
                "{kind:?} cells must carry no direction color",
            );
        }
    }

    #[test]
    fn rate_cells_with_non_finite_neighbors_stay_plain() {
        // hit_rate never emits NaN, but the cells must degrade gracefully: a
        // comparison of (or against) a non-finite value has no direction, so
        // those cells stay plain rather than guessing a color.
        let values = [50.0, f64::NAN, 60.0, f64::INFINITY, 40.0];
        let cells = metric_spark_cells(MetricKind::Rate, &values);
        assert_eq!(cells.len(), values.len());
        assert!(
            cells.iter().all(|c| c.fgcolor.is_none()),
            "non-finite comparisons must not produce a direction color",
        );
    }

    #[test]
    fn metric_sparkline_renders_the_same_glyphs_as_the_plain_scale() {
        // Whatever the global color mode, the glyph sequence (ANSI filtered out
        // by keeping only the chars of GLYPHS) must match the plain scale for
        // every kind — coloring may wrap glyphs, never add, drop, or change
        // them. This is what keeps the spark column exactly budget glyphs wide.
        let values = [0.0, 50.0, 25.0, 100.0];
        for kind in [MetricKind::Count, MetricKind::Rate, MetricKind::Size] {
            let spark = metric_sparkline(kind, &values);
            let glyphs: String = spark.chars().filter(|c| GLYPHS.contains(c)).collect();
            assert_eq!(glyphs, plain_row(&values), "glyphs must survive {kind:?}");
        }
    }
}

//! The series that the sparkline of each metric draws, from the snapshots of the
//! history.
//!
//! sccache gives no history: each poll is one snapshot of its counters. The watch
//! view thus keeps the snapshots that it saw in a [`timeseries::History`], which
//! puts them into one bucket for each column of the sparkline. This module reads
//! the [`Stats`] of those buckets. [`metric_series`] turns them into the numbers of
//! one metric: the activity in each bucket for a counter, the hit rate in each
//! bucket for a rate, and the value itself for a size.

use crate::config::{MetricKey, MetricKind};
use crate::stats::Stats;

/// The per-bucket `f64` series for `key` over `buckets` (as produced by
/// [`timeseries::History::bucket_last`]), honoring the `languages` filter for
/// per-language metrics. The output length always equals `buckets.len()`.
///
/// This is the bridge between the raw bucketed [`Stats`] snapshots and the
/// pure [`crate::sparkline::metric_sparkline`] renderer: it turns each
/// `MetricKind`'s cumulative or absolute values into exactly the series the
/// sparkline expects.
/// The shaping rules come straight from the design's "Sparkline semantics" and
/// differ by kind:
///
/// - [`MetricKind::Count`] → the **per-bucket delta** (activity in that slice),
///   computed by [`count_deltas`]. Cumulative counters only ever increase, so
///   the interesting signal is how much each slice added.
/// - [`MetricKind::Rate`] → the **windowed hit rate** per bucket, computed from
///   the same per-bucket hit/miss deltas via [`crate::aggregate::hit_rate`], so
///   a zero-activity slice renders `0.0` (baseline, never `NaN`) and every value
///   is inherently in `0.0..=100.0`.
/// - [`MetricKind::Size`] → the **absolute value** per bucket (not a delta),
///   computed by [`size_absolutes`]: a sample's own value, carried forward
///   across gaps.
///
/// Per-language counters (`cache_hits`/`cache_misses`/`cache_errors`, and the
/// hit/miss inputs to `hit_rate`) are filtered through
/// [`crate::aggregate::lang_sum`] with `languages`; global counters and sizes
/// ignore `languages` entirely.
pub(crate) fn metric_series(
    key: MetricKey,
    buckets: &[Option<&Stats>],
    languages: &[String],
) -> Vec<f64> {
    match key.kind() {
        // Cumulative counters → per-bucket deltas. Extract each bucket's
        // cumulative value (per-language counters route through `lang_sum`;
        // globals read the field directly) and let `count_deltas` do the
        // carry-forward / first-bucket-zero / reset-clamp shaping.
        MetricKind::Count => {
            let cumulatives = count_cumulatives(key, buckets, languages);
            count_deltas(&cumulatives)
        }
        // hit_rate → windowed rate per bucket: the per-bucket hits-delta and
        // misses-delta (shaped exactly like Count), combined via `hit_rate` so a
        // zero-activity slice is 0.0 (baseline, never NaN) and values are 0..=100.
        MetricKind::Rate => {
            let hit_cumulatives =
                lang_cumulatives(buckets, languages, |stats| &stats.stats.cache_hits.counts);
            let miss_cumulatives =
                lang_cumulatives(buckets, languages, |stats| &stats.stats.cache_misses.counts);
            // Keep the hit/miss deltas as `u64` here — feeding them straight into
            // `hit_rate` avoids a lossy `f64 -> u64` round-trip (which clippy's
            // cast lints forbid) and lets `hit_rate` own the 0..=100 / no-NaN
            // contract.
            let hit_deltas = count_deltas_u64(&hit_cumulatives);
            let miss_deltas = count_deltas_u64(&miss_cumulatives);
            hit_deltas
                .iter()
                .zip(miss_deltas.iter())
                .map(|(&hits, &misses)| crate::aggregate::hit_rate(hits, misses))
                .collect()
        }
        // Sizes → absolute value per bucket (not a delta), carried forward.
        MetricKind::Size => size_absolutes(key, buckets),
    }
}

/// Tells if a sparkline of `key` over `buckets` has something to show.
///
/// Only the evictions can have no value in a snapshot. If no bucket holds a count,
/// for example with a remote cache, a flat sparkline says that no eviction occurred,
/// and seescc does not know that.
pub(crate) fn has_values(key: MetricKey, buckets: &[Option<&Stats>]) -> bool {
    key != MetricKey::CacheEvictions
        || buckets
            .iter()
            .flatten()
            .any(|stats| stats.cache_evictions.is_some())
}

/// The per-bucket cumulative value of the `Count` metric `key`, one `Option<u64>`
/// per bucket: `Some(value)` when a sample landed in that slice, `None` for a gap.
///
/// Per-language counters (`cache_hits`/`cache_misses`/`cache_errors`) sum the
/// selected `languages` via [`crate::aggregate::lang_sum`]; every global counter
/// reads its scalar field directly and ignores `languages`. The result feeds
/// [`count_deltas`], which turns these cumulatives into per-slice activity.
fn count_cumulatives(
    key: MetricKey,
    buckets: &[Option<&Stats>],
    languages: &[String],
) -> Vec<Option<u64>> {
    match key {
        MetricKey::CacheHits => {
            lang_cumulatives(buckets, languages, |stats| &stats.stats.cache_hits.counts)
        }
        MetricKey::CacheMisses => {
            lang_cumulatives(buckets, languages, |stats| &stats.stats.cache_misses.counts)
        }
        MetricKey::CacheErrors => {
            lang_cumulatives(buckets, languages, |stats| &stats.stats.cache_errors.counts)
        }
        // A snapshot with no count is the same as no snapshot: the last count
        // stays the baseline of the next one.
        MetricKey::CacheEvictions => buckets
            .iter()
            .map(|bucket| bucket.and_then(|stats| stats.cache_evictions))
            .collect(),
        // Every remaining `Count` key is a global scalar counter: read the field
        // and ignore `languages`. `kind()` guarantees the size/rate keys never
        // reach here, so the catch-all only ever sees globals.
        _ => buckets
            .iter()
            .map(|bucket| bucket.map(|stats| global_count(key, stats)))
            .collect(),
    }
}

/// The cumulative value of a global scalar `Count` counter `key` from one
/// `stats` snapshot.
///
/// Only the global `Count` keys are reachable — per-language and non-`Count`
/// keys are routed elsewhere by [`metric_series`]/[`count_cumulatives`] — so the
/// size, rate, and per-language arms collapse into an unreachable `0`, keeping
/// the match total without inventing values for keys that never arrive.
fn global_count(key: MetricKey, stats: &Stats) -> u64 {
    let counters = &stats.stats;
    match key {
        MetricKey::CompileRequests => counters.compile_requests,
        MetricKey::RequestsExecuted => counters.requests_executed,
        MetricKey::RequestsNotCacheable => counters.requests_not_cacheable,
        MetricKey::RequestsNotCompile => counters.requests_not_compile,
        MetricKey::RequestsUnsupportedCompiler => counters.requests_unsupported_compiler,
        MetricKey::CacheWrites => counters.cache_writes,
        MetricKey::Compilations => counters.compilations,
        MetricKey::CompileFails => counters.compile_fails,
        MetricKey::ForcedRecaches => counters.forced_recaches,
        // Unreachable for global `Count` keys; per-language counters, the
        // evictions, sizes, and the rate are handled before `global_count` is ever
        // called.
        MetricKey::CacheHits
        | MetricKey::CacheMisses
        | MetricKey::CacheErrors
        | MetricKey::HitRate
        | MetricKey::CacheEvictions
        | MetricKey::CacheSize
        | MetricKey::MaxCacheSize => 0,
    }
}

/// The per-bucket cumulative of a per-language counter map, filtered by
/// `languages`.
///
/// `select` picks the relevant `HashMap<String, u64>` out of each sample (e.g.
/// `cache_hits.counts`); [`crate::aggregate::lang_sum`] then sums the selected
/// languages (an empty `languages` sums all). A `None` bucket stays `None` so the
/// gap propagates into the delta engine as "no sample landed here".
fn lang_cumulatives(
    buckets: &[Option<&Stats>],
    languages: &[String],
    select: impl Fn(&Stats) -> &std::collections::HashMap<String, u64>,
) -> Vec<Option<u64>> {
    buckets
        .iter()
        .map(|bucket| bucket.map(|stats| crate::aggregate::lang_sum(select(stats), languages)))
        .collect()
}

/// Turn a per-bucket cumulative series into the per-bucket *delta* series the
/// sparkline draws — the activity that occurred within each time slice.
///
/// The shaping rules (from the design's "Sparkline semantics") are:
///
/// - **Carry-forward across gaps.** A `None` bucket means no sample landed in
///   that slice, so the cumulative is unchanged and the delta is `0.0`. The
///   previously-seen cumulative is carried forward to the next observed sample.
/// - **Leading gap and first sample are baseline.** Buckets before the first
///   observed sample are `0.0` (no data yet). The first observed bucket is *also*
///   `0.0`: its cumulative includes everything since sccache started, and
///   sparking that as a delta would draw a giant spurious launch spike.
/// - **Reset clamping.** A cumulative *drop* (a mid-run `sccache --zero-stats`)
///   would make the raw delta negative; [`u64::saturating_sub`] clamps it to
///   `0.0` and the carried baseline becomes the new, lower value, so history
///   continues from there and a later increase shows its true delta.
///
/// The output length always equals `cumulatives.len()`.
///
/// This is the `f64` face of [`count_deltas_u64`] used directly by `Count`
/// metrics; the `Rate` path consumes the `u64` deltas instead, so the two share
/// one definition of the shaping rules.
fn count_deltas(cumulatives: &[Option<u64>]) -> Vec<f64> {
    count_deltas_u64(cumulatives)
        .into_iter()
        .map(|delta| delta as f64)
        .collect()
}

/// The integer per-bucket deltas backing [`count_deltas`] — identical shaping
/// (carry-forward, first-bucket-zero, reset clamping), but kept as `u64` so the
/// `hit_rate` path can consume them without a lossy `f64 -> u64` round-trip.
///
/// The output length always equals `cumulatives.len()`.
fn count_deltas_u64(cumulatives: &[Option<u64>]) -> Vec<u64> {
    // The most recent cumulative actually observed, or `None` until the first
    // sample appears. While it is `None` every bucket is baseline `0` (no data to
    // diff against); once set, each new sample's delta is measured against it.
    let mut previous: Option<u64> = None;
    cumulatives
        .iter()
        .map(|cumulative| match (*cumulative, previous) {
            // No sample in this slice → cumulative unchanged → zero activity. The
            // carried baseline is untouched so the next real sample diffs against
            // the last observed value, not against this gap.
            (None, _) => 0,
            // First observed sample: establish the baseline but emit 0 — its
            // cumulative is the all-time total, not this slice's activity.
            (Some(current), None) => {
                previous = Some(current);
                0
            }
            // A subsequent sample: the delta is `current - baseline`, clamped to
            // 0 on a reset (a drop). Either way the baseline advances to `current`
            // so post-reset history continues from the new floor.
            (Some(current), Some(baseline)) => {
                let delta = current.saturating_sub(baseline);
                previous = Some(current);
                delta
            }
        })
        .collect()
}

/// The per-bucket *absolute* value series for a `Size` metric `key`, carried
/// forward across gaps.
///
/// Sizes (`cache_size`, `max_cache_size`) are not cumulative counters, so they
/// spark their literal value, not a delta. A bucket with a sample contributes
/// that sample's size; a `None` bucket carries the previously-observed size
/// forward (the cache hasn't changed in that idle slice); buckets before the
/// first sample are `0.0` (no data yet). The output length always equals
/// `buckets.len()`.
fn size_absolutes(key: MetricKey, buckets: &[Option<&Stats>]) -> Vec<f64> {
    // The most recent size observed, carried into later gap buckets. `0` until the
    // first sample, matching the "no data yet → baseline" rule for the leading run
    // of `None`s.
    let mut last: u64 = 0;
    buckets
        .iter()
        .map(|bucket| {
            if let Some(stats) = bucket {
                last = size_value(key, stats);
            }
            last as f64
        })
        .collect()
}

/// The absolute byte value of the `Size` metric `key` from one `stats` snapshot.
///
/// Only the two size keys are reachable here ([`metric_series`] dispatches on
/// [`MetricKind::Size`]); any other key collapses to `0`, keeping the match total
/// without inventing a size for a non-size metric.
fn size_value(key: MetricKey, stats: &Stats) -> u64 {
    match key {
        MetricKey::CacheSize => stats.cache_size,
        MetricKey::MaxCacheSize => stats.max_cache_size,
        // Unreachable: only `MetricKind::Size` keys reach `size_absolutes`.
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The float epsilon used by series assertions involving rate math. Counter
    /// deltas and sizes are exact integers stored as `f64`, but `hit_rate` does a
    /// real division, so its expectations carry this tolerance.
    const EPSILON: f64 = 1e-9;

    /// A `Stats` whose only meaningful field is a global counter
    /// (`compile_requests`), tagged with `value`. Used to distinguish buckets of
    /// a global Count metric by giving each its own cumulative value.
    fn global_counter(value: u64) -> Stats {
        let mut stats = Stats::default();
        stats.stats.compile_requests = value;
        stats
    }

    /// A `Stats` whose `cache_hits`/`cache_misses` per-language maps are set from
    /// the supplied `(lang, hits, misses)` triples. Everything else is default.
    /// Used to craft per-language hit/miss cumulatives for windowed-rate and
    /// language-filter tests.
    fn lang_hits_misses(entries: &[(&str, u64, u64)]) -> Stats {
        let mut stats = Stats::default();
        for &(lang, hits, misses) in entries {
            stats.stats.cache_hits.counts.insert(lang.to_string(), hits);
            stats
                .stats
                .cache_misses
                .counts
                .insert(lang.to_string(), misses);
        }
        stats
    }

    /// A `Stats` whose top-level `cache_size` is `value`. Used to drive the
    /// absolute-value Size series.
    fn sized(value: u64) -> Stats {
        Stats {
            cache_size: value,
            ..Default::default()
        }
    }

    /// Assert two `f64` series are equal element-wise within [`EPSILON`], with a
    /// length check first so a length mismatch fails loudly rather than panicking
    /// on a zip.
    fn assert_series_eq(actual: &[f64], expected: &[f64]) {
        assert_eq!(
            actual.len(),
            expected.len(),
            "series length mismatch: {actual:?} vs {expected:?}",
        );
        for (i, (a, e)) in actual.iter().zip(expected.iter()).enumerate() {
            assert!(
                (a - e).abs() < EPSILON,
                "series[{i}] = {a}, expected {e} (full: {actual:?} vs {expected:?})",
            );
        }
    }

    #[test]
    fn count_series_is_per_bucket_deltas_with_carry_forward() {
        // Cumulative counter values [None, 10, 15, None, 18] over five buckets.
        // The first OBSERVED bucket (10) deltas to 0 — its cumulative includes
        // everything since launch, so sparking it as a delta would draw a giant
        // spurious spike. 15 - 10 = 5. The None carries the previous cumulative
        // (15) forward unchanged → delta 0. 18 - 15 = 3. The leading None is
        // before any sample → baseline 0.
        let b1 = global_counter(10);
        let b2 = global_counter(15);
        let b4 = global_counter(18);
        let buckets = vec![None, Some(&b1), Some(&b2), None, Some(&b4)];

        let series = metric_series(MetricKey::CompileRequests, &buckets, &[]);
        assert_series_eq(&series, &[0.0, 0.0, 5.0, 0.0, 3.0]);
    }

    #[test]
    fn count_series_clamps_negative_deltas_on_reset() {
        // A mid-run `sccache --zero-stats` makes the cumulative DROP: [100, 40,
        // 45]. The first observed bucket (100) is 0. 40 - 100 would be negative —
        // clamp to 0 (saturating_sub) and continue history from the new lower
        // baseline (40). 45 - 40 = 5: the later real increase shows its true
        // delta, proving the baseline reset rather than staying at 100.
        let b0 = global_counter(100);
        let b1 = global_counter(40);
        let b2 = global_counter(45);
        let buckets = vec![Some(&b0), Some(&b1), Some(&b2)];

        let series = metric_series(MetricKey::CompileRequests, &buckets, &[]);
        assert_series_eq(&series, &[0.0, 0.0, 5.0]);
    }

    #[test]
    fn rate_series_is_windowed_hit_rate_per_bucket_never_nan() {
        // hit_rate sparks the WINDOWED rate: per bucket, hits-delta and
        // misses-delta computed exactly like Count, then hit_rate(h, m).
        // Cumulatives so each bucket's delta is what we want to test:
        //   b0: (10, 10)  — first observed, deltas are 0/0 → hit_rate(0,0) = 0.0
        //   b1: (15, 25)  — +5 hits, +15 misses... but we want +5/+5 → use (15,15)
        // Recompute deliberately: choose cumulatives so the deltas are the
        // crafted (hits_delta, misses_delta) pairs:
        //   b0 = (10, 10):  first observed → 0/0  → 0.0
        //   b1 = (15, 15):  +5 / +5        → 50.0
        //   b2 = (15, 15):  +0 / +0        → 0.0  (zero-activity slice, baseline)
        //   b3 = (25, 15):  +10 / +0       → 100.0 (all-hits slice)
        let b0 = lang_hits_misses(&[("Rust", 10, 10)]);
        let b1 = lang_hits_misses(&[("Rust", 15, 15)]);
        let b2 = lang_hits_misses(&[("Rust", 15, 15)]);
        let b3 = lang_hits_misses(&[("Rust", 25, 15)]);
        let buckets = vec![Some(&b0), Some(&b1), Some(&b2), Some(&b3)];

        let series = metric_series(MetricKey::HitRate, &buckets, &[]);
        assert_series_eq(&series, &[0.0, 50.0, 0.0, 100.0]);
        assert!(
            series.iter().all(|v| !v.is_nan()),
            "no rate bucket may be NaN, got {series:?}",
        );
    }

    #[test]
    fn rate_series_respects_languages_filter() {
        // Two languages with different per-bucket deltas. Cumulatives:
        //   b0: Rust (10,10), C/C++ (10,10)  — first observed → all deltas 0
        //   b1: Rust (20,10), C/C++ (10,20)  — Rust +10h/+0m, C/C++ +0h/+10m
        // Rust-only window: hit_rate(10, 0) = 100.0.
        // All-languages window: hits_delta = 10 (Rust) + 0 (C/C++) = 10,
        //   misses_delta = 0 (Rust) + 10 (C/C++) = 10 → hit_rate(10, 10) = 50.0.
        // The two filters MUST give different rates for the same buckets.
        let b0 = lang_hits_misses(&[("Rust", 10, 10), ("C/C++", 10, 10)]);
        let b1 = lang_hits_misses(&[("Rust", 20, 10), ("C/C++", 10, 20)]);
        let buckets = vec![Some(&b0), Some(&b1)];

        let rust_only = metric_series(MetricKey::HitRate, &buckets, &["Rust".to_string()]);
        let all_langs = metric_series(MetricKey::HitRate, &buckets, &[]);

        assert_series_eq(&rust_only, &[0.0, 100.0]);
        assert_series_eq(&all_langs, &[0.0, 50.0]);
        assert!(
            (rust_only[1] - all_langs[1]).abs() > EPSILON,
            "the language filter must change the windowed rate: {rust_only:?} vs {all_langs:?}",
        );
    }

    #[test]
    fn count_series_per_language_respects_languages_global_ignores_it() {
        // Per-language cache_hits cumulatives: Rust climbs by 5/bucket while
        // C/C++ climbs by 100/bucket.
        //   b0: Rust 10, C/C++ 1000  — first observed → 0
        //   b1: Rust 15, C/C++ 1100  — Rust +5, C/C++ +100, all +105
        // Rust-only delta = 5; all-languages delta = 105. The filter MUST change
        // a per-language counter's series.
        let b0 = lang_hits_misses(&[("Rust", 10, 0), ("C/C++", 1000, 0)]);
        let b1 = lang_hits_misses(&[("Rust", 15, 0), ("C/C++", 1100, 0)]);
        let buckets = vec![Some(&b0), Some(&b1)];

        let rust_only = metric_series(MetricKey::CacheHits, &buckets, &["Rust".to_string()]);
        let all_langs = metric_series(MetricKey::CacheHits, &buckets, &[]);
        assert_series_eq(&rust_only, &[0.0, 5.0]);
        assert_series_eq(&all_langs, &[0.0, 105.0]);

        // A global counter ignores `languages`: the per-bucket delta is identical
        // whether a filter is supplied or not.
        let g0 = global_counter(10);
        let g1 = global_counter(15);
        let globals = vec![Some(&g0), Some(&g1)];
        let global_filtered =
            metric_series(MetricKey::CompileRequests, &globals, &["Rust".to_string()]);
        let global_unfiltered = metric_series(MetricKey::CompileRequests, &globals, &[]);
        assert_series_eq(&global_filtered, &[0.0, 5.0]);
        assert_series_eq(&global_unfiltered, &[0.0, 5.0]);
    }

    #[test]
    fn size_series_is_absolute_values_with_carry_forward() {
        // Size sparks the ABSOLUTE value per bucket, not a delta. A None bucket
        // carries the previous value forward; a leading None is 0 (no data yet).
        // [None, 100, 100(carried), 250, 250(carried)].
        let b1 = sized(100);
        let b3 = sized(250);
        let buckets = vec![None, Some(&b1), None, Some(&b3), None];

        let series = metric_series(MetricKey::CacheSize, &buckets, &[]);
        assert_series_eq(&series, &[0.0, 100.0, 100.0, 250.0, 250.0]);
    }

    #[test]
    fn all_none_buckets_are_all_zeros_and_empty_is_empty() {
        // Every kind: a row of None buckets (nothing observed yet) must yield all
        // zeros with the length preserved, and an empty buckets slice must yield
        // an empty vec.
        let all_none: Vec<Option<&Stats>> = vec![None, None, None];
        for key in [
            MetricKey::CompileRequests, // Count
            MetricKey::HitRate,         // Rate
            MetricKey::CacheSize,       // Size
        ] {
            let series = metric_series(key, &all_none, &[]);
            assert_series_eq(&series, &[0.0, 0.0, 0.0]);

            let empty = metric_series(key, &[], &[]);
            assert!(
                empty.is_empty(),
                "an empty buckets slice must yield an empty series for {key:?}, got {empty:?}",
            );
        }
    }
}

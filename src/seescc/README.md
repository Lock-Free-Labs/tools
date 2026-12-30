# seescc (sccache stats viewer)

- Self-refreshing terminal viewer for [sccache](https://github.com/mozilla/sccache) statistics —
  no `viddy`/`watch` wrapper needed. Polls `sccache --show-stats --stats-format=json` on a timer
  (default 1s) and draws a compact, Rust-focused table with Unicode sparklines (`▁▂▃▄▅▆▇` —
  capped below the full block so adjacent rows never visually merge) showing recent activity per
  metric over a configurable history window (default 15m). Counters spark per-bucket deltas, hit
  rate sparks the windowed rate with each bar colored green or red by whether the rate rose or
  fell in that slice, and a mid-run `sccache --zero-stats` never draws a spurious spike. Quit
  with `q`, `Esc`, or Ctrl-C.
  `--one-shot` renders a single frame for scripting (implied when stdout is not a TTY);
  `--one-shot --format json` emits the selected metrics as a JSON object for `jq`. Configure via
  `~/.config/seescc/config.toml` (`--write-default-config` scaffolds an annotated one):
  `poll_interval`/`window` (a whole number above 0 and a unit: `ms`, `s`, `m`, `h`, or `d`, for
  example `500ms`, `15m`, or `2d`), `languages` (per-language metrics filtered to these; `[]`
  sums all), and `metrics` rows in display order with optional `label` and `spark`. Metric
  keys: per-language `cache_hits`, `cache_misses`, `cache_errors`,
  `hit_rate`; global `compile_requests`, `requests_executed`, `requests_not_cacheable`,
  `requests_not_compile`, `requests_unsupported_compiler`, `cache_writes`, `compilations`,
  `compile_fails`, `forced_recaches`, `cache_evictions`, `cache_size`, `max_cache_size` (an
  unknown key errors with the full catalog). A transient poll failure shows an error banner and
  keeps the last good numbers on screen.
- `cache_evictions` is the count of the entries that sccache removed from a full local cache. A
  full cache drops an old entry for each new one, and the hit rate can then go down with no other
  sign. The row is off by default. `--write-default-config` writes it as a comment, thus remove
  the `#` to show it. sccache does not give this count, thus seescc calculates it: the new
  `cache_writes`, minus the new `forced_recaches`, minus the increase of the entry files on the
  disk. This method has limits:
  - The count starts at 0 when seescc starts, and again when the sccache server starts again or a
    person runs `sccache --zero-stats`. seescc sees this only when a counter of sccache is lower
    than at the last poll. Polls that are far apart can miss it, and the count is then too low.
  - It needs a cache directory on this machine. With a remote cache (S3, Redis, GHA), or with a
    cache location that seescc does not know, the row shows `-` and no sparkline.
  - It needs the live view. One poll is not sufficient, thus `--one-shot` shows `-`, and
    `--format json` gives `null`.
  - seescc counts the files on a thread of its own, at the first poll that comes 10 seconds or more
    after the end of the last count. An eviction thus appears some seconds late, or up to one
    `poll_interval` late when that is longer. The 10 seconds do not apply when the count starts at
    0 again.
  - It is an estimate. A build that writes during a count can make it too low by some entries. A
    write that replaces an entry with no forced recache makes it too high, and so does a forced
    recache whose write takes longer than the whole first count.
  - Each forced recache of an entry that is not in the cache hides one eviction. A build of new
    sources with `SCCACHE_RECACHE=1` thus makes the count too low.
  - A cache file that a person deletes counts as an eviction.
  - It leaves out `preprocessor/`, which is a second cache with a limit of its own.
- To install: `cargo install --git https://github.com/timmattison/tools seescc`

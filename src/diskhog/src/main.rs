use std::cmp::Reverse;
use std::collections::HashMap;
use std::io;
use std::time::{Duration, Instant};

use anyhow::Result;
use buildinfo::version_string;
use clap::Parser;
use crossterm::event::{self, Event, KeyCode, KeyModifiers};
use ratatui::{backend::CrosstermBackend, Terminal};

mod collector;
mod model;
mod ui;

use collector::bandwidth::BandwidthCollector;
use collector::iops::IOPSCollector;
use model::{BytesPerSec, OpsPerSec, ProcessIOStats};
use ui::{AppState, IopsMode};

/// The shortest refresh interval. A shorter one makes the loop collect and
/// redraw with almost no pause.
const MIN_REFRESH: Duration = Duration::from_millis(100);

/// The longest refresh interval.
const MAX_REFRESH: Duration = Duration::from_secs(60);

/// Refuses a refresh interval above [`MAX_REFRESH`].
///
/// `durations::parse_seconds` holds the grammar and the minimum of the flag, but
/// it has no maximum.
fn at_most_the_maximum(refresh: Duration) -> Result<Duration, String> {
    if refresh > MAX_REFRESH {
        return Err(format!(
            "the refresh interval must be at most {} seconds",
            MAX_REFRESH.as_secs()
        ));
    }
    Ok(refresh)
}

#[derive(Parser)]
#[command(
    name = "diskhog",
    version = version_string!(),
    about = "Show per-process disk I/O usage on macOS",
    long_about = "diskhog displays per-process disk bandwidth and IOPS in a continuously updating terminal UI.\n\nBandwidth monitoring works without root. IOPS monitoring requires running with sudo."
)]
struct Args {
    /// Refresh interval in seconds (supports decimals, e.g., 0.5). Range: 0.1-60.
    #[arg(
        short,
        long,
        default_value = "1.0",
        value_parser = |text: &str| durations::parse_seconds(text, MIN_REFRESH)
            .map_err(|error| error.to_string())
            .and_then(at_most_the_maximum),
    )]
    refresh: Duration,

    /// Number of processes to show per pane
    #[arg(short = 'n', long, default_value = "10")]
    count: usize,

    /// Only show bandwidth, skip IOPS even with sudo
    #[arg(short, long)]
    bandwidth_only: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    // Determine IOPS mode based on root status and flags
    let is_root = IOPSCollector::is_root();
    let iops_mode = if args.bandwidth_only {
        IopsMode::DisabledByFlag
    } else if is_root {
        IopsMode::Enabled
    } else {
        IopsMode::DisabledNoRoot
    };

    if iops_mode == IopsMode::DisabledNoRoot {
        eprintln!("Note: Running without sudo - only bandwidth data will be shown.");
        eprintln!("Run with sudo to enable IOPS monitoring.\n");
    }

    // Set up terminal. The session restores it on every exit, a panic included.
    let mut session = altscreen::RatatuiSession::enter(altscreen::Options::default())?;

    // Run the app
    let result = run_app(session.terminal(), args, iops_mode).await;

    // Restore terminal
    drop(session);

    // Now that terminal is restored, log any shutdown errors
    let shutdown_error = result?;
    if let Some(error_msg) = shutdown_error {
        eprintln!("{error_msg}");
    }

    Ok(())
}

/// Runs the main application loop.
///
/// Returns `Ok(Some(error_message))` if a shutdown error occurred that should be logged
/// after the terminal is restored. Returns `Ok(None)` on clean shutdown.
async fn run_app(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    args: Args,
    iops_mode: IopsMode,
) -> Result<Option<String>> {
    let tick_rate = args.refresh;

    // Initialize collectors
    let mut bandwidth_collector = BandwidthCollector::new();

    // IOPS collector (only if enabled)
    let iops_collector = if iops_mode.is_enabled() {
        let mut collector = IOPSCollector::new();
        collector.start().await?;
        Some(collector)
    } else {
        None
    };

    // App state
    let mut state = AppState::new(args.count, iops_mode);

    // Establish baseline readings for bandwidth calculation.
    // Without priming, the first collect() would report cumulative totals as rates.
    bandwidth_collector.prime();

    // Track actual elapsed time for accurate rate calculation.
    // Initialize this BEFORE the sleep so the first iteration correctly measures
    // the full interval (sleep time + any overhead). This prevents inflated rates
    // that would occur if we only measured from after the sleep completes.
    let mut last_collection = Instant::now();

    // Wait for the first tick interval before starting the main loop.
    // This ensures the first displayed rates are based on a full interval,
    // not the tiny amount of time between priming and the first loop iteration.
    tokio::time::sleep(tick_rate).await;

    loop {
        // Calculate actual elapsed time since last collection
        let elapsed = last_collection.elapsed();
        last_collection = Instant::now();

        // Collect bandwidth data using actual elapsed time
        state.bandwidth_stats = bandwidth_collector.collect(elapsed);

        // Collect IOPS data if available
        if let Some(ref iops_collector) = iops_collector {
            // Check for parser errors
            if iops_collector.has_parser_error() {
                state.iops_error = true;
            }

            let iops_data = iops_collector.snapshot_and_reset();

            // Convert to ProcessIOStats using elapsed time for rate calculation.
            // Reuse the bandwidth_collector for process name lookups to avoid
            // creating a duplicate System instance.
            state.iops_stats = Some(convert_iops_to_stats(
                &iops_data,
                &bandwidth_collector,
                elapsed,
            ));
        }

        // Render
        terminal.draw(|f| ui::render(f, &state))?;

        // Handle input with timeout
        if event::poll(tick_rate)? {
            if let Event::Key(key) = event::read()? {
                match key.code {
                    KeyCode::Char('q') => break,
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                    KeyCode::Esc => break,
                    _ => {}
                }
            }
        }
    }

    // Stop IOPS collector and collect any shutdown errors.
    // Combine parser errors (if any) with shutdown errors for complete diagnostics.
    let shutdown_error = if let Some(mut collector) = iops_collector {
        let parser_error = collector.parser_error_message();
        let stop_error = collector.stop().await;

        // Combine errors if both exist, otherwise return whichever is present
        match (parser_error, stop_error) {
            (Some(p), Some(s)) => Some(format!("{p}\n{s}")),
            (Some(p), None) => Some(p),
            (None, Some(s)) => Some(s),
            (None, None) => None,
        }
    } else {
        None
    };

    Ok(shutdown_error)
}

/// Converts IOPS counter data to `ProcessIOStats`.
///
/// The `elapsed` parameter specifies the actual time since the last collection,
/// used to calculate accurate ops-per-second rates.
///
/// Uses the `bandwidth_collector` for process name lookups since it already
/// maintains a `System` instance with the process list refreshed.
fn convert_iops_to_stats(
    iops_data: &HashMap<u32, model::IOPSCounter>,
    bandwidth_collector: &BandwidthCollector,
    elapsed: Duration,
) -> Vec<ProcessIOStats> {
    let mut stats: Vec<ProcessIOStats> = iops_data
        .iter()
        .filter(|(_, counter)| counter.total() > 0)
        .map(|(pid, counter)| {
            // Look up process name using the shared collector
            let name = bandwidth_collector.lookup_process_name(*pid);

            // Convert raw counts to rates using actual elapsed time
            let read_ops_rate = OpsPerSec::from_ops_and_duration(counter.read_ops, elapsed);
            let write_ops_rate = OpsPerSec::from_ops_and_duration(counter.write_ops, elapsed);

            // Note: Bandwidth fields are set to zero because fs_usage only provides
            // operation counts, not byte counts. The IOPS pane displays read_ops_per_sec
            // and write_ops_per_sec, ignoring the bandwidth fields. This is a deliberate
            // design choice to reuse ProcessIOStats for both bandwidth-only and IOPS-only
            // display, rather than creating separate types.
            ProcessIOStats {
                pid: *pid,
                name,
                read_bytes_per_sec: BytesPerSec(0),
                write_bytes_per_sec: BytesPerSec(0),
                read_ops_per_sec: Some(read_ops_rate),
                write_ops_per_sec: Some(write_ops_rate),
            }
        })
        .collect();

    // Sort by total IOPS, descending.
    // Note: total_iops() should always return Some because we set both read_ops_per_sec
    // and write_ops_per_sec to Some above. Using unwrap_or(0) as defensive fallback
    // ensures we never panic in the sort, even if the invariant were violated.
    stats.sort_by_key(|s| Reverse(s.total_iops().unwrap_or(OpsPerSec(0))));

    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads a command line that gives `text` to `--refresh`.
    fn args_with_refresh(text: &str) -> Result<Args, clap::Error> {
        Args::try_parse_from(["diskhog", &format!("--refresh={text}")])
    }

    /// Asserts that `--refresh` takes `text` as `expected`.
    fn assert_takes(text: &str, expected: Duration) {
        let args = args_with_refresh(text).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(args.refresh, expected, "{text}");
    }

    /// The message of the refusal of `text`.
    fn refusal_of(text: &str) -> String {
        match args_with_refresh(text) {
            Ok(args) => panic!("{text:?} must be refused, but it gives {:?}", args.refresh),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn test_refresh_takes_a_decimal_number_of_seconds() {
        assert_takes("1.0", Duration::from_secs(1));
        assert_takes("0.5", Duration::from_millis(500));
        assert_takes("30.5", Duration::from_millis(30_500));
    }

    #[test]
    fn test_refresh_is_one_second_by_default() {
        let args = Args::try_parse_from(["diskhog"]).expect("no flag is necessary");
        assert_eq!(args.refresh, Duration::from_secs(1));
    }

    #[test]
    fn test_refresh_takes_the_minimum_and_the_maximum() {
        assert_takes("0.1", Duration::from_millis(100));
        assert_takes("60", Duration::from_secs(60));
    }

    #[test]
    fn test_refresh_refuses_a_value_below_the_minimum() {
        for text in ["0.09", "0.05", "0", "-1"] {
            let message = refusal_of(text);
            assert!(
                message.contains("below the minimum of 0.1 seconds"),
                "{message}"
            );
        }
    }

    #[test]
    fn test_refresh_refuses_a_value_above_the_maximum() {
        for text in ["60.1", "100"] {
            let message = refusal_of(text);
            assert!(message.contains("at most 60 seconds"), "{message}");
        }
    }

    #[test]
    fn test_refresh_refuses_a_value_that_is_not_a_finite_number() {
        for text in ["", "abc", "NaN", "inf"] {
            let message = refusal_of(text);
            assert!(message.contains("write a number of seconds"), "{message}");
        }
    }

    #[test]
    fn test_version_string_format() {
        // Verify version string follows the expected format: "X.Y.Z (hash, status)"
        // This test ensures buildinfo is properly configured and the version
        // macro produces the expected output format.
        let version = version_string!();

        // Should contain a version number (e.g., "0.1.0")
        assert!(
            version.contains('.'),
            "Version string should contain version number with dots: {version}"
        );

        // Should contain parentheses with git info
        assert!(
            version.contains('(') && version.contains(')'),
            "Version string should contain git info in parentheses: {version}"
        );

        // Should contain either "clean" or "dirty" status. Only a release build
        // reads git, and each other build has the dev stamp.
        assert!(
            ["clean", "dirty", "(dev, unknown)"]
                .iter()
                .any(|state| version.contains(state)),
            "Version string should contain clean/dirty status, or the dev stamp: {version}"
        );
    }

    #[test]
    fn test_convert_iops_to_stats_always_has_total_iops() {
        // This test verifies the invariant that convert_iops_to_stats always produces
        // ProcessIOStats with both read_ops_per_sec and write_ops_per_sec set to Some,
        // ensuring total_iops() will never return None.
        //
        // This invariant is relied upon by the sorting code which uses .expect().

        use model::IOPSCounter;

        let bandwidth_collector = BandwidthCollector::new();
        let elapsed = Duration::from_secs(1);

        // Create test IOPS data with various values
        let mut iops_data = HashMap::new();
        iops_data.insert(
            1001,
            IOPSCounter {
                read_ops: 100,
                write_ops: 50,
            },
        );
        iops_data.insert(
            1002,
            IOPSCounter {
                read_ops: 0,
                write_ops: 200,
            },
        );
        iops_data.insert(
            1003,
            IOPSCounter {
                read_ops: 300,
                write_ops: 0,
            },
        );

        let stats = convert_iops_to_stats(&iops_data, &bandwidth_collector, elapsed);

        // Verify all stats have total_iops() returning Some
        for stat in &stats {
            assert!(
                stat.total_iops().is_some(),
                "ProcessIOStats from convert_iops_to_stats must always have total_iops() == Some, \
                 but PID {} has None",
                stat.pid
            );
            // Also verify the individual fields are Some
            assert!(
                stat.read_ops_per_sec.is_some(),
                "read_ops_per_sec must be Some for PID {}",
                stat.pid
            );
            assert!(
                stat.write_ops_per_sec.is_some(),
                "write_ops_per_sec must be Some for PID {}",
                stat.pid
            );
        }

        // Verify we got all 3 entries (none filtered out due to zero total)
        assert_eq!(stats.len(), 3);
    }

    #[test]
    fn test_convert_iops_to_stats_filters_zero_total() {
        // Verify that entries with zero total IOPS are filtered out
        use model::IOPSCounter;

        let bandwidth_collector = BandwidthCollector::new();
        let elapsed = Duration::from_secs(1);

        let mut iops_data = HashMap::new();
        iops_data.insert(
            1001,
            IOPSCounter {
                read_ops: 100,
                write_ops: 50,
            },
        );
        // This entry has zero total and should be filtered
        iops_data.insert(
            1002,
            IOPSCounter {
                read_ops: 0,
                write_ops: 0,
            },
        );

        let stats = convert_iops_to_stats(&iops_data, &bandwidth_collector, elapsed);

        // Should only have one entry (the non-zero one)
        assert_eq!(stats.len(), 1);
        assert_eq!(stats[0].pid, 1001);
    }

    #[test]
    fn test_convert_iops_to_stats_sorted_by_total_descending() {
        // Verify that stats are sorted by total IOPS in descending order
        use model::IOPSCounter;

        let bandwidth_collector = BandwidthCollector::new();
        let elapsed = Duration::from_secs(1);

        let mut iops_data = HashMap::new();
        // Total: 50
        iops_data.insert(
            1001,
            IOPSCounter {
                read_ops: 30,
                write_ops: 20,
            },
        );
        // Total: 300 (should be first)
        iops_data.insert(
            1002,
            IOPSCounter {
                read_ops: 200,
                write_ops: 100,
            },
        );
        // Total: 100 (should be second)
        iops_data.insert(
            1003,
            IOPSCounter {
                read_ops: 60,
                write_ops: 40,
            },
        );

        let stats = convert_iops_to_stats(&iops_data, &bandwidth_collector, elapsed);

        assert_eq!(stats.len(), 3);
        // Verify descending order by total IOPS
        assert_eq!(stats[0].pid, 1002); // 300 total
        assert_eq!(stats[1].pid, 1003); // 100 total
        assert_eq!(stats[2].pid, 1001); // 50 total
    }
}

//! The integration tests of `seessd`, in one binary.
//!
//! No test reads a real NVMe disk, because a run as root then sends a command to it. Each
//! test here thus ends before `seessd` opens a device.

#![forbid(unsafe_code)]
#![deny(clippy::print_stdout, clippy::print_stderr)]
#![deny(clippy::indexing_slicing)]

use std::process::Output;

/// Runs `seessd` with `arguments` and gives its output.
fn seessd(arguments: &[&str]) -> Output {
    childenv::fixture_command(env!("CARGO_BIN_EXE_seessd"))
        .args(arguments)
        .output()
        .expect("seessd starts")
}

/// The text of one output stream, without color. The check list sets
/// `CLICOLOR_FORCE=1`, thus clap colors its errors in a pipe too.
fn plain(stream: &[u8]) -> String {
    testcolor::strip_ansi(&String::from_utf8_lossy(stream))
}

/// The error text of the usage error of `arguments`.
fn usage_error(arguments: &[&str]) -> String {
    let output = seessd(arguments);
    let error = plain(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{error}");
    assert!(output.stdout.is_empty());
    assert!(error.contains("Usage: seessd"), "{error}");
    error
}

#[test]
fn an_interval_below_the_minimum_is_a_usage_error() {
    let output = seessd(&["--interval", "100ms"]);
    let error = plain(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{error}");
    assert!(error.contains("below the minimum of 250ms"), "{error}");
    assert!(output.stdout.is_empty());
}

#[test]
fn a_window_shorter_than_10_intervals_is_a_usage_error() {
    let error = usage_error(&["--window", "9s"]);
    assert!(
        error.contains("the window 9s is shorter than 10 intervals of 1s"),
        "{error}"
    );
}

/// The host of the test can have no NVMe disk, thus the test reads only the fact.
#[cfg(target_os = "linux")]
#[test]
fn an_unknown_disk_is_a_usage_error() {
    let error = usage_error(&["no-such-disk"]);
    assert!(
        error.contains("this host has no NVMe disk `no-such-disk`"),
        "{error}"
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn seessd_says_that_it_needs_linux() {
    let output = seessd(&[]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        plain(&output.stderr),
        format!(
            "seessd needs Linux: it reads {} and asks the NVMe driver of Linux.\n",
            blockdev::PATH
        )
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn the_version_names_the_tool() {
    for flag in ["-V", "--version"] {
        let output = seessd(&[flag]);
        assert!(output.status.success());
        let start = format!("seessd {} (", env!("CARGO_PKG_VERSION"));
        let text = plain(&output.stdout);
        assert!(text.starts_with(&start), "{text}");
    }
}

//! The parts of the command line that are the same on each platform.

use crate::support::{dca, plain};

#[test]
fn an_interval_below_the_minimum_is_a_usage_error() {
    let output = dca(&["--interval", "100ms"]);
    let error = plain(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{error}");
    assert!(error.contains("below the minimum of 250ms"), "{error}");
    assert!(output.stdout.is_empty());
}

#[test]
fn a_window_shorter_than_10_intervals_is_a_usage_error() {
    let output = dca(&["--window", "9s"]);
    let error = plain(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{error}");
    assert!(
        error.contains("the window 9s is shorter than 10 intervals of 1s"),
        "{error}"
    );
    assert!(error.contains("Usage: dca"), "{error}");
    assert!(output.stdout.is_empty());
}

#[test]
fn an_unknown_format_is_a_usage_error() {
    let output = dca(&["--format", "xml"]);
    let error = plain(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{error}");
    assert!(error.contains("[possible values: human, json]"), "{error}");
}

#[test]
fn the_version_names_the_tool() {
    for flag in ["-V", "--version"] {
        let output = dca(&[flag]);
        assert!(output.status.success());
        let start = format!("dca {} (", env!("CARGO_PKG_VERSION"));
        let text = plain(&output.stdout);
        assert!(text.starts_with(&start), "{text}");
    }
}

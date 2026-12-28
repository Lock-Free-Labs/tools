//! Tests of the run in a background process group that
//! `gitscratch::testing::background` gives a test.
//!
//! A test of a child that must not suspend the job of a person is only as good
//! as this helper. A helper whose body has no terminal, or whose body is in the
//! foreground, never sees a stop, and each test on it then passes.

#![cfg(unix)]

use std::fs::File;
use std::io::Read;

use gitscratch::testing::background::{run_in_background, Ended};

/// The text of the panic of the body that fails.
const FAILURE: &str = "the body of this test fails on purpose";

/// The exit status of a test binary whose test failed.
const TEST_FAILED: i32 = 101;

/// The kernel suspends a background process group that reads its terminal. This
/// stop proves that the body has a terminal, that its group is not in the
/// foreground, and that the helper reports a stop.
#[test]
fn a_body_that_reads_the_terminal_is_stopped() {
    let Some(run) = run_in_background(
        "background::a_body_that_reads_the_terminal_is_stopped",
        testwait::EVENT_BOUND,
        || {
            let mut terminal = File::open("/dev/tty").expect("the body has a terminal");
            let _ = terminal.read(&mut [0_u8; 1]);
        },
    ) else {
        return;
    };
    assert_eq!(run.ended, Ended::Stopped(libc::SIGTTIN), "{}", run.output);
}

#[test]
fn a_body_that_ends_leaves_the_foreground_group_as_it_was() {
    let Some(run) = run_in_background(
        "background::a_body_that_ends_leaves_the_foreground_group_as_it_was",
        testwait::EVENT_BOUND,
        || {},
    ) else {
        return;
    };
    assert_eq!(run.ended, Ended::Exited(0), "{}", run.output);
    assert!(run.foreground_kept, "{}", run.output);
}

/// An assertion that fails in the body must fail the test, with its message.
#[test]
fn a_body_that_fails_gives_its_status_and_its_message() {
    let Some(run) = run_in_background(
        "background::a_body_that_fails_gives_its_status_and_its_message",
        testwait::EVENT_BOUND,
        || panic!("{FAILURE}"),
    ) else {
        return;
    };
    assert_eq!(run.ended, Ended::Exited(TEST_FAILED), "{}", run.output);
    assert!(run.output.contains(FAILURE), "{}", run.output);
}

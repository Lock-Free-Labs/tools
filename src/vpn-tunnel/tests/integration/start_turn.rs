//! Two starts at the same time: the second start waits for the first one.

use crate::support::{Fixture, KEY_1, KEY_2};

/// The line that a run prints when it waits for the start of a different run.
const WAITS: &str = "A different vpn-tunnel run starts a tunnel now. This run waits for it.";

#[test]
fn two_ups_at_the_same_time_get_different_keys() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.generate("b");
    fixture.hold_the_first_up();
    let first = fixture.start("first", &["up", "--dir", "a"]);
    fixture.wait_for_the_held_up();

    // Docker does not report the container of the first run yet. A second run
    // that does not wait ends here, with the key of the first run.
    let mut second = fixture.start("second", &["up", "--dir", "b"]);
    let waits = second.writes_to_stderr(WAITS);
    fixture.open_the_gate();
    first.finish().success();
    second.finish().success();

    assert_eq!(
        fixture.started_keys(),
        [Some(KEY_1.to_owned()), Some(KEY_2.to_owned())]
    );
    assert!(waits, "the second run tells the user that it waits");
}

#[test]
fn a_restart_waits_for_an_up() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.generate("b");
    fixture.hold_the_first_up();
    let first = fixture.start("first", &["up", "--dir", "a"]);
    fixture.wait_for_the_held_up();

    let mut second = fixture.start("second", &["restart", "--dir", "b"]);
    let waits = second.writes_to_stderr(WAITS);
    let before_the_gate = fixture.starts_and_stops();
    fixture.open_the_gate();
    first.finish().success();
    second.finish().success();

    assert_eq!(
        fixture.started_keys(),
        [Some(KEY_1.to_owned()), Some(KEY_2.to_owned())]
    );
    assert!(waits, "the restart tells the user that it waits");
    assert_eq!(
        before_the_gate,
        ["up"],
        "a restart that waits stops no tunnel"
    );
}

#[test]
fn a_start_that_does_not_wait_prints_no_line_about_it() {
    let fixture = Fixture::new();
    fixture.generate("a");

    let run = fixture.run(&["up", "--dir", "a"]).success();

    assert!(!run.stderr.contains(WAITS), "{run:?}");
}

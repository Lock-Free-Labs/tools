//! Black-box tests of `wn --table`, which writes the answer as one table.
//!
//! They drive the binary against the fake `gh` of [`crate::cli`], through the
//! helpers of that file, so each child gets the environment that every other
//! child of these tests gets.
//!
//! The helpers turn color off, so each test compares plain text. The test of
//! the paint is the one exception, and it takes the color back out through
//! `testcolor`.

#![cfg(unix)]

use crate::cli::{run_with_stdin, stderr, stdout, FakeGh, REPO};

/// The flag these tests are about.
const TABLE: &str = "--table";

/// One issue of an answer of GitHub, open or closed as completed.
fn issue(number: u64, title: &str, open: bool) -> String {
    let state = if open {
        r#""state":"OPEN","stateReason":null"#
    } else {
        r#""state":"CLOSED","stateReason":"COMPLETED""#
    };
    format!(r#""i{number}":{{"__typename":"Issue","number":{number},"title":"{title}",{state}}}"#)
}

/// The answer of GitHub that holds `nodes`, each one written by a helper such
/// as [`issue`].
fn answer_of(nodes: &[String]) -> String {
    format!(r#"{{"data":{{"repository":{{{}}}}}}}"#, nodes.join(",\n"))
}

/// The plan of issue #414: seven streams that stand apart.
const SEVEN_STREAMS: &str = "\
| Stream | Order |
| --- | --- |
| S1 gitscratch → grind → grime | #344 → #343 |
| S2 ic | #350 → #187 |
| S3 crap | #314 |
| S4 prcp | #265 |
| S5 tvfind | #321 |
| S6 vpn-tunnel | #190 → #191 |
| S7 dwt | #196 |
";

/// What GitHub says about each number of [`SEVEN_STREAMS`].
///
/// `#343` closed after `#344`, which is open, so the first stream earns a note.
/// `#190` is done, so the step of the sixth stream is its second one.
fn seven_streams() -> String {
    answer_of(&[
        issue(
            344,
            "fix(gitscratch): classify a rebase halt with no conflict",
            true,
        ),
        issue(343, "The halt of a rebase", false),
        issue(
            350,
            "ic guesses the terminal when its stdout is captured",
            true,
        ),
        issue(187, "The size of an image", true),
        issue(
            314,
            "crap: --user is case-sensitive — a case-variant name fails",
            true,
        ),
        issue(265, "Remove prcp's cosmetic shell integration (prmv)", true),
        issue(
            321,
            "Add TV status reporting (power state and current app)",
            true,
        ),
        issue(190, "The credentials of a tunnel", false),
        issue(
            191,
            "vpn-tunnel: auto-select unused WireGuard credentials",
            true,
        ),
        issue(
            196,
            "New tool: dwt (delete worktree) with safety checks",
            true,
        ),
    ])
}

#[test]
fn a_plan_of_seven_streams_gives_a_table_of_seven_rows() {
    // The example of issue #414. The window is 91 columns, and the last one
    // stays empty.
    let gh = FakeGh::new(&seven_streams());
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "91", SEVEN_STREAMS);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream                         Next  Title                                          Start
S1 gitscratch → grind → grime  #344  fix(gitscratch): classify a rebase halt with…  si 344
S2 ic                          #350  ic guesses the terminal when its stdout is c…  si 350
S3 crap                        #314  crap: --user is case-sensitive — a case-vari…  si 314
S4 prcp                        #265  Remove prcp's cosmetic shell integration (pr…  si 265
S5 tvfind                      #321  Add TV status reporting (power state and cur…  si 321
S6 vpn-tunnel                  #191  vpn-tunnel: auto-select unused WireGuard cre…  si 191
S7 dwt                         #196  New tool: dwt (delete worktree) with safety …  si 196

S1: #343 is already closed, out of order.
"
    );
}

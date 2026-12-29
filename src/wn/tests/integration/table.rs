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

use unicode_width::UnicodeWidthStr;

use crate::cli::{
    run, run_with_stdin, stderr, stdout, undated, FakeGh, JSON_ISSUES, JSON_PLAN, PICTURE,
    PICTURE_ISSUES, REPO, WAITS_ISSUES, WAITS_PLAN,
};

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

/// Two streams with nothing to start, beside one that has a step.
///
/// Each issue of the first stream is closed. The second stream names a number
/// that the repository does not have, and its other issue is closed.
const NOTHING_TO_START: &str = "\
| Stream | Order |
| --- | --- |
| S1 crap | #314 → #315 |
| S2 prcp | #265 → #999 |
| S3 tvfind | #321 |
";

/// What GitHub says about each number of [`NOTHING_TO_START`].
///
/// GitHub answers a number that nobody has with `null` and an error, and `gh`
/// then exits `1`.
fn nothing_to_start() -> FakeGh {
    let nodes = [
        issue(314, "The case of a name", false),
        issue(315, "The case of a path", false),
        issue(265, "The shell integration", false),
        r#""i999":null"#.to_string(),
        issue(321, "The status of a television", true),
    ];
    let body = format!(
        r#"{{"data":{{"repository":{{{}}}}},"errors":[{{"type":"NOT_FOUND","path":["repository","i999"],"message":"Could not resolve to an issue or pull request with the number of 999."}}]}}"#,
        nodes.join(",\n")
    );
    FakeGh::with_status(&body, 1)
}

#[test]
fn a_stream_with_nothing_to_start_keeps_its_row_and_says_why() {
    // The second stream is not called closed, because nobody knows the state
    // of #999. Its note stands under the table, and the run exits 1. A table
    // with no note would exit 1 and say nothing about the cause.
    let gh = nothing_to_start();
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", NOTHING_TO_START);
    assert_eq!(
        stdout(&output),
        "\
Stream     Next  Title                       Start
S1 crap          every issue closed
S2 prcp          no issue open
S3 tvfind  #321  The status of a television  si 321

S2: #999 is not in timmattison/tools.
"
    );
    assert_eq!(
        output.status.code(),
        Some(1),
        "a number the repository does not have is a failed run, stderr: {}",
        stderr(&output)
    );
}

/// A plan whose labels and titles hold characters that are two columns wide.
const WIDE_STREAMS: &str = "\
| Stream | Order |
| --- | --- |
| S1 日本語の端末 | #1 |
| S2 ic | #2 |
| S3 絵文字 🎉 | #3 |
";

/// What GitHub says about each number of [`WIDE_STREAMS`].
fn wide_streams() -> String {
    answer_of(&[
        issue(1, "端末の幅を数えるときに文字数を使わない", true),
        issue(2, "Plain", true),
        issue(3, "🎉 the title of the third stream, which is long", true),
    ])
}

/// The column of the terminal where `text` starts in `line`.
fn column_of(line: &str, text: &str) -> usize {
    let (before, _) = line
        .split_once(text)
        .unwrap_or_else(|| panic!("{text:?} is not in {line:?}"));
    UnicodeWidthStr::width(before)
}

#[test]
fn each_column_lines_up_when_a_cell_holds_wide_characters() {
    // A count of characters puts the cells of the first row too far to the
    // left, because each Japanese character fills two columns.
    let gh = FakeGh::new(&wide_streams());
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "60", WIDE_STREAMS);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let table = stdout(&output);
    let lines: Vec<&str> = table.lines().collect();
    assert_eq!(lines.len(), 4, "a header and three rows, in {table}");
    for (line, texts) in lines.iter().zip([
        ["Next", "Title", "Start"],
        ["#1", "端末の幅", "si 1"],
        ["#2", "Plain", "si 2"],
        ["#3", "🎉 the", "si 3"],
    ]) {
        for (text, header) in texts.iter().zip(["Next", "Title", "Start"]) {
            assert_eq!(
                column_of(line, text),
                column_of(lines[0], header),
                "{text:?} stands under {header:?}, in {table}"
            );
        }
        assert!(
            UnicodeWidthStr::width(*line) <= 59,
            "the last column of the window stays empty, in {table}"
        );
    }
    assert!(lines[1].contains('…'), "the wide title is cut, in {table}");
}

#[test]
fn a_window_too_narrow_for_a_title_drops_the_title_column() {
    // The window has 23 columns, because its last one stays empty. The other
    // three columns and the gap after each of them take all 23.
    let gh = FakeGh::new(&wide_streams());
    let plan = "| Stream | Order |\n| --- | --- |\n| S2 iterm | #2 |\n";
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "24", plan);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream    Next  Start
S2 iterm  #2    si 2
"
    );
}

#[test]
fn a_label_with_no_bound_is_cut_to_the_window() {
    let gh = FakeGh::new(&wide_streams());
    let plan = "| Stream | Order |\n| --- | --- |\n\
| S1 every terminal that draws a picture in the shell | #1 |\n| S2 ic | #2 |\n";
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "40", plan);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream                      Next  Start
S1 every terminal that dr…  #1    si 1
S2 ic                       #2    si 2
"
    );
}

#[test]
fn a_label_keeps_eight_columns_in_the_narrowest_window() {
    // A row that names no stream answers nothing, so such a row runs past the
    // edge. The summary of the blocks obeys the same rule.
    let gh = FakeGh::new(&wide_streams());
    let plan = "| Stream | Order |\n| --- | --- |\n| S1 every terminal | #1 |\n";
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "10", plan);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream    Next  Start
S1 ever…  #1    si 1
"
    );
}

/// What GitHub says about the chain `#277 → #278 → #280`: the second issue is
/// open, and the third one closed before it.
fn one_chain() -> String {
    answer_of(&[
        issue(277, "First thing", false),
        issue(278, "Second thing", true),
        issue(280, "Fourth thing", false),
    ])
}

#[test]
fn a_chain_gives_one_row_and_no_stream_column() {
    // A chain has no label, so a column for it holds nothing, and a note has
    // no name to put in front.
    let gh = FakeGh::new(&one_chain());
    let args = ["--repo", REPO, TABLE, "#277 → #278 → #280"];
    let output = run(&gh, &args, "80", false);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Next  Title         Start
#278  Second thing  si 278

#280 is already closed, out of order.
"
    );
}

#[test]
fn no_color_writes_the_same_table_with_no_escape_code() {
    // The first run paints, because `COLUMNS` tells it that a wrapper shows its
    // output. The flag of the second run is the one difference between them.
    let gh = FakeGh::new(&seven_streams());
    let painted = run(&gh, &["--repo", REPO, TABLE, SEVEN_STREAMS], "80", true);
    let args = ["--repo", REPO, TABLE, "--no-color", SEVEN_STREAMS];
    let plain = stdout(&run(&gh, &args, "80", true));
    assert!(
        stdout(&painted).contains('\u{1b}'),
        "the first run paints, in {}",
        stdout(&painted)
    );
    assert!(!plain.contains('\u{1b}'), "{plain:?}");
    assert_eq!(testcolor::strip_ansi(&stdout(&painted)), plain);
}

#[test]
fn a_stream_that_waits_names_the_work_it_waits_for_and_no_command() {
    // The first open step of the stream stands in its row, and the work that
    // holds it back stands where the command stands in the other rows. A
    // command there sends somebody to work that cannot start.
    let gh = FakeGh::new(WAITS_ISSUES);
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", WAITS_PLAN);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream            Next  Title            Waits for  Start
S0 — daemon leak  #96   The daemon leak             si 96
S1 — lifecycle    #91   The lifecycle    #96
S2 — install      #89   The install      #96, #91
S3 — keymap       #86   The keymap                  si 86
"
    );
}

#[test]
fn a_plan_written_as_json_gives_a_row_for_each_stream_of_the_document() {
    // The document splits the `Stream` cell of a table into an `id` and a
    // `name`. The label joins them again, so one plan has one label in each of
    // its written forms.
    let gh = FakeGh::new(JSON_ISSUES);
    let plan = undated(JSON_PLAN);
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", &plan);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream            Next  Title            Waits for  Start
S0 — daemon leak  #96   The daemon leak             si 96
S1 — lifecycle    #91   The lifecycle    #96
"
    );
}

#[test]
fn a_picture_gives_a_row_for_each_step_that_is_ready() {
    // A picture has no streams, so its rows are the steps somebody can take
    // now, and no column names a stream.
    let gh = FakeGh::new(PICTURE_ISSUES);
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", PICTURE);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Next  Title             Start
#242  Read the picture  si 242
#246  Read the table    si 246
"
    );
}

#[test]
fn a_table_with_no_row_is_the_sentence_that_says_why() {
    // A header over nothing answers nothing. The blocks have a sentence for
    // each of these plans, so the table writes the same one.
    let closed = answer_of(&[242, 246, 247, 248, 249].map(|number| issue(number, "Done", false)));
    let no_streams = r#"{"version": 1, "streams": []}"#;
    let no_steps = r#"{"version": 1, "streams": [{"id": "S1", "name": "wn", "order": []}]}"#;
    for (plan, answer) in [
        (
            PICTURE,
            "Every issue in the graph is closed. Nothing to start.\n",
        ),
        (no_streams, "The plan holds no work. Nothing to start.\n"),
        (no_steps, "The plan holds no work. Nothing to start.\n"),
    ] {
        let gh = FakeGh::new(&closed);
        let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", plan);
        assert!(output.status.success(), "stderr: {}", stderr(&output));
        assert_eq!(stdout(&output), answer, "for {plan}");
    }
}

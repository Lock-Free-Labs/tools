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
    run, run_with_stdin, stderr, stdout, undated, FakeGh, BOX_ISSUES, BOX_TABLE,
    FINISHED_BETWEEN_ISSUES, FINISHED_BETWEEN_PLAN, JSON_ISSUES, JSON_PLAN, PICTURE,
    PICTURE_ISSUES, REPO, WAITS_ISSUES, WAITS_ISSUES_ONE_DONE, WAITS_ISSUES_WITH_A_TYPO,
    WAITS_PLAN, WAITS_PLAN_WITH_A_TYPO, WAVE_ISSUES, WAVE_PLAN_APART,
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
fn a_window_with_less_room_than_the_title_header_drops_the_title_column() {
    // The other three columns and their gaps take 24 columns, and the last
    // column of the window stays empty. Thus 30 columns leave the five columns
    // of the word `Title`, and 29 columns leave four. A column of four holds
    // `Tit…`, which says nothing.
    let gh = FakeGh::new(&answer_of(&[issue(100, "Plain words", true)]));
    let plan = "| Stream | Order |\n| --- | --- |\n| S2 iterm | #100 |\n";
    for (columns, table) in [
        (
            "30",
            "\
Stream    Next  Title  Start
S2 iterm  #100  Plai…  si 100
",
        ),
        (
            "29",
            "\
Stream    Next  Start
S2 iterm  #100  si 100
",
        ),
    ] {
        let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], columns, plan);
        assert!(output.status.success(), "stderr: {}", stderr(&output));
        assert_eq!(stdout(&output), table, "in {columns} columns");
    }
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

/// A plan of four streams where one stream waits for `blockers` numbers, and
/// what GitHub says about each number of it.
///
/// The blockers are `#100` and the numbers after it, and each one is open. The
/// third stream is closed.
fn long_list_of_blockers(blockers: u64) -> (String, String) {
    let numbers: Vec<u64> = (100..).zip(0..blockers).map(|(number, _)| number).collect();
    let waits: Vec<String> = numbers.iter().map(|number| format!("#{number}")).collect();
    let plan = format!(
        "| Stream | Order | Waits for |\n| --- | --- | --- |\n\
| S1 gitscratch → grind → grime | #344 | |\n| S2 ic | #350 | {} |\n\
| S3 crap | #314 | |\n| S4 prcp | #265 | |\n",
        waits.join(", ")
    );
    let mut nodes = vec![
        issue(344, "The rebase halt with no conflict", true),
        issue(350, "The terminal", true),
        issue(314, "The case of a name", false),
        issue(265, "The shell integration", true),
    ];
    nodes.extend(
        numbers
            .iter()
            .map(|&number| issue(number, "A blocker", true)),
    );
    (plan, answer_of(&nodes))
}

#[test]
fn a_long_list_of_blockers_leaves_the_titles_their_columns() {
    let (plan, answer) = long_list_of_blockers(6);
    let gh = FakeGh::new(&answer);
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", &plan);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream                         Next  Title                Waits for      Start
S1 gitscratch → grind → grime  #344  The rebase halt wi…                 si 344
S2 ic                          #350  The terminal         #100, #101 +4
S3 crap                              every issue closed
S4 prcp                        #265  The shell integrat…                 si 265
"
    );
}

#[test]
fn a_very_long_list_of_blockers_keeps_each_line_in_the_window() {
    // The narrowest window holds the minimum of each column: 8 for the label,
    // 4 for the step, 9 for the list, 6 for the command, and three gaps.
    let (plan, answer) = long_list_of_blockers(14);
    let gh = FakeGh::new(&answer);
    for columns in [34, 40, 50, 61, 80, 100] {
        let window = columns.to_string();
        let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], &window, &plan);
        assert!(output.status.success(), "stderr: {}", stderr(&output));
        let table = stdout(&output);
        for line in table.lines() {
            assert!(
                UnicodeWidthStr::width(line) < columns,
                "a line passes the edge of {columns} columns, in {table}"
            );
        }
        if columns == 80 {
            for text in [
                "S1 gitscratch → grind → grime",
                "#100, #101 +12",
                "every issue closed",
            ] {
                assert!(table.contains(text), "{text:?} is not in {table}");
            }
        }
    }
}

#[test]
fn a_table_with_no_titles_gives_its_columns_to_the_blockers() {
    // The window has 60 columns. It leaves the titles fewer than 5, so they
    // go, and the list has 15 columns.
    let (plan, answer) = long_list_of_blockers(6);
    let gh = FakeGh::new(&answer);
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "61", &plan);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream                         Next  Waits for      Start
S1 gitscratch → grind → grime  #344                 si 344
S2 ic                          #350  #100, #101 +4
S3 crap
S4 prcp                        #265                 si 265
"
    );
}

#[test]
fn a_list_of_blockers_gives_way_no_further_than_the_table_needs() {
    // The whole list has 10 columns, and the header `Waits for` has 9. A list
    // cut to fewer than 9 columns loses a number and gains no column.
    let plan = "| Stream | Order | Waits for |\n| --- | --- | --- |\n\
| S1 a label | #4 | |\n| S2 | #5 | #1, #2, #3 |\n";
    for (columns, title, cell, reason) in [
        (
            "43",
            "One",
            "#1, #2, #3",
            "narrow titles need no 18 columns",
        ),
        (
            "48",
            "A title of more than thirty columns",
            "#1, #2 +1",
            "the header sets the least width of the list beside the titles",
        ),
        (
            "33",
            "A title of more than thirty columns",
            "#1, #2 +1",
            "the header sets the least width of the list with no titles",
        ),
    ] {
        let gh = FakeGh::new(&answer_of(
            &[1, 2, 3, 4, 5].map(|number| issue(number, title, true)),
        ));
        let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], columns, plan);
        assert!(output.status.success(), "stderr: {}", stderr(&output));
        let table = stdout(&output);
        let waiting = table.lines().last().expect("the table holds a row");
        assert!(
            waiting.ends_with(&format!("  {cell}")),
            "{reason}, in {table}"
        );
    }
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

#[test]
fn a_finished_blocker_frees_the_stream_that_waited_for_it() {
    let gh = FakeGh::new(WAITS_ISSUES_ONE_DONE);
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", WAITS_PLAN);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream            Next  Title               Waits for  Start
S0 — daemon leak        every issue closed
S1 — lifecycle    #91   The lifecycle                  si 91
S2 — install      #89   The install         #91
S3 — keymap       #86   The keymap                     si 86
"
    );
}

#[test]
fn an_open_pull_request_is_work_to_finish_and_not_to_start() {
    // The work of stream A exists already, so its last cell tells the reader to
    // finish it, as the summary of the blocks does.
    let gh = FakeGh::new(BOX_ISSUES);
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "100", BOX_TABLE);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream            Next                Title                  Start
A — visualizers   PR #15 (closes #4)  The visualizer branch  review it and merge it
B — audio engine  #5                  The Scaled mapping     si 5
C — MIDI array    #12                 Listen to it           si 12
D — manifest      #6                  The manifest           si 6
"
    );
}

#[test]
fn a_blocker_that_no_stream_holds_earns_its_note_under_the_stream_that_waits() {
    // #999 stands in a `Waits for` cell and in no `Order` cell, so it has no
    // row. The run exits 1 for it, so a note must say which number it is.
    let gh = FakeGh::with_status(WAITS_ISSUES_WITH_A_TYPO, 1);
    let args = ["--repo", REPO, TABLE];
    let output = run_with_stdin(&gh, &args, "80", WAITS_PLAN_WITH_A_TYPO);
    assert_eq!(output.status.code(), Some(1), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream            Next  Title            Waits for  Start
S0 — daemon leak  #96   The daemon leak             si 96
S1 — lifecycle    #91   The lifecycle    #96, #999

S1: #999 is not in timmattison/tools.
"
    );
}

#[test]
fn a_note_about_a_step_of_a_stream_stands_under_that_stream_alone() {
    // S1 waits for #96, and #96 waits for #999. Both of those stand in S0, and
    // S0 has a row and a note of its own.
    let gh = FakeGh::with_status(WAITS_ISSUES_WITH_A_TYPO, 1);
    let plan = "| Stream | Order | Waits for |\n| --- | --- | --- |\n\
| S0 | #999 → #96 | |\n| S1 | #91 | #96 |\n";
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", plan);
    assert_eq!(output.status.code(), Some(1), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream  Next  Title            Waits for  Start
S0      #96   The daemon leak  #999
S1      #91   The lifecycle    #96

S0: #999 is not in timmattison/tools.
"
    );
}

#[test]
fn a_blocker_the_plan_left_out_joins_the_row_of_the_stream_that_waits() {
    // The plan says nothing about the wait, and the body of #170 does. The note
    // says where the wait came from.
    let gh = FakeGh::new(WAVE_ISSUES);
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", WAVE_PLAN_APART);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream       Next  Title            Waits for  Start
S2 — slope   #168  The slope                   si 168
S3 — slider  #170  The cell slider  #168

S3: #170 waits for #168: the issue says so, and the order does not.
"
    );
}

/// The issue `number`, open, whose body says that `blocker` comes first.
fn blocked_issue(number: u64, title: &str, blocker: u64) -> String {
    let open = issue(number, title, true);
    let fields = open.trim_end_matches('}');
    format!(r###"{fields},"body":"## Blocked by\n\n- #{blocker}\n"}}"###)
}

#[test]
fn a_blocker_the_chain_left_out_stands_in_its_one_row_and_in_the_notes() {
    // The chain names #1 alone. #1 waits for #2, and #2 waits for #3. The chain
    // is one stream, so it has one row, and the notes carry the rest.
    let gh = FakeGh::new(&answer_of(&[
        blocked_issue(1, "The first", 2),
        blocked_issue(2, "The second", 3),
        issue(3, "The third", true),
    ]));
    let output = run(&gh, &["--repo", REPO, TABLE, "#1"], "80", false);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Next  Title      Waits for  Start
#1    The first  #2

#1 waits for #2: the issue says so, and the order does not.
#2 waits for #3: the issue says so, and the order does not.
"
    );
}

#[test]
fn a_note_writes_the_whole_label_when_no_id_names_the_stream() {
    // Two streams share the id S1. The label of the third stream opens with a
    // word, and the label of the fourth one opens with the English article.
    // None of the three openings names one stream.
    let gh = FakeGh::new(&answer_of(&[
        issue(1, "One", true),
        issue(2, "Two", false),
        issue(3, "Three", true),
        issue(4, "Four", false),
        issue(5, "Five", true),
        issue(6, "Six", false),
        issue(7, "Seven", true),
        issue(8, "Eight", false),
    ]));
    let plan = "| Stream | Order |\n| --- | --- |\n\
| S1 — wn | #1 → #2 |\n| S1 — gsw | #3 → #4 |\n| The leak | #5 → #6 |\n\
| A second pass | #7 → #8 |\n";
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", plan);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let table = stdout(&output);
    let (_, notes) = table.split_once("\n\n").expect("notes under the table");
    assert_eq!(
        notes,
        "\
S1 — wn: #2 is already closed, out of order.
S1 — gsw: #4 is already closed, out of order.
The leak: #6 is already closed, out of order.
A second pass: #8 is already closed, out of order.
"
    );
}

#[test]
fn a_note_writes_the_letter_that_a_separator_parts_from_the_label() {
    // A letter with no digit is an id when a separator comes after it, and when
    // it is the whole label.
    let gh = FakeGh::new(&answer_of(&[
        issue(1, "One", true),
        issue(2, "Two", false),
        issue(3, "Three", true),
        issue(4, "Four", false),
        issue(5, "Five", true),
        issue(6, "Six", false),
    ]));
    let plan = "| Stream | Order |\n| --- | --- |\n\
| A — visualizers | #1 → #2 |\n| B: audio | #3 → #4 |\n| C | #5 → #6 |\n";
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", plan);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let table = stdout(&output);
    let (_, notes) = table.split_once("\n\n").expect("notes under the table");
    assert_eq!(
        notes,
        "\
A: #2 is already closed, out of order.
B: #4 is already closed, out of order.
C: #6 is already closed, out of order.
"
    );
}

#[test]
fn a_step_of_two_streams_earns_its_note_under_each_of_them() {
    // #10 closed while #20, which comes before it, is open. Both streams hold
    // #10, so both say so, as two blocks of a plan do.
    let gh = FakeGh::new(FINISHED_BETWEEN_ISSUES);
    let args = ["--repo", REPO, TABLE];
    let output = run_with_stdin(&gh, &args, "80", FINISHED_BETWEEN_PLAN);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream       Next  Title          Waits for  Start
S1 — first   #30   The thirtieth  #20
S2 — second  #20   The twentieth             si 20

S1: #10 is already closed, out of order.
S1: #30 waits for #20: the issue says so, and the order does not.
S2: #10 is already closed, out of order.
"
    );
}

#[test]
fn the_label_of_a_markdown_plan_holds_no_control_character() {
    // A tab moves the terminal to the next tab stop, so the cells after it do
    // not line up. An ESC is a command to the terminal.
    let gh = FakeGh::new(&answer_of(&[issue(1, "One", true), issue(2, "Two", true)]));
    let plan = "| Stream | Order |\n| --- | --- |\n| S1\ttab\u{1b}[31m | #1 |\n| S2 | #2 |\n";
    let output = run_with_stdin(&gh, &["--repo", REPO, TABLE], "80", plan);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "\
Stream            Next  Title  Start
S1 tab\\u{1b}[31m  #1    One    si 1
S2                #2    Two    si 2
"
    );
}

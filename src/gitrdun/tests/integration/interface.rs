//! Holds `--lines` from the command line to the output and the files.
//!
//! Each run gets a home directory of its own, thus it reads the identity of the
//! fixtures and not the identity of the person who runs the tests.

use crate::support::{january, Fixture, Workspace, MAIN, USER};
use jiff::Timestamp;
use std::process::{Command, Output};

/// The table of the one commit that `workspace_with_one_commit` makes.
const REPORT: &str = "\
Repository  Commits  Code  Tests  Added  Deleted
------------------------------------------------
a                 1     2      0      2        0
------------------------------------------------
Total             1     2      0      2        0
";

/// The range from Monday, January 5, 2026, to the end of that day.
const MONDAY: [&str; 4] = ["--start", "2026-01-05", "--end", "2026-01-05 23:59:59"];

/// A workspace with an empty directory `cwd` and a home directory.
fn workspace_with_home() -> Workspace {
    let workspace = Workspace::new();
    for directory in ["cwd", "home"] {
        std::fs::create_dir(workspace.path().join(directory)).expect("a directory must be made");
    }
    std::fs::write(
        workspace.path().join("home/.gitconfig"),
        format!("[user]\n\temail = {USER}\n"),
    )
    .expect("the git configuration must write");
    workspace
}

/// A workspace of `workspace_with_home` with one commit in the repository
/// `code/a`.
fn workspace_with_one_commit() -> Workspace {
    let workspace = workspace_with_home();
    let a = workspace.repository("code/a");
    a.commit(january(5, 9))
        .write("src/lib.rs", "pub fn one() {}\npub fn two() {}\n")
        .create();
    workspace
}

/// Opens the repository `code/a` of `workspace_with_one_commit`.
fn open_a(workspace: &Workspace) -> Fixture {
    let repo =
        git2::Repository::open(workspace.path().join("code/a")).expect("the repository must open");
    Fixture { repo }
}

/// The command `gitrdun <arguments> code` in the directory `cwd` of `workspace`.
fn gitrdun_command(workspace: &Workspace, arguments: &[&str]) -> Command {
    let home = workspace.path().join("home");
    let mut command = childenv::fixture_command(env!("CARGO_BIN_EXE_gitrdun"));
    command
        .args(arguments)
        .arg(workspace.path().join("code"))
        .current_dir(workspace.path().join("cwd"))
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("XDG_CONFIG_HOME", &home);
    command
}

/// Runs `gitrdun <arguments> code` in the directory `cwd` of `workspace`.
fn gitrdun(workspace: &Workspace, arguments: &[&str]) -> Output {
    gitrdun_command(workspace, arguments)
        .output()
        .expect("gitrdun must start")
}

/// Makes sure that `gitrdun <arguments> code` ends with an error and not with a
/// panic.
fn assert_error(arguments: &[&str]) {
    let output = gitrdun(&workspace_with_one_commit(), arguments);
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(!message.contains("panicked"), "{message}");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}

fn stdout(output: &Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The name of each file in the directory `cwd` of `workspace`.
fn files(workspace: &Workspace) -> Vec<String> {
    std::fs::read_dir(workspace.path().join("cwd"))
        .expect("the directory must exist")
        .map(|entry| entry.expect("the entry must be readable").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn lines_prints_the_table_and_makes_no_automatic_file() {
    let workspace = workspace_with_one_commit();

    let mut arguments = MONDAY.to_vec();
    arguments.push("--lines");
    let output = stdout(&gitrdun(&workspace, &arguments));
    assert!(output.ends_with(REPORT), "{output}");
    assert_eq!(files(&workspace), Vec::<String>::new());

    let list = stdout(&gitrdun(&workspace, &MONDAY));
    assert!(list.contains("1 commits across 1 repositories"), "{list}");
    assert_eq!(
        files(&workspace).len(),
        1,
        "the commit list keeps its automatic file"
    );
}

#[test]
fn lines_shows_the_days_of_a_longer_range() {
    let workspace = workspace_with_one_commit();

    let output = stdout(&gitrdun(
        &workspace,
        &["--lines", "--start", "2026-01-04", "--end", "2026-01-07"],
    ));
    assert!(
        output.ends_with(&format!(
            "{REPORT}
Day        Commits  Code  Tests  Added  Deleted
-----------------------------------------------
Mon Jan 5        1     2      0      2        0
"
        )),
        "{output}"
    );
}

/// A rebase keeps the author time and changes the commit time. With no `--end`,
/// the range goes to the current day. The label of a day also holds the year in a
/// different year, thus the test reads only the start of the row.
#[test]
fn the_day_table_uses_the_author_day_and_needs_no_end() {
    let workspace = workspace_with_home();
    let a = workspace.repository("code/a");
    a.commit(january(6, 9))
        .authored(january(5, 9))
        .write("src/lib.rs", "pub fn one() {}\n")
        .create();

    let output = stdout(&gitrdun(&workspace, &["--lines", "--start", "2026-01-05"]));
    assert!(output.contains("\nMon Jan 5 "), "{output}");
    assert!(!output.contains("Tue Jan 6"), "{output}");
}

/// The footer tells why the report has no table.
#[test]
fn the_footer_comes_also_when_no_commit_counts() {
    let workspace = workspace_with_home();
    let a = workspace.repository("code/a");
    a.commit(january(5, 9))
        .committer("noreply@github.com")
        .message("squash of gone\n\nBranch: gone\n")
        .write("src/lib.rs", "pub fn one() {}\n")
        .create();

    let mut arguments = MONDAY.to_vec();
    arguments.extend(["--lines", "--claude"]);
    let output = stdout(&gitrdun(&workspace, &arguments));
    assert!(output.contains("No commits found"), "{output}");
    assert!(
        output.contains("Not counted:\n    1 squash commit with no Claude trailer"),
        "{output}"
    );
}

#[test]
fn lines_writes_the_file_of_output() {
    let workspace = workspace_with_one_commit();

    let mut arguments = MONDAY.to_vec();
    arguments.extend(["--lines", "--output", "lines.txt"]);
    stdout(&gitrdun(&workspace, &arguments));

    assert_eq!(files(&workspace), ["lines.txt"]);
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("cwd/lines.txt"))
            .expect("the report must be a file"),
        REPORT
    );
}

#[test]
fn lines_with_no_commit_says_so() {
    let workspace = workspace_with_one_commit();

    let output = stdout(&gitrdun(
        &workspace,
        &["--lines", "--claude", "--start", "2026-01-04"],
    ));
    assert!(output.contains("No commits found"), "{output}");
    assert!(!output.contains("Repository  Commits"), "{output}");
}

#[test]
fn lines_refuses_the_summaries_of_ollama() {
    let workspace = workspace_with_one_commit();
    for flag in ["--ollama", "--meta-ollama"] {
        let output = gitrdun(&workspace, &["--lines", flag]);
        let message = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(
            message.contains("--lines") && message.contains(flag),
            "{message}"
        );
    }
}

/// The count of the hours from the first time that `jiff` can hold to the current
/// time, with no part of an hour.
fn hours_since_the_first_time() -> i64 {
    Timestamp::now().duration_since(Timestamp::MIN).as_hours()
}

/// The report writes a start in the local form, which `jiff` holds for each time.
#[test]
fn a_start_at_the_first_time_gives_a_report() {
    let workspace = workspace_with_one_commit();
    let start = format!("{}h", hours_since_the_first_time());
    let output = gitrdun_command(&workspace, &["--start", &start])
        .env("TZ", "EST5")
        .output()
        .expect("gitrdun must start");
    let report = stdout(&output);
    assert!(
        report.contains("1 commits across 1 repositories"),
        "{report}"
    );
}

/// One more hour is before the first time. The second one is there because the
/// time does not stop between the count and the run.
#[test]
fn a_start_or_an_end_before_the_first_time_is_an_error() {
    let hours = hours_since_the_first_time() + 2;
    assert_error(&["--start", &format!("{hours}h")]);
    assert_error(&["--end", &format!("{hours} hours ago")]);
}

/// The last time that `jiff` can hold is 5:00 PM on December 30, 9999, in `EST5`. In a
/// zone east of UTC, the limit is 10:00 PM, because `interim` reads the digits in UTC.
#[test]
fn an_end_after_the_last_time_is_an_error() {
    let workspace = workspace_with_one_commit();
    let run = |zone: &str, end: &str| {
        gitrdun_command(&workspace, &["--no-file", "--end", end])
            .env("TZ", zone)
            .output()
            .expect("gitrdun must start")
    };
    for (zone, last, next) in [
        ("EST5", "9999-12-30 17:00", "9999-12-30 17:01"),
        ("JST-9", "9999-12-30 22:00", "9999-12-30 22:01"),
    ] {
        stdout(&run(zone, last));
        for end in [next, "9999-12-31"] {
            let output = run(zone, end);
            let message = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{zone}, {end}: {output:?}");
            assert!(message.contains("Could not read the end"), "{message}");
        }
    }
}

/// The first second of the year 10000 in UTC.
const YEAR_10000: i64 = 253_402_300_800;

/// A commit can hold any number as its author time. The report leaves out a commit
/// whose time `jiff` cannot hold, and it keeps the older commits.
#[test]
fn a_commit_after_the_last_time_does_not_stop_the_report() {
    for seconds in [Timestamp::MAX.as_second() + 1, YEAR_10000, i64::MAX] {
        let output = report_with_a_late_commit(seconds);
        assert!(output.contains(REPORT), "{seconds}: {output}");
    }
}

/// The last time that `jiff` can hold is on December 31 in Tokyo.
#[test]
fn a_commit_at_the_last_time_is_in_the_report() {
    let output = report_with_a_late_commit(Timestamp::MAX.as_second());
    assert!(output.contains("\nFri Dec 31 9999 "), "{output}");
    assert!(output.contains("\nMon Jan 5 2026 "), "{output}");
}

/// The report of `--lines` in the zone of Tokyo, for `workspace_with_one_commit` and
/// a newer commit whose author time is `seconds`.
fn report_with_a_late_commit(seconds: i64) -> String {
    let workspace = workspace_with_one_commit();
    let a = open_a(&workspace);
    let late = a
        .commit(january(5, 10))
        .write("src/late.rs", "pub fn three() {}\n")
        .create();
    a.point(MAIN, a.with_author_time(late, seconds));

    let output = gitrdun_command(&workspace, &["--lines", "--start", "2025-12-31"])
        .env("TZ", "JST-9")
        .output()
        .expect("gitrdun must start");
    stdout(&output)
}

/// The functions that read `--start` and `--end` do not agree on `tomorrow`. Only
/// the function of `--start` refuses it.
#[test]
fn a_start_in_the_future_is_an_error() {
    let workspace = workspace_with_one_commit();

    let output = gitrdun(&workspace, &["--start", "tomorrow"]);
    let message = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(message.contains("in the future"), "{message}");
}

/// The line that counts the commits of a run of Monday with `arguments`.
fn count_of_monday(workspace: &Workspace, arguments: &[&str]) -> String {
    let mut all = MONDAY.to_vec();
    all.push("--no-file");
    all.extend(arguments);
    let output = stdout(&gitrdun(workspace, &all));
    output
        .lines()
        .find(|line| line.contains("commits across"))
        .unwrap_or_else(|| panic!("no count: {output}"))
        .to_string()
}

/// No count holds the commit of the other author, thus each case also holds the
/// filter of the user.
#[test]
fn each_option_of_the_search_reaches_it() {
    let workspace = workspace_with_one_commit();
    let a = open_a(&workspace);
    a.point("refs/heads/second", a.tip(MAIN));
    a.commit(january(5, 10)).on("refs/heads/second").create();
    a.commit(january(5, 11))
        .author("other@example.com")
        .create();
    workspace.three_commits("code/a/inner");
    workspace.three_commits("code/b");

    let cases: [(&[&str], &str); 4] = [
        (&[], "Found 4 commits across 2 repositories"),
        (&["--all"], "Found 5 commits across 2 repositories"),
        (&["--find-nested"], "Found 7 commits across 3 repositories"),
        (
            &["--exclude-repo", "b"],
            "Found 1 commits across 1 repositories",
        ),
    ];
    for (arguments, expected) in cases {
        let count = count_of_monday(&workspace, arguments);
        assert!(count.ends_with(expected), "{arguments:?}: {count}");
    }
}

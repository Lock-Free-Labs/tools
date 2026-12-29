//! Holds `--lines` from the command line to the output and the files.
//!
//! Each run gets a home directory of its own, thus it reads the identity of the
//! fixtures and not the identity of the person who runs the tests.

use crate::support::{january, Fixture, Workspace, MAIN, USER};
use chrono::{DateTime, Utc};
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

/// Makes sure that `gitrdun <arguments> code` in the time zone `zone` ends with
/// an error and not with a panic.
fn assert_error_in_zone(zone: &str, arguments: &[&str]) {
    let workspace = workspace_with_one_commit();
    let output = gitrdun_command(&workspace, arguments)
        .env("TZ", zone)
        .output()
        .expect("gitrdun must start");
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

/// A count of hours that goes back to less than one hour after the first time that
/// `chrono` can hold. `chrono` can hold the UTC form of this time, but not its form
/// 5 hours to the west, and the report writes that form.
fn hours_to_the_first_time() -> i64 {
    (Utc::now() - DateTime::<Utc>::MIN_UTC).num_hours()
}

#[test]
fn an_end_with_no_local_form_is_an_error() {
    let end = format!("{} hours ago", hours_to_the_first_time());
    assert_error_in_zone("EST5", &["--end", &end]);
}

#[test]
fn a_start_with_no_local_form_is_an_error() {
    let start = format!("{}h", hours_to_the_first_time());
    assert_error_in_zone("EST5", &["--start", &start]);
}

/// A commit can hold any number as its author time. The report leaves out a commit
/// whose time has no local form, and it keeps the older commits.
#[test]
fn a_commit_with_no_local_form_does_not_stop_the_report() {
    let workspace = workspace_with_one_commit();
    let a = open_a(&workspace);
    let late = a
        .commit(january(5, 10))
        .write("src/late.rs", "pub fn three() {}\n")
        .create();
    let late = a.with_author_time(late, DateTime::<Utc>::MAX_UTC.timestamp());
    a.point(MAIN, late);

    let output = gitrdun_command(&workspace, &["--lines", "--start", "2026-01-04"])
        .env("TZ", "JST-9")
        .output()
        .expect("gitrdun must start");
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(!message.contains("panicked"), "{message}");
    let report = stdout(&output);
    assert!(report.contains(REPORT), "{report}");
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

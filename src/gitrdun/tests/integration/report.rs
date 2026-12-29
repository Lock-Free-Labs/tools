//! Holds the text of the report of `--lines`: the two tables and the footer.

use crate::support::{january, options, Workspace};
use chrono::NaiveDate;
use git2::Oid;
use gitrdun::git::{CommitInfo, ScanOptions};
use gitrdun::lines::{render, CountedCommit, NotCounted, RepositoryLines, Rows, LARGE_COMMIT_ROWS};
use std::path::PathBuf;

fn day(day: u32) -> NaiveDate {
    january(day, 12).date_naive()
}

/// A commit of January `day` with these rows.
fn commit(day: u32, code: u64, tests: u64, deleted: u64) -> CountedCommit {
    CountedCommit {
        commit: CommitInfo {
            oid: Oid::ZERO_SHA1,
            hash: "1a2b3c4d5e6f7a8b9c0d1a2b3c4d5e6f7a8b9c0d".to_string(),
            message: String::new(),
            author_name: String::new(),
            author_email: String::new(),
            committer_email: String::new(),
            date: january(day, 23),
            parent_count: 1,
            full_message: "style: format each file\n\nWhy.\n".to_string(),
        },
        rows: Rows {
            code,
            tests,
            deleted,
        },
    }
}

fn repository(path: &str, commits: Vec<CountedCommit>) -> RepositoryLines {
    RepositoryLines {
        path: PathBuf::from(path),
        commits,
        not_counted: NotCounted::default(),
    }
}

#[test]
fn the_report_has_two_tables_and_a_footer() {
    let mut beta = repository(
        "/code/beta",
        vec![commit(5, 1_500, 30, 200), commit(6, 38_000, 0, 28_000)],
    );
    beta.not_counted = NotCounted {
        branch_exists: 10,
        no_trailer: 3,
        no_trailer_rows: 640,
    };
    let mut alpha = repository(
        "/code/alpha",
        vec![commit(5, 1_600, 3_370, 600), commit(6, 2_700, 3_130, 700)],
    );
    alpha.not_counted.branch_exists = 2;

    assert_eq!(
        render(&[alpha, beta], day(5), day(6)),
        "\
Repository  Commits    Code  Tests   Added  Deleted
---------------------------------------------------
beta              2  39,500     30  39,530   28,200
alpha             2   4,300  6,500  10,800    1,300
---------------------------------------------------
Total             4  43,800  6,530  50,330   29,500

Day        Commits    Code  Tests   Added  Deleted
--------------------------------------------------
Mon Jan 5        2   3,100  3,400   6,500      800
Tue Jan 6        2  40,700  3,130  43,830   28,700

Large commits (more than 10,000 added rows):
    beta 1a2b3c4d5  +38,000  style: format each file
Not counted:
    12 squash commits, because their branch still exists
     3 squash commits with no Claude trailer, +640 rows, because their branch is gone
"
    );
}

#[test]
fn a_range_of_one_day_has_no_second_table_and_no_empty_footer() {
    let report = render(
        &[repository("/code/a", vec![commit(5, 1, 2, 3)])],
        day(5),
        day(5),
    );
    assert_eq!(
        report,
        "\
Repository  Commits  Code  Tests  Added  Deleted
------------------------------------------------
a                 1     1      2      3        3
------------------------------------------------
Total             1     1      2      3        3
"
    );
}

/// The second table is about the range, and not about the commits. One row tells
/// that the other days have no commit.
#[test]
fn a_range_of_two_days_has_a_second_table_for_one_commit() {
    let report = render(
        &[repository("/code/a", vec![commit(6, 1, 2, 3)])],
        day(5),
        day(6),
    );
    assert!(
        report.ends_with(
            "
Day        Commits  Code  Tests  Added  Deleted
-----------------------------------------------
Tue Jan 6        1     1      2      3        3
"
        ),
        "{report}"
    );
}

/// The same day and month can come two times in a range of more than one year.
#[test]
fn a_range_of_two_years_shows_the_year_of_each_day() {
    let report = render(
        &[repository("/code/a", vec![commit(5, 1, 2, 3)])],
        NaiveDate::from_ymd_opt(2025, 12, 31).expect("a date"),
        day(6),
    );
    assert!(report.contains("\nMon Jan 5 2026 "), "{report}");
}

#[test]
fn two_repositories_with_one_name_show_their_paths() {
    let report = render(
        &[
            repository("/code/one/api", vec![commit(5, 1, 0, 0)]),
            repository("/code/two/api", vec![commit(5, 2, 0, 0)]),
            repository("/code/web", vec![commit(5, 3, 0, 0)]),
        ],
        day(5),
        day(5),
    );
    let labels: Vec<_> = report
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert_eq!(
        labels[2..5],
        ["web", "/code/two/api", "/code/one/api"],
        "{report}"
    );
}

/// The width of a name is its count of columns, and not its count of bytes or of
/// characters.
#[test]
fn a_name_with_wide_characters_keeps_the_columns() {
    let report = render(
        &[repository("/code/日本語-tools", vec![commit(5, 1, 2, 3)])],
        day(5),
        day(5),
    );
    assert!(
        report.contains("\n日本語-tools        1     1      2      3        3\n"),
        "{report}"
    );
}

#[test]
fn only_a_commit_above_the_limit_is_a_large_commit() {
    let at_the_limit = commit(5, LARGE_COMMIT_ROWS - 1, 1, 0);
    let above = commit(5, LARGE_COMMIT_ROWS, 1, 0);
    let deletes = commit(5, 0, 0, LARGE_COMMIT_ROWS + 1);
    let repositories = [repository("/code/a", vec![at_the_limit, above, deletes])];

    let report = render(&repositories, day(5), day(5));
    let footer = report
        .split_once("Large commits (more than 10,000 added rows):\n")
        .map(|(_, footer)| footer);
    assert_eq!(
        footer,
        Some("    a 1a2b3c4d5  +10,001  style: format each file\n"),
        "{report}"
    );
}

#[test]
fn large_commits_go_from_the_largest_and_align() {
    let report = render(
        &[
            repository("/code/a", vec![commit(5, 20_000, 0, 0)]),
            repository("/code/longer", vec![commit(5, 1_000_000, 0, 0)]),
        ],
        day(5),
        day(5),
    );
    assert!(
        report.ends_with(
            "
    longer 1a2b3c4d5  +1,000,000  style: format each file
    a      1a2b3c4d5     +20,000  style: format each file
"
        ),
        "{report}"
    );
}

#[test]
fn one_squash_commit_is_not_a_plural() {
    let mut a = repository("/code/a", Vec::new());
    a.not_counted = NotCounted {
        branch_exists: 1,
        no_trailer: 1,
        no_trailer_rows: 1,
    };
    assert_eq!(
        render(&[a], day(5), day(5)),
        "\
Not counted:
    1 squash commit, because its branch still exists
    1 squash commit with no Claude trailer, +1 row, because its branch is gone
",
        "a report with no commit has no table"
    );
}

/// The numbers of one repository with each kind of change, from the objects of git
/// to the text.
#[test]
fn the_report_of_a_repository_gives_the_rows_of_its_commits() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    let library = "pub fn one() -> u32 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    \
                   fn it_is_one() {\n        assert_eq!(super::one(), 1);\n    }\n}\n";
    a.commit(january(5, 9))
        .write("src/lib.rs", library)
        .write("src/moved.rs", "a\nb\nc\nd\ne\nf\ng\nh\n")
        .write("README.md", "# A\n")
        .write("Cargo.lock", "[[package]]\n")
        .write("logo.png", b"\x89PNG\0\0\n")
        .create();
    a.point("refs/heads/side", a.tip("refs/heads/main"));
    let side = a
        .commit(january(5, 10))
        .on("refs/heads/side")
        .remove("src/moved.rs")
        .write("src/new_place.rs", "a\nb\nc\nd\ne\nf\ng\nchanged\n")
        .create();
    a.commit(january(6, 9))
        .write("src/lib.rs", library.replace("    1\n", "    2\n    + 0\n"))
        .create();
    a.commit(january(6, 10))
        .merge(side)
        .remove("src/moved.rs")
        .write("src/new_place.rs", "a\nb\nc\nd\ne\nf\ng\nchanged\n")
        .create();

    let result = workspace.search(&ScanOptions {
        count_lines: true,
        ..options()
    });
    let report = render(&result.lines.expect("the rows"), day(5), day(6));
    assert_eq!(
        report,
        "\
Repository  Commits  Code  Tests  Added  Deleted
------------------------------------------------
a                 3    15      7     22        2
------------------------------------------------
Total             3    15      7     22        2

Day        Commits  Code  Tests  Added  Deleted
-----------------------------------------------
Mon Jan 5        2    13      7     20        1
Tue Jan 6        1     2      0      2        1
"
    );
}

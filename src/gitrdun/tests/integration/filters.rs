//! Holds the filters of a search: `--claude`, `--exclude-repo`, and the commits
//! that do not count with `--lines`.

use crate::support::{january, options, Workspace};
use clap::Parser;
use gitrdun::cli::Args;
use gitrdun::git::{ScanOptions, SearchResult};
use gitrdun::lines::NotCounted;
use globset::Glob;

/// The committer of each commit that a person makes on the website of GitHub.
const GITHUB: &str = "noreply@github.com";

/// The trailer of a commit that Claude Code made.
const TRAILER: &str = "Co-Authored-By: Claude <noreply@anthropic.com>";

/// The first words of each commit message of `result`, without the identifier.
fn subjects(result: &SearchResult) -> Vec<String> {
    let mut subjects: Vec<_> = result
        .repositories
        .values()
        .flatten()
        .map(|commit| commit.full_message.lines().next().unwrap_or("").to_string())
        .collect();
    subjects.sort();
    subjects
}

/// The directory name of each repository of `result`.
fn names(result: &SearchResult) -> Vec<String> {
    let mut names: Vec<_> = result
        .repositories
        .keys()
        .filter_map(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn claude_keeps_only_the_commits_with_a_trailer_that_names_claude() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    for message in [
        "1 trailer\n\nCo-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>\n",
        "2 other case\n\nco-authored-by: CLAUDE <noreply@anthropic.com>\n",
        "3 a paragraph after it\n\nCo-Authored-By: Claude <c@example.com>\n\nBranch: issue-1\n",
        "4 one of two\n\nCo-Authored-By: Ann <a@example.com>\nCo-authored-by: Claude <c@example.com>\n",
        "5 no trailer\n",
        "6 a person\n\nCo-Authored-By: Ann <a@example.com>\n",
        "7 only prose\n\nClaude wrote this. The line Co-Authored-By: Claude is not at its start.\n",
        "8 quoted\n\nThe old message:\n\n    Co-Authored-By: Claude <noreply@anthropic.com>\n",
        "9 a part of a name\n\nCo-Authored-By: Jean-Claude Dupont <claude@example.com>\n",
        "0 the GitHub app\n\nCo-Authored-By: claude[bot] <claude[bot]@example.com>\n",
        "Co-Authored-By: Claude in the subject\n",
    ] {
        a.commit(january(6, 9)).message(message).create();
    }

    let claude = ScanOptions {
        claude_only: true,
        ..options()
    };
    assert_eq!(
        subjects(&workspace.search(&claude)),
        [
            "0 the GitHub app",
            "1 trailer",
            "2 other case",
            "3 a paragraph after it",
            "4 one of two",
        ]
    );
    assert_eq!(subjects(&workspace.search(&options())).len(), 11);
}

#[test]
fn exclude_repo_leaves_out_each_repository_whose_directory_name_matches() {
    let workspace = Workspace::new();
    for name in ["game-data-1", "group-data-set/kept", "scratch", "tools"] {
        workspace.three_commits(name);
    }

    let exclude = |globs: &[&str]| ScanOptions {
        exclude_repos: globs
            .iter()
            .map(|glob| Glob::new(glob).expect("a glob").compile_matcher())
            .collect(),
        ..options()
    };
    assert_eq!(
        names(&workspace.search(&exclude(&["*-data-*"]))),
        ["kept", "scratch", "tools"],
        "a directory above the repository must not match"
    );
    assert_eq!(
        names(&workspace.search(&exclude(&["*-data-*", "scratch"]))),
        ["kept", "tools"]
    );
}

/// The name of a repository is the name of its main worktree.
#[test]
fn exclude_repo_does_not_match_the_name_of_a_linked_worktree() {
    let workspace = Workspace::new();
    let tools = workspace.three_commits("tools");
    tools.worktree("issue-7", &workspace.path().join("issue-7"));

    let exclude = |glob: &str| ScanOptions {
        exclude_repos: vec![Glob::new(glob).expect("a glob").compile_matcher()],
        ..options()
    };
    assert_eq!(names(&workspace.search(&exclude("issue-*"))), ["tools"]);
    assert_eq!(names(&workspace.search(&exclude("tools"))), [""; 0]);
}

#[test]
fn the_command_line_takes_more_than_one_exclude_repo() {
    let args = Args::parse_from([
        "gitrdun",
        "--claude",
        "--exclude-repo",
        "*-data-*",
        "--exclude-repo",
        "scratch",
    ]);
    assert!(args.claude);
    assert_eq!(
        args.exclude_repo.iter().map(Glob::glob).collect::<Vec<_>>(),
        ["*-data-*", "scratch"]
    );
}

#[test]
fn a_glob_that_does_not_parse_is_a_usage_error() {
    let error = Args::try_parse_from(["gitrdun", "--exclude-repo", "[a"])
        .expect_err("the glob has no end of its class")
        .to_string();
    assert!(error.contains("--exclude-repo"), "{error}");
    assert!(error.contains("[a"), "{error}");
}

/// The subjects of the commits that count, in the order of their text, and the
/// numbers of the footer. The workspace holds one repository.
fn counted(workspace: &Workspace, claude_only: bool) -> (Vec<String>, NotCounted) {
    let result = workspace.search(&ScanOptions {
        count_lines: true,
        claude_only,
        ..options()
    });
    let lines = result.lines.expect("the search must count rows");
    let [repository] = &lines[..] else {
        panic!("the workspace must hold one repository: {lines:?}");
    };
    let mut subjects: Vec<_> = repository
        .commits
        .iter()
        .map(|counted| counted.commit.subject().to_string())
        .collect();
    subjects.sort();
    (subjects, repository.not_counted)
}

#[test]
fn a_merge_commit_does_not_count() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    a.commit(january(5, 9)).message("base").create();
    a.point("refs/heads/side", a.tip("refs/heads/main"));
    let side = a
        .commit(january(5, 10))
        .on("refs/heads/side")
        .message("side")
        .write("side.rs", "fn side() {}\n")
        .create();
    a.commit(january(5, 11))
        .message("merge")
        .merge(side)
        .write("side.rs", "fn side() {}\n")
        .create();

    assert_eq!(
        counted(&workspace, false),
        (
            vec!["base".to_string(), "side".to_string()],
            NotCounted::default()
        )
    );
}

/// A squash commit repeats the commits of its branch. It counts only when the
/// branch is gone, because those commits are then gone too.
#[test]
fn a_squash_commit_counts_in_place_of_a_branch_that_is_gone() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    a.commit(january(5, 9)).message("base").create();
    a.point("refs/heads/local", a.tip("refs/heads/main"));
    a.point(
        "refs/remotes/origin/feature/remote",
        a.tip("refs/heads/main"),
    );
    // The name of a remote can hold a slash too.
    a.repo
        .remote("fork/tim", "https://example.com/a.git")
        .expect("the remote must be added");
    a.point("refs/remotes/fork/tim/forked", a.tip("refs/heads/main"));
    for branch in ["local", "feature/remote", "forked", "gone"] {
        a.commit(january(6, 9))
            .committer(GITHUB)
            .message(&format!("squash of {branch}\n\nWhy.\n\nBranch: {branch}\n"))
            .create();
    }
    // An indented line is a quotation, and not the line of this commit.
    a.commit(january(6, 10))
        .committer(GITHUB)
        .message("squash with an example\n\nBranch: gone\n\n    Branch: local\n")
        .create();

    assert_eq!(
        counted(&workspace, false),
        (
            ["base", "squash of gone", "squash with an example"]
                .map(str::to_string)
                .to_vec(),
            NotCounted {
                branch_exists: 3,
                ..NotCounted::default()
            }
        )
    );
}

/// A line `Branch:` alone does not make a squash commit, and the committer alone
/// does not either.
#[test]
fn a_commit_is_a_squash_commit_only_with_the_committer_and_the_line() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    a.commit(january(5, 9))
        .message("not from GitHub\n\nBranch: main\n")
        .create();
    a.commit(january(5, 10))
        .committer(GITHUB)
        .message("no line\n\nThe text Branch: main is in a sentence.\n")
        .create();
    a.commit(january(5, 11))
        .committer(GITHUB)
        .message("no name\n\nBranch:\n")
        .create();

    let (subjects, not_counted) = counted(&workspace, false);
    assert_eq!(subjects, ["no line", "no name", "not from GitHub"]);
    assert_eq!(not_counted, NotCounted::default());
    // With `--claude`, the footer gives each squash commit that has no trailer.
    assert_eq!(
        counted(&workspace, true),
        (Vec::new(), NotCounted::default())
    );
}

#[test]
fn claude_reports_the_squash_commits_with_no_trailer() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    a.commit(january(5, 9)).message("by hand").create();
    a.commit(january(5, 10))
        .message(&format!("by Claude\n\n{TRAILER}\n"))
        .create();
    a.commit(january(6, 9))
        .committer(GITHUB)
        .message(&format!("trailer, gone\n\nBranch: one\n\n{TRAILER}\n"))
        .write("one.rs", "one\n")
        .create();
    a.commit(january(6, 10))
        .committer(GITHUB)
        .message("no trailer, gone\n\nBranch: two\n")
        .write("two.rs", "one\ntwo\n")
        .write("tests/two.rs", "one\n")
        .create();
    a.commit(january(6, 11))
        .committer(GITHUB)
        .message("no trailer, also gone\n\nBranch: three\n")
        .write("three.rs", "one\ntwo\n")
        .create();
    a.commit(january(6, 12))
        .committer(GITHUB)
        .message("no trailer, exists\n\nBranch: main\n")
        .create();

    assert_eq!(
        counted(&workspace, true),
        (
            vec!["by Claude".to_string(), "trailer, gone".to_string()],
            NotCounted {
                branch_exists: 1,
                no_trailer: 2,
                no_trailer_rows: 5,
            }
        )
    );

    let (subjects, not_counted) = counted(&workspace, false);
    assert_eq!(subjects.len(), 5);
    assert_eq!(
        not_counted,
        NotCounted {
            branch_exists: 1,
            ..NotCounted::default()
        }
    );
}

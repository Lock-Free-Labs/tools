//! Holds the filters of a search: `--claude` and `--exclude-repo`.

use crate::support::{january, options, Workspace};
use clap::Parser;
use gitrdun::cli::Args;
use gitrdun::git::{ScanOptions, SearchResult};
use globset::Glob;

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
            "1 trailer",
            "2 other case",
            "3 a paragraph after it",
            "4 one of two",
        ]
    );
    assert_eq!(subjects(&workspace.search(&options())).len(), 8);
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

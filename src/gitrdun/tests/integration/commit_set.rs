//! Holds which commits a search finds: each commit of each repository comes one
//! time, under the path of the main worktree.

use crate::support::{january, options, search, Workspace};
use gitrdun::git::{ScanOptions, SearchResult};
use std::path::PathBuf;

/// Each repository of `result` with the count of its commits, in path order.
fn commit_counts(result: &SearchResult) -> Vec<(PathBuf, usize)> {
    let mut counts: Vec<_> = result
        .repositories
        .iter()
        .map(|(path, commits)| (path.clone(), commits.len()))
        .collect();
    counts.sort();
    counts
}

#[test]
fn the_git_directory_is_not_a_second_repository() {
    let workspace = Workspace::new();
    workspace.three_commits("a");

    assert_eq!(
        commit_counts(&workspace.search(&options())),
        [(workspace.path().join("a"), 3)]
    );
}

#[test]
fn a_commit_on_two_branches_comes_one_time() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.point("refs/heads/second", a.tip("refs/heads/main"));

    let all = ScanOptions {
        search_all_branches: true,
        ..options()
    };
    assert_eq!(
        commit_counts(&workspace.search(&all)),
        [(workspace.path().join("a"), 3)]
    );
}

#[test]
fn a_linked_worktree_is_not_a_second_repository() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.worktree("linked", &workspace.path().join("linked"));

    assert_eq!(
        commit_counts(&workspace.search(&options())),
        [(workspace.path().join("a"), 3)]
    );
}

#[test]
fn a_linked_worktree_alone_gives_the_path_of_the_main_worktree() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    let linked = workspace.path().join("linked");
    a.worktree("linked", &linked);

    assert_eq!(
        commit_counts(&search(&[linked], &options())),
        [(workspace.path().join("a"), 3)]
    );
}

#[test]
fn two_search_paths_that_hold_one_repository_give_it_one_time() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("main/a");
    std::fs::create_dir(workspace.path().join("worktrees")).expect("a directory must be made");
    a.worktree("linked", &workspace.path().join("worktrees/linked"));

    let paths = ["main", "worktrees"].map(|name| workspace.path().join(name));
    assert_eq!(
        commit_counts(&search(&paths, &options())),
        [(workspace.path().join("main/a"), 3)]
    );
}

/// The `HEAD` of each worktree is a start point, also without `--all`.
#[test]
fn the_head_of_a_linked_worktree_adds_its_commits() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.worktree("linked", &workspace.path().join("linked"));
    a.commit(january(6, 9)).on("refs/heads/linked").create();
    a.point("refs/heads/other", a.tip("refs/heads/main"));
    a.commit(january(6, 10)).on("refs/heads/other").create();

    assert_eq!(
        commit_counts(&workspace.search(&options())),
        [(workspace.path().join("a"), 4)],
        "the commit of `other` must stay out, because no worktree is on it"
    );
}

/// After a rebase, the author time of a commit can be much older than its commit
/// time. The walk goes on past such a commit.
#[test]
fn an_old_author_time_does_not_stop_the_walk() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    a.commit(january(1, 9)).message("before the range").create();
    for hour in 9..12 {
        a.commit(january(15, hour)).message("in the range").create();
    }
    a.commit(january(15, 12))
        .authored(january(2, 12))
        .message("rebased")
        .create();

    let result = workspace.search(&options());
    assert_eq!(commit_counts(&result), [(workspace.path().join("a"), 3)]);
    for commit in result.repositories.values().flatten() {
        assert!(commit.message.ends_with("in the range"), "{commit:?}");
    }
}

#[test]
fn a_nested_repository_needs_find_nested() {
    let workspace = Workspace::new();
    workspace.three_commits("outer");
    workspace.three_commits("outer/deep/inner");

    assert_eq!(
        commit_counts(&workspace.search(&options())),
        [(workspace.path().join("outer"), 3)]
    );

    let nested = ScanOptions {
        find_nested: true,
        ..options()
    };
    assert_eq!(
        commit_counts(&workspace.search(&nested)),
        [
            (workspace.path().join("outer"), 3),
            (workspace.path().join("outer/deep/inner"), 3),
        ]
    );
}

#[test]
fn a_bare_repository_and_its_worktree_give_the_path_of_the_bare_one() {
    let workspace = Workspace::new();
    let source = workspace.three_commits("source");
    let bare = git2::build::RepoBuilder::new()
        .bare(true)
        .clone(
            source.repo.path().to_str().expect("a UTF-8 path"),
            &workspace.path().join("bare.git"),
        )
        .expect("the bare clone must be made");
    bare.worktree("linked", &workspace.path().join("linked"), None)
        .expect("the worktree must be added");

    let paths = ["bare.git", "linked"].map(|name| workspace.path().join(name));
    assert_eq!(
        commit_counts(&search(&paths, &options())),
        [(workspace.path().join("bare.git"), 3)]
    );
}

/// The walk of `libgit2` reads the whole history before it gives the first
/// commit, thus one missing commit takes away all of them.
#[test]
fn a_history_with_a_missing_commit_is_reported() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    let oldest = a
        .repo
        .revparse_single("main~2")
        .expect("the first commit must exist")
        .id()
        .to_string();
    let (directory, file) = oldest.split_at(2);
    std::fs::remove_file(a.repo.path().join("objects").join(directory).join(file))
        .expect("the object must be a loose one");

    let result = workspace.search(&options());
    let path = workspace.path().join("a").display().to_string();
    assert!(
        matches!(&result.inaccessible_dirs[..], [failure] if failure.starts_with(&path)),
        "the report must name the repository: {:?}",
        result.inaccessible_dirs
    );

    let ignore = ScanOptions {
        ignore_failures: true,
        ..options()
    };
    assert_eq!(
        workspace.search(&ignore).inaccessible_dirs,
        Vec::<String>::new()
    );
}

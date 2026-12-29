//! Holds which commits a search finds: each commit of each repository comes one
//! time, under the path of the main worktree.

use crate::support::{january, options, search, search_until, Workspace};
use git2::FileMode;
use gitrdun::git::{ScanOptions, SearchResult};
use std::path::PathBuf;

/// Each repository of `result` with the count of its commits, in path order.
fn commit_counts(result: &SearchResult) -> Vec<(PathBuf, usize)> {
    let listed = result
        .repositories
        .iter()
        .map(|(path, commits)| (path.clone(), commits.len()));
    let counted = result
        .lines
        .iter()
        .flatten()
        .map(|repository| (repository.path.clone(), repository.commits.len()));
    let mut counts: Vec<_> = listed.chain(counted).collect();
    counts.sort();
    counts
}

fn with_lines(options: ScanOptions) -> ScanOptions {
    ScanOptions {
        count_lines: true,
        ..options
    }
}

/// Makes sure that a search of `paths` finds the `expected` commits. Each path is
/// below `workspace`.
fn assert_commits(
    workspace: &Workspace,
    paths: &[&str],
    options: &ScanOptions,
    expected: &[(&str, usize)],
) {
    let paths: Vec<_> = paths
        .iter()
        .map(|path| workspace.path().join(path))
        .collect();
    let expected: Vec<_> = expected
        .iter()
        .map(|(path, count)| (workspace.path().join(path), *count))
        .collect();
    assert_eq!(
        commit_counts(&search(&paths, options)),
        expected,
        "with {options:?}"
    );
}

/// Makes sure that `--lines` does not change the commits of a search.
fn assert_commits_in_both_modes(
    workspace: &Workspace,
    paths: &[&str],
    options: ScanOptions,
    expected: &[(&str, usize)],
) {
    assert_commits(workspace, paths, &options, expected);
    assert_commits(workspace, paths, &with_lines(options), expected);
}

#[test]
fn the_git_directory_is_not_a_second_repository() {
    let workspace = Workspace::new();
    workspace.three_commits("a");

    assert_commits_in_both_modes(&workspace, &["."], options(), &[("a", 3)]);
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
    assert_commits_in_both_modes(&workspace, &["."], all, &[("a", 3)]);
}

#[test]
fn a_linked_worktree_is_not_a_second_repository() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.worktree("linked", &workspace.path().join("linked"));

    assert_commits_in_both_modes(&workspace, &["."], options(), &[("a", 3)]);
}

#[test]
fn a_linked_worktree_alone_gives_the_path_of_the_main_worktree() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.worktree("linked", &workspace.path().join("linked"));

    assert_commits_in_both_modes(&workspace, &["linked"], options(), &[("a", 3)]);
}

#[test]
fn two_search_paths_that_hold_one_repository_give_it_one_time() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("main/a");
    std::fs::create_dir(workspace.path().join("worktrees")).expect("a directory must be made");
    a.worktree("linked", &workspace.path().join("worktrees/linked"));

    assert_commits_in_both_modes(
        &workspace,
        &["main", "worktrees"],
        options(),
        &[("main/a", 3)],
    );
}

/// A person can commit the work of a different person, thus the author decides,
/// not the committer.
#[test]
fn a_commit_of_a_different_author_does_not_count() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.commit(january(5, 12))
        .author("other@example.com")
        .create();

    assert_commits_in_both_modes(&workspace, &["."], options(), &[("a", 3)]);

    let each_author = ScanOptions {
        filter_by_user: false,
        ..options()
    };
    assert_commits_in_both_modes(&workspace, &["."], each_author, &[("a", 4)]);
}

/// The end is in the range, thus the commit at the end counts.
#[test]
fn a_commit_after_the_end_does_not_count() {
    let workspace = Workspace::new();
    workspace.three_commits("a");

    for options in [options(), with_lines(options())] {
        let result = search_until(&[workspace.path()], Some(january(5, 10)), &options);

        assert_eq!(
            commit_counts(&result),
            [(workspace.path().join("a"), 2)],
            "with {options:?}"
        );
    }
}

/// The `HEAD` of each worktree is a start point, also without `--all`. No
/// worktree is on the branch `other`, thus only `--all` finds its commit, and
/// `--lines` implies `--all`.
#[test]
fn the_head_of_a_linked_worktree_adds_its_commits() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.worktree("linked", &workspace.path().join("linked"));
    a.commit(january(6, 9)).on("refs/heads/linked").create();
    a.point("refs/heads/other", a.tip("refs/heads/main"));
    a.commit(january(6, 10)).on("refs/heads/other").create();

    assert_commits(&workspace, &["."], &options(), &[("a", 4)]);
    assert_commits(&workspace, &["."], &with_lines(options()), &[("a", 5)]);
}

/// A branch that a cleanup removed locally is often still a remote-tracking
/// branch. Only `--lines` starts from it.
#[test]
fn lines_starts_from_each_remote_tracking_branch() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.point("refs/remotes/origin/issue-1", a.tip("refs/heads/main"));
    a.commit(january(6, 9))
        .on("refs/remotes/origin/issue-1")
        .create();

    let all = ScanOptions {
        search_all_branches: true,
        ..options()
    };
    assert_commits(&workspace, &["."], &all, &[("a", 3)]);
    assert_commits(&workspace, &["."], &with_lines(options()), &[("a", 4)]);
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

    assert_commits_in_both_modes(&workspace, &["."], options(), &[("a", 3)]);
    for commit in search(&[workspace.path()], &options())
        .repositories
        .values()
        .flatten()
    {
        assert!(commit.message.ends_with("in the range"), "{commit:?}");
    }
}

#[test]
fn a_nested_repository_needs_find_nested() {
    let workspace = Workspace::new();
    workspace.three_commits("outer");
    workspace.three_commits("outer/deep/inner");

    assert_commits_in_both_modes(&workspace, &["."], options(), &[("outer", 3)]);

    let nested = ScanOptions {
        find_nested: true,
        ..options()
    };
    assert_commits_in_both_modes(
        &workspace,
        &["."],
        nested,
        &[("outer", 3), ("outer/deep/inner", 3)],
    );
}

/// A person who names a path wants a search of it, also when the walk skips a
/// directory with that name.
#[test]
fn a_search_path_is_never_skipped() {
    let workspace = Workspace::new();
    workspace.three_commits("build");

    assert_commits_in_both_modes(&workspace, &["build"], options(), &[("build", 3)]);
}

#[test]
fn find_nested_does_not_go_into_a_skipped_directory() {
    let workspace = Workspace::new();
    workspace.three_commits("outer");
    workspace.three_commits("outer/vendor/inner");

    let nested = ScanOptions {
        find_nested: true,
        ..options()
    };
    assert_commits_in_both_modes(&workspace, &["."], nested, &[("outer", 3)]);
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

    assert_commits_in_both_modes(
        &workspace,
        &["bare.git", "linked"],
        options(),
        &[("bare.git", 3)],
    );
}

/// The path of the repository `name`, as a failure starts with it.
fn path_of(workspace: &Workspace, name: &str) -> String {
    workspace.path().join(name).display().to_string()
}

/// Makes sure that the report holds one failure for each of `starts`, in order.
fn assert_failures(result: &SearchResult, starts: &[String]) {
    let failures = &result.inaccessible_dirs;
    assert!(
        failures.len() == starts.len()
            && failures
                .iter()
                .zip(starts)
                .all(|(failure, start)| failure.starts_with(start)),
        "the report must hold {starts:?}: {failures:?}"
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
        .id();
    a.lose(oldest);

    assert_failures(&workspace.search(&options()), &[path_of(&workspace, "a")]);

    let ignore = ScanOptions {
        ignore_failures: true,
        ..options()
    };
    assert_eq!(
        workspace.search(&ignore).inaccessible_dirs,
        Vec::<String>::new()
    );
}

#[test]
fn a_commit_with_a_missing_file_is_reported() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    let file = a.repo.blob(b"let a = 1;\n").expect("the file must write");
    a.commit(january(5, 13))
        .entry("a.rs", file, FileMode::Blob)
        .create();
    a.lose(file);

    assert_failures(
        &workspace.search(&with_lines(options())),
        &[path_of(&workspace, "a")],
    );
}

/// `HEAD` of a new repository names a branch with no commit.
#[test]
fn a_repository_with_no_commit_is_not_a_failure() {
    let workspace = Workspace::new();
    workspace.repository("new");

    for options in [options(), with_lines(options())] {
        assert_failures(&workspace.search(&options), &[]);
    }
}

/// Git gives the same error code for a lost commit and for a missing name, but
/// only a branch with no commit is not a failure.
#[test]
fn a_head_that_names_a_lost_commit_is_reported() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.lose(a.tip("refs/heads/main"));
    let path = path_of(&workspace, "a");
    let head = format!("{path} (git error: ");

    assert_failures(&workspace.search(&options()), std::slice::from_ref(&head));
    // `--lines` also starts from the branch that `HEAD` names.
    assert_failures(
        &workspace.search(&with_lines(options())),
        &[head, format!("{path}, branch main (git error: ")],
    );
}

#[test]
fn a_branch_with_a_lost_tip_is_reported_and_the_other_branches_are_read() {
    let all = ScanOptions {
        search_all_branches: true,
        ..options()
    };
    let cases = [
        ("refs/heads/lost", "lost", all),
        ("refs/heads/lost", "lost", with_lines(options())),
        (
            "refs/remotes/origin/lost",
            "origin/lost",
            with_lines(options()),
        ),
    ];
    for (reference, branch, options) in cases {
        let workspace = Workspace::new();
        let a = workspace.three_commits("a");
        a.point(reference, a.tip("refs/heads/main"));
        a.lose(a.commit(january(6, 9)).on(reference).create());

        let result = workspace.search(&options);

        let path = path_of(&workspace, "a");
        assert_failures(&result, &[format!("{path}, branch {branch} (git error: ")]);
        assert_eq!(
            commit_counts(&result),
            [(workspace.path().join("a"), 3)],
            "with {options:?}"
        );
    }
}

/// `origin/HEAD` often names a remote branch that is gone. No commit is lost.
#[test]
fn a_symbolic_ref_that_names_no_reference_is_not_a_failure() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.repo
        .reference_symbolic(
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/gone",
            true,
            "fixture",
        )
        .expect("the symbolic reference must write");

    let result = workspace.search(&with_lines(options()));

    assert_eq!(result.inaccessible_dirs, Vec::<String>::new());
    assert_eq!(commit_counts(&result), [(workspace.path().join("a"), 3)]);
}

#[test]
fn a_repository_that_git_cannot_open_is_reported() {
    let workspace = Workspace::new();
    workspace.three_commits("a");
    let broken = workspace.three_commits("broken");
    std::fs::write(broken.repo.path().join("config"), "[core\n").expect("the config must write");

    for options in [options(), with_lines(options())] {
        let result = workspace.search(&options);

        assert_failures(&result, &[path_of(&workspace, "broken")]);
        assert_eq!(
            commit_counts(&result),
            [(workspace.path().join("a"), 3)],
            "with {options:?}"
        );
    }
}

/// The `.git` file of a linked worktree names a directory in its main worktree.
#[test]
fn a_linked_worktree_whose_main_worktree_moved_is_reported() {
    let workspace = Workspace::new();
    let a = workspace.three_commits("a");
    a.worktree("linked", &workspace.path().join("linked"));
    std::fs::rename(workspace.path().join("a"), workspace.path().join("moved"))
        .expect("the main worktree must move");

    let result = search(&[workspace.path().join("linked")], &options());

    assert_failures(&result, &[path_of(&workspace, "linked")]);
}

#[cfg(unix)]
#[test]
fn a_git_entry_that_is_a_broken_link_is_reported() {
    let workspace = Workspace::new();
    let broken = workspace.path().join("broken");
    std::fs::create_dir(&broken).expect("the directory must be made");
    std::os::unix::fs::symlink(workspace.path().join("gone"), broken.join(".git"))
        .expect("the link must be made");

    // `libgit2` gives this error, and the walk of the directory gives a second one.
    let failures = workspace.search(&options()).inaccessible_dirs;
    let failure = format!("{} (git error: ", path_of(&workspace, "broken"));
    assert!(
        failures.iter().any(|one| one.starts_with(&failure)),
        "{failures:?}"
    );
}

/// Moves the git directory of the repository at `worktree` to `git_dir`, as
/// `git init --separate-git-dir` does. Both paths are below `workspace`.
fn separate_git_dir(workspace: &Workspace, worktree: &str, git_dir: &str) {
    let worktree = workspace.path().join(worktree);
    let git_dir = workspace.path().join(git_dir);
    std::fs::create_dir_all(git_dir.parent().expect("a parent directory"))
        .expect("the directory must be made");
    std::fs::rename(worktree.join(".git"), &git_dir).expect("the git directory must move");
    std::fs::write(
        worktree.join(".git"),
        format!("gitdir: {}\n", git_dir.display()),
    )
    .expect("the .git file must write");
}

/// The walk goes into the link, because its name is not `.git`.
#[cfg(unix)]
#[test]
fn a_link_to_a_git_directory_gives_the_path_of_the_worktree() {
    let workspace = Workspace::new();
    workspace.three_commits("elsewhere/a");
    let search_path = workspace.path().join("search");
    std::fs::create_dir(&search_path).expect("the directory must be made");
    std::os::unix::fs::symlink(
        workspace.path().join("elsewhere/a/.git"),
        search_path.join("x-git"),
    )
    .expect("the link must be made");

    assert_commits_in_both_modes(&workspace, &["search"], options(), &[("elsewhere/a", 3)]);
}

/// The order of the walk is not known, thus the git directory has a name on each
/// side of the name of the worktree.
#[test]
fn a_separate_git_directory_and_its_worktree_give_the_path_of_the_worktree() {
    for git_dir in ["1-git", "9-git"] {
        let workspace = Workspace::new();
        workspace.three_commits("a");
        separate_git_dir(&workspace, "a", git_dir);

        assert_commits_in_both_modes(&workspace, &["."], options(), &[("a", 3)]);
    }
}

/// `libgit2` names the parent of a separate git directory as its worktree. Here
/// that parent is a different repository.
#[test]
fn a_separate_git_directory_alone_gives_its_own_path() {
    let workspace = Workspace::new();
    workspace.three_commits("a");
    workspace.repository("store");
    separate_git_dir(&workspace, "a", "store/a-git");

    assert_commits_in_both_modes(
        &workspace,
        &["store/a-git"],
        options(),
        &[("store/a-git", 3)],
    );
}

/// A rebase gives many commits the same second. The walk of the scan gives the
/// heads of nested worktrees from the outer one to the inner one, thus the two
/// layouts give the heads in two orders.
#[test]
fn the_order_of_the_commits_does_not_depend_on_the_order_of_the_worktrees() {
    let subjects = |outer: &str, inner: &str| -> Vec<String> {
        let workspace = Workspace::new();
        let a = workspace.three_commits("a");
        let outer_path = workspace.path().join(outer);
        a.worktree(outer, &outer_path);
        a.worktree(inner, &outer_path.join(inner));
        for branch in ["x", "y"] {
            a.commit(january(6, 9))
                .on(&format!("refs/heads/{branch}"))
                .message(branch)
                .create();
        }

        let nested = ScanOptions {
            find_nested: true,
            ..options()
        };
        search(&[outer_path], &nested)
            .repositories
            .into_values()
            .flatten()
            .map(|commit| commit.full_message)
            .collect()
    };

    let x_outside = subjects("x", "y");

    assert_eq!(x_outside.len(), 5, "{x_outside:?}");
    assert_eq!(x_outside, subjects("y", "x"));
}

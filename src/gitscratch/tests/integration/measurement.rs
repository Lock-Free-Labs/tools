//! `Measurement` owns the sequence that `grind`, `grime` and `gsw` each held a
//! copy of, so these tests hold the sequence: which question comes first, what
//! a refusal says, and what a replay leaves behind.

use std::path::Path;

use gitscratch::testing::{
    conflicting_repo, default_branch_choice_repo, not_a_repository, TestRepo,
};
use gitscratch::{Measurement, Operation, Uncommitted, DEFAULT_BRANCHES};

/// Each operation, for a test of a rule that is the same for all of them.
///
/// The new base is `main`, so a test that uses this list needs a repository
/// with that branch.
const EACH_OPERATION: [Operation<'static>; 3] = [
    Operation::Rebase,
    Operation::RebaseOnto("main"),
    Operation::Merge,
];

/// The refusal of `prepare`, with each cause in its chain.
fn refusal(workdir: &Path, operation: Operation<'_>, named: Option<&str>) -> String {
    let error = Measurement::prepare(workdir, operation, named)
        .map(|measurement| measurement.branch().to_owned())
        .expect_err("the fixture has a question with no answer");
    format!("{error:#}")
}

#[test]
fn prepare_chooses_the_default_branch_when_the_caller_named_none() {
    for (candidates, expected) in [
        (&["main"][..], "main"),
        (&["master"][..], "master"),
        (&["main", "master"][..], "main"),
    ] {
        let repo = default_branch_choice_repo(candidates);

        let measurement = Measurement::prepare(repo.path(), Operation::Rebase, None)
            .expect("the fixture has a default branch");

        assert_eq!(measurement.branch(), expected, "candidates: {candidates:?}");
    }
}

#[test]
fn prepare_keeps_the_branch_that_the_caller_named() {
    let repo = default_branch_choice_repo(&["main", "master"]);

    let measurement = Measurement::prepare(repo.path(), Operation::Merge, Some("master"))
        .expect("the named branch resolves");

    assert_eq!(measurement.branch(), "master");
}

#[test]
fn prepare_refuses_a_repository_with_no_default_branch_and_names_each_candidate() {
    let repo = default_branch_choice_repo(&[]);

    let refusal = refusal(repo.path(), Operation::Rebase, None);

    assert!(
        refusal.contains("no default branch resolves here"),
        "the refusal does not say why: {refusal}"
    );
    for candidate in DEFAULT_BRANCHES {
        assert!(
            refusal.contains(candidate),
            "the refusal does not name {candidate}: {refusal}"
        );
    }
}

/// A typing error in a name gets an answer about that name. An answer about the
/// default branch describes a choice that the run never made.
#[test]
fn prepare_refuses_a_named_branch_that_does_not_exist_by_its_name() {
    let repo = default_branch_choice_repo(&["main"]);

    let refusal = refusal(repo.path(), Operation::Merge, Some("mian"));

    assert!(
        refusal.contains("could not resolve 'mian' to a commit"),
        "the refusal does not name the branch: {refusal}"
    );
    assert!(
        !refusal.contains("no default branch"),
        "the refusal is about a default that nobody asked for: {refusal}"
    );
}

#[test]
fn prepare_refuses_a_directory_that_is_not_a_repository() {
    let outside = not_a_repository();

    let refusal = refusal(outside.path(), Operation::Rebase, None);

    assert!(
        refusal.contains("is not inside a git repository"),
        "the refusal does not say why: {refusal}"
    );
}

/// HEAD is the one revision that the user does not type, so its refusal is the
/// one that a sequence can forget. The branch that this test names does not
/// exist either, so the words also show that HEAD is the first question.
#[test]
fn prepare_refuses_an_empty_repository_in_the_words_of_the_operation() {
    let repo = TestRepo::init();
    let replay = "a replay starts from HEAD, and there is no commit at HEAD to start from \
                  - an empty repository, or a branch nothing has been committed to yet";
    let merge = "a merge starts from HEAD, and there is no commit at HEAD to merge into \
                 - an empty repository, or a branch nothing has been committed to yet";

    for (operation, words) in EACH_OPERATION.into_iter().zip([replay, replay, merge]) {
        let refusal = refusal(repo.path(), operation, Some("mian"));

        assert!(
            refusal.starts_with(words),
            "{operation:?}: the refusal has other words: {refusal}"
        );
        assert!(
            refusal.contains("could not resolve 'HEAD' to a commit"),
            "{operation:?}: the refusal lost its cause: {refusal}"
        );
    }
}

/// The count belongs to the moment of `prepare`, before any scratch worktree
/// exists. A `TMPDIR` under the repository puts a scratch worktree inside it,
/// and a count that is read later then includes that worktree.
#[test]
fn prepare_counts_the_uncommitted_files_one_time() {
    let repo = default_branch_choice_repo(&["main"]);
    let clean =
        Measurement::prepare(repo.path(), Operation::Rebase, None).expect("prepare the clean tree");

    repo.write_file("one.txt", "never committed\n");
    repo.write_file("two.txt", "never committed\n");
    let dirty =
        Measurement::prepare(repo.path(), Operation::Rebase, None).expect("prepare the dirty tree");

    assert_eq!(dirty.uncommitted(), Uncommitted::new(2));
    assert_eq!(
        clean.uncommitted(),
        Uncommitted::new(0),
        "a value that was prepared before the edits read the tree again"
    );
}

/// `git status` cannot run in a bare repository, but a replay can. So a count
/// that cannot be read costs the note and not the answer.
#[test]
fn prepare_accepts_a_repository_with_no_working_tree() {
    let bare = conflicting_repo().bare_clone("left");

    let measurement = Measurement::prepare(bare.path(), Operation::Rebase, Some("right"))
        .expect("a replay needs no working tree");

    assert_eq!(measurement.uncommitted(), Uncommitted::new(0));
}

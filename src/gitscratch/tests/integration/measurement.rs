//! `Measurement` owns the sequence that `grind`, `grime` and `gsw` each held a
//! copy of, so these tests hold the sequence: which question comes first, what
//! a refusal says, and what a replay leaves behind.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gitscratch::testing::{
    conflicting_repo, contested_region_repo, default_branch_choice_repo, not_a_repository,
    squash_merged_parent_repo, TestRepo,
};
use gitscratch::{
    Capture, Conflicts, Files, Hunks, Measurement, Operation, Phase, ReplayObserver,
    ReplayProgress, Stops, Uncommitted, DEFAULT_BRANCHES,
};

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

/// `main` is the name that almost every run means. `master` is the older name,
/// and many repositories still have only that one. A repository with both names
/// is one that somebody renamed, so the new name wins.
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

/// The default saves the user a name, and it never replaces the name that they
/// did give.
#[test]
fn prepare_keeps_the_branch_that_the_caller_named() {
    let repo = default_branch_choice_repo(&["main", "master"]);

    let measurement = Measurement::prepare(repo.path(), Operation::Merge, Some("master"))
        .expect("the named branch resolves");

    assert_eq!(measurement.branch(), "master");
}

/// The refusal names each candidate, because the default branch of this
/// repository has a third name. It is not a fall back to HEAD: a replay of HEAD
/// onto HEAD is clean in each repository, which is a wrong answer.
///
/// It also carries why the first candidate failed. A branch that is not there and
/// a branch that git cannot read both fail to resolve. Without the cause, a
/// person reads "no default branch resolves here" next to a `main` that
/// `git branch` lists.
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
    let first = DEFAULT_BRANCHES[0];
    assert!(
        refusal.contains(&format!("could not resolve '{first}' to a commit")),
        "the refusal lost the reason of the first candidate: {refusal}"
    );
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

/// How many worktrees the repository at `path` has registered, the main
/// worktree included.
fn worktrees(path: &Path) -> usize {
    let output = childenv::fixture_command("git")
        .args(["worktree", "list", "--porcelain"])
        .current_dir(path)
        .output()
        .expect("list the worktrees of the fixture");
    assert!(output.status.success(), "git refused to list the worktrees");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.starts_with("worktree "))
        .count()
}

/// An observer that keeps each phase, with the count of the worktrees that were
/// registered at that moment.
struct Phases {
    repo: PathBuf,
    seen: Mutex<Vec<(Phase, usize)>>,
}

impl Phases {
    fn of(repo: &TestRepo) -> Arc<Self> {
        Arc::new(Self {
            repo: repo.path().to_path_buf(),
            seen: Mutex::new(Vec::new()),
        })
    }

    /// A copy of the phases so far.
    fn seen(&self) -> Vec<(Phase, usize)> {
        self.seen.lock().expect("the lock of the phases").clone()
    }
}

impl ReplayObserver for Phases {
    fn report(&self, progress: ReplayProgress) {
        if let ReplayProgress::Phase(phase) = progress {
            let registered = worktrees(&self.repo);
            self.seen
                .lock()
                .expect("the lock of the phases")
                .push((phase, registered));
        }
    }
}

/// The three totals of a result, as one value to compare.
fn totals(conflicts: &Conflicts) -> (Hunks, Files, Stops) {
    (conflicts.hunks(), conflicts.files(), conflicts.stops())
}

/// `iterated` rewrites one line three times, and `single` rewrites it one time.
/// So a rebase stops at each of the three commits, and a merge stops one time.
#[test]
fn a_replay_with_a_conflict_gives_the_cost_of_its_own_operation() {
    let repo = contested_region_repo();
    repo.checkout("iterated");
    let measurement = Measurement::prepare(repo.path(), Operation::Rebase, Some("single"))
        .expect("both revisions resolve");

    let rebase = measurement
        .replay(Operation::Rebase)
        .expect("replay the rebase");
    let merge = measurement
        .replay(Operation::Merge)
        .expect("replay the merge");

    assert_eq!(rebase.stops(), Stops::new(3));
    assert_eq!(rebase.files(), Files::new(1));
    assert_eq!(
        totals(&merge),
        (Hunks::new(1), Files::new(1), Stops::new(1))
    );
}

#[test]
fn a_replay_with_no_conflict_is_clean_for_each_operation() {
    let repo = default_branch_choice_repo(&["main"]);
    let measurement = Measurement::prepare(repo.path(), Operation::Rebase, None)
        .expect("the fixture has a default branch");

    for operation in EACH_OPERATION {
        let conflicts = measurement
            .replay(operation)
            .unwrap_or_else(|error| panic!("{operation:?}: {error:#}"));

        assert!(conflicts.is_clean(), "{operation:?}: {conflicts:?}");
    }
}

/// `main` holds the squash of `parent`. So a rebase of `child` onto `main` also
/// replays the commits of `parent`, and it reports conflicts that are not
/// there. The two-revision form replays only the commits of `child`.
#[test]
fn a_rebase_onto_a_new_base_replays_only_the_commits_after_the_branch() {
    let repo = squash_merged_parent_repo();
    repo.checkout("child");

    let plain = Measurement::prepare(repo.path(), Operation::Rebase, Some("main"))
        .and_then(|measurement| measurement.replay(Operation::Rebase))
        .expect("replay the plain rebase");
    let onto = Measurement::prepare(repo.path(), Operation::RebaseOnto("main"), Some("parent"))
        .and_then(|measurement| measurement.replay(Operation::RebaseOnto("main")))
        .expect("replay the rebase onto the new base");

    assert!(
        !plain.is_clean(),
        "the plain rebase has no false conflict, so the two forms cannot be told apart"
    );
    assert!(onto.is_clean(), "{onto:?}");

    // `contested-child` collides with a line of `main` and with no line of
    // `parent`. So this stop shows that the commits land on the new base.
    repo.checkout("contested-child");
    let contested =
        Measurement::prepare(repo.path(), Operation::RebaseOnto("main"), Some("parent"))
            .and_then(|measurement| measurement.replay(Operation::RebaseOnto("main")))
            .expect("replay the contested rebase onto the new base");

    assert_eq!(
        totals(&contested),
        (Hunks::new(1), Files::new(1), Stops::new(1))
    );
}

/// `gsw` replays with no observer, and the tools with a progress display replay
/// with one. The two entrances must give one answer.
#[test]
fn an_observer_and_a_capture_do_not_change_the_cost() {
    let repo = contested_region_repo();
    repo.checkout("iterated");
    let measurement = Measurement::prepare(repo.path(), Operation::Rebase, Some("single"))
        .expect("both revisions resolve");

    for (operation, stops) in [(Operation::Rebase, 3), (Operation::Merge, 1)] {
        let plain = measurement.replay(operation).expect("the plain replay");
        for (capture, captured) in [(Capture::Nothing, 0), (Capture::Diffs, stops)] {
            let (conflicts, diffs) = measurement
                .replay_with_progress(operation, capture, Phases::of(&repo))
                .expect("the replay with an observer");

            assert_eq!(conflicts, plain, "{operation:?}, {capture:?}");
            assert_eq!(diffs.len(), captured, "{operation:?}, {capture:?}");
        }
    }
}

/// A replay takes its scratch worktree away again, with a conflict and without
/// one. The phases are the armed control: the worktree was registered while the
/// replay ran, so its absence later is the work of the replay.
///
/// They also hold the seam that the quit test of `gsw` uses. The report of
/// `Phase::Replay` arrives when the scratch worktree exists and the operation
/// has not started.
#[test]
fn no_scratch_worktree_stays_registered_after_a_replay() {
    let conflicted = default_branch_choice_repo(&["main", "master"]);
    for branch in DEFAULT_BRANCHES {
        let measurement = Measurement::prepare(conflicted.path(), Operation::Rebase, Some(branch))
            .expect("both revisions resolve");
        for operation in EACH_OPERATION {
            let phases = Phases::of(&conflicted);

            measurement
                .replay_with_progress(operation, Capture::Nothing, Arc::clone(&phases))
                .unwrap_or_else(|error| panic!("{operation:?} against {branch}: {error:#}"));

            assert_eq!(
                phases.seen().get(..2),
                Some(&[(Phase::CreateScratch, 1), (Phase::Replay, 2)][..]),
                "{operation:?} against {branch}"
            );
            assert_eq!(
                worktrees(conflicted.path()),
                1,
                "{operation:?} against {branch} left its scratch worktree registered"
            );
        }
    }
}

/// The new base is the third revision of a run, and only a replay learns it. It
/// must still resolve before a scratch worktree exists.
#[test]
fn a_new_base_that_does_not_exist_is_refused_before_a_scratch_worktree_exists() {
    let repo = default_branch_choice_repo(&["main"]);
    let measurement = Measurement::prepare(repo.path(), Operation::RebaseOnto("mian"), None)
        .expect("HEAD and the branch resolve");
    let phases = Phases::of(&repo);

    let error = measurement
        .replay_with_progress(
            Operation::RebaseOnto("mian"),
            Capture::Nothing,
            Arc::clone(&phases),
        )
        .map(|(conflicts, _)| conflicts)
        .expect_err("the new base names no commit");

    assert!(
        format!("{error:#}").contains("could not resolve 'mian' to a commit"),
        "the refusal does not name the new base: {error:#}"
    );
    assert_eq!(phases.seen(), [], "a scratch worktree was on its way");
}

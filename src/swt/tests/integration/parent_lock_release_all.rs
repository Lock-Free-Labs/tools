//! `release_all_held_locks`, the release path no destructor can cover.
//!
//! A process that exits from inside a locked region unwinds nothing, so the lock
//! guard's `Drop` never runs. The registry of locks *this* process created is
//! what the signal teardown drains instead, and it is also what keeps that drain
//! honest: a lock file this process did not create is never removed, and a guard
//! still on the stack afterwards must not remove a successor's lock either. A
//! waiter can also reap a held lock and take the path, and that file must stay.
//!
//! **This runs in a process of its own on purpose.** The registry is
//! process-global, so a `release_all_held_locks` call would yank the lock out
//! from under any test holding one concurrently in the same process — cargo runs
//! a binary's tests in threads, and the tests of `parent_lock` hold such locks.
//! So each test starts this binary again on itself alone. One process, one test,
//! no bystanders.

use std::fs::{self, File};

use crate::support::TestRepo;
use gitscratch::testing::{child_ran, run_child_half};
use swt::lock::{release_all_held_locks, with_parent_lock};

/// Basename of the lock file inside the repository's shared git directory.
const LOCK_FILE: &str = "swt.lock";

/// Marks the child half of
/// [`it_drops_the_locks_this_process_holds_and_never_touches_any_other_file`].
const CHILD_MARKER: &str = "SWT_RELEASE_ALL_CHILD";

/// Marks the child half of
/// [`it_leaves_the_lock_of_a_successor_that_replaced_a_held_lock`].
const SUCCESSOR_CHILD_MARKER: &str = "SWT_RELEASE_ALL_SUCCESSOR_CHILD";

/// The token that the lock file of a successor holds.
const SUCCESSOR_OWNER: &[u8] = b"successor-run-token";

/// The path of
/// [`it_drops_the_locks_this_process_holds_and_never_touches_any_other_file`],
/// which its child half runs alone. The compiler does not check this string
/// against the test it names, so `run_child_half` requires the child to say that
/// it ran.
const RELEASE_TEST: &str = "parent_lock_release_all::\
    it_drops_the_locks_this_process_holds_and_never_touches_any_other_file";

/// The path of
/// [`it_leaves_the_lock_of_a_successor_that_replaced_a_held_lock`], with the
/// same rule as [`RELEASE_TEST`].
const SUCCESSOR_TEST: &str = "parent_lock_release_all::\
    it_leaves_the_lock_of_a_successor_that_replaced_a_held_lock";

#[test]
fn it_drops_the_locks_this_process_holds_and_never_touches_any_other_file() {
    run_alone(
        CHILD_MARKER,
        RELEASE_TEST,
        assert_only_the_locks_of_this_process_are_dropped,
    );
}

#[test]
fn it_leaves_the_lock_of_a_successor_that_replaced_a_held_lock() {
    run_alone(
        SUCCESSOR_CHILD_MARKER,
        SUCCESSOR_TEST,
        assert_the_lock_of_a_successor_stays,
    );
}

/// Runs `body` in a process of its own. That process is this test binary, which
/// runs the test at `test_path` alone, with the variable `marker` set.
///
/// # Panics
///
/// Panics when the child half fails, or when it does not run the test.
fn run_alone(marker: &str, test_path: &str, body: fn()) {
    if std::env::var_os(marker).is_some() {
        body();
        child_ran();
        return;
    }

    let outcome = run_child_half(test_path, |child| {
        child.env(marker, "1");
    });
    if let Err(report) = outcome {
        panic!("{report}");
    }
}

/// The child half of the successor test: a waiter replaces the held lock, and
/// then this process releases all of its locks.
///
/// # Panics
///
/// Panics when the lock file of the successor goes away or changes.
fn assert_the_lock_of_a_successor_stays() {
    let repo = TestRepo::new();
    let held = repo.path().join(".git").join(LOCK_FILE);

    with_parent_lock(repo.path(), || {
        // What a waiter does after the staleness window.
        fs::remove_file(&held).expect("the reap of the waiter");
        fs::write(&held, SUCCESSOR_OWNER).expect("the lock of the waiter");

        release_all_held_locks();

        assert_eq!(
            fs::read(&held).ok().as_deref(),
            Some(SUCCESSOR_OWNER),
            "release_all_held_locks removed the lock of a successor"
        );
    });

    assert_eq!(
        fs::read(&held).ok().as_deref(),
        Some(SUCCESSOR_OWNER),
        "the outgoing guard removed the lock of a successor"
    );
}

/// The child half: the only test of its process, so it can drop every lock.
///
/// # Panics
///
/// Panics when a lock of this process stays, or when any other file goes away.
fn assert_only_the_locks_of_this_process_are_dropped() {
    let repo = TestRepo::new();
    let held = repo.path().join(".git").join(LOCK_FILE);

    // A lock file this process never created, in a repository it has no claim
    // on. Standing in for another `swt` run's live lock.
    let other_repo = TestRepo::new();
    let foreign = other_repo.path().join(".git").join(LOCK_FILE);
    File::create(&foreign).expect("foreign lock fixture");

    with_parent_lock(repo.path(), || {
        assert!(
            held.exists(),
            "fixture precondition: the region should hold a lock at {}",
            held.display()
        );

        release_all_held_locks();

        assert!(
            !held.exists(),
            "a lock this process holds must be dropped on the way out"
        );
        assert!(
            foreign.exists(),
            "a lock this process never created must never be removed"
        );

        // With the lock given up, another `swt` is free to take it. Standing one
        // in proves the guard still on this stack cannot delete a file it no
        // longer owns.
        File::create(&held).expect("successor lock fixture");
    });

    assert!(
        held.exists(),
        "the outgoing guard removed a lock it had already given up"
    );
    assert!(foreign.exists(), "a foreign lock was removed after all");
}

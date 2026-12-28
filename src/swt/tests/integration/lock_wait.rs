//! What a `swt` run says while it waits for a lock that a different run holds.
//!
//! A wait with no output looks like a hang. A lock file that a SIGKILL left
//! behind holds each later run, and only a message tells the user why. Each test
//! writes a lock file by hand, which stands for the lock of a different run, and
//! it removes the file after the run said that it waits.
//!
//! Unix only: the signals and the checks are Unix things.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};

use crate::support::running::{scratch, RunningSwt};
use crate::support::{exiting_check, unique, write_swt_check, TestRepo};
use shellquote::shell_quote;

/// The start of the notice of a run that waits for the worktree lock.
const WORKTREE_NOTICE: &str = "Waiting for the worktree lock";

/// The start of the notice of a run that waits for the merge lock.
const MERGE_NOTICE: &str = "Waiting for the parent repo lock";

/// Status a run that SIGTERM ended must report: 128 + 15.
const SIGTERM_STATUS: i32 = 143;

/// Writes the lock file `name` of `repo`, as a different run does. The path
/// comes from the layout of the fixture and not from `swt`.
fn held_lock(repo: &TestRepo, name: &str) -> PathBuf {
    let lock = repo.path().join(".git").join(name);
    fs::write(&lock, "a different run").expect("lock file");
    lock
}

/// Asserts that `stderr` gives `notice` one time, with the command that removes
/// the file of `lock`.
fn assert_one_notice(stderr: &str, notice: &str, lock: &Path) {
    assert_eq!(
        stderr.matches(notice).count(),
        1,
        "the notice must occur exactly one time:\n{stderr}"
    );
    let command = format!("rm -f {}", shell_quote(&lock.to_string_lossy()));
    assert!(
        stderr.contains(&command),
        "the notice must give {command:?}:\n{stderr}"
    );
}

/// The body of a `.swt-check` that announces itself by creating `started`, and
/// then stalls for longer than each wait of a test.
fn stalling_check(started: &Path) -> String {
    format!(
        "#!/bin/sh\n: > {}\nsleep {}\n",
        shell_quote(&started.to_string_lossy()),
        testwait::PARTNER_LIFE.as_secs()
    )
}

#[test]
fn a_create_that_waits_for_the_worktree_lock_says_so() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    let lock = held_lock(&repo, "swt-worktrees.lock");

    let mut run = RunningSwt::spawn(repo.path(), &["create", &unique("waits")], None);
    run.wait_for_stderr(WORKTREE_NOTICE);
    fs::remove_file(&lock).expect("release the lock");
    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(status.code(), Some(0), "{stderr}");
    assert_one_notice(&stderr, WORKTREE_NOTICE, &lock);
}

// The removal after a signal is silent too, and a user who sees nothing sends a
// SIGKILL, which leaves the worktree and the branch behind.
#[test]
fn a_removal_that_waits_after_a_signal_says_so() {
    let repo = TestRepo::new();
    let scratch = scratch();
    let started = scratch.path().join("check-started");
    write_swt_check(repo.path(), &stalling_check(&started));
    let name = unique("signalled");

    let mut run = RunningSwt::spawn(repo.path(), &["create", &name], None);
    run.wait_for(&started, "the green check to start");
    let lock = held_lock(&repo, "swt-worktrees.lock");
    run.signal(libc::SIGTERM);
    run.wait_for_stderr(WORKTREE_NOTICE);
    fs::remove_file(&lock).expect("release the lock");
    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(status.code(), Some(SIGTERM_STATUS), "{stderr}");
    assert_one_notice(&stderr, WORKTREE_NOTICE, &lock);
    assert!(repo.created_worktrees(&name).is_empty(), "{stderr}");
    assert!(repo.created_branches(&name).is_empty(), "{stderr}");
}

#[test]
fn a_merge_that_waits_for_the_merge_lock_says_so() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    let subagent = repo.add_worktree("sub");
    let lock = held_lock(&repo, "swt.lock");

    let mut run = RunningSwt::spawn(
        repo.path(),
        &["merge", subagent.path.to_str().expect("utf-8 fixture path")],
        None,
    );
    run.wait_for_stderr(MERGE_NOTICE);
    fs::remove_file(&lock).expect("release the lock");
    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(status.code(), Some(0), "{stderr}");
    assert_one_notice(&stderr, MERGE_NOTICE, &lock);
}

//! What a signal does to a `swt` that is in the middle of something.
//!
//! `swt create` builds a worktree before it verifies it, and the verification is
//! a full build-and-test that can run for minutes. Whoever ends the run inside
//! that window owes the user a teardown — including a signal, which by default
//! kills the process outright and leaves the worktree, the branch, or a merge
//! lock behind with nobody left to remove them. These are the cases only a
//! subprocess can pin: a directory that survives or does not, a lock file that
//! outlives its owner, and the status a killed run reports.
//!
//! **Every signal here is aimed at the `swt` process itself, never at its
//! process group.** That is deliberate, and it is what makes the assertions
//! deterministic. A group signal also kills the green check `swt` is blocked on,
//! after which `swt`'s ordinary path wakes up, calls the check red and tears the
//! worktree down itself — the same teardown, but racing the signal handling for
//! which of them gets to report the exit status. Signalling `swt` alone leaves
//! the check running, so the run has exactly one way out and the guarantee under
//! test is the only thing that can produce it.
//!
//! Unix only: signals, process groups and `sh` fixtures all are.
#![cfg(unix)]

use std::fs;
use std::os::raw::c_int;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;

use crate::support::running::{release_wait, scratch, HeldGit, RunningSwt};
use crate::support::{exiting_check, git, unique, write_swt_check, TestRepo};
use shellquote::shell_quote;

/// The git command that starts a teardown. The signals under test must land
/// *inside* the teardown, which is two back-to-back git commands, so a shim
/// holds the first one open.
const TEARDOWN_COMMAND: [&str; 2] = ["worktree", "remove"];

/// How long a check stalls once it has announced itself. Only a floor matters:
/// it has to outlast everything the test does between noticing the announcement
/// and the run ending. Thus the signal cannot land after the check is over, and
/// a `swt` that waits for the check to end does not end before the time limit of a
/// wait.
const CHECK_HOLD_SECONDS: u64 = testwait::PARTNER_LIFE.as_secs();

/// Basename of the lock file inside a repository's shared git directory.
const LOCK_FILE: &str = "swt.lock";

/// Status a run interrupted with SIGINT must report: 128 + 2.
const SIGINT_STATUS: i32 = 130;

/// Status a run that a hangup ended must report: 128 + 1.
const SIGHUP_STATUS: i32 = 129;

/// Status a run terminated with SIGTERM must report: 128 + 15.
const SIGTERM_STATUS: i32 = 143;

/// The body of a `.swt-check` that announces itself by creating `marker` and
/// then stalls, so a test can signal `swt` while the check is demonstrably
/// running rather than hoping it timed a sleep correctly.
fn stalling_check(marker: &Path) -> String {
    format!(
        "#!/bin/sh\n: > {}\nsleep {CHECK_HOLD_SECONDS}\n",
        shell_quote(&marker.to_string_lossy())
    )
}

/// The body of a `.swt-check` that announces itself by creating `started`,
/// waits for `release`, sends itself SIGHUP and then exits 0.
///
/// The check survives its own hangup only when its parent left SIGHUP ignored,
/// because `exec` keeps an ignored signal and resets a caught one.
fn hangup_ignoring_check(started: &Path, release: &Path) -> String {
    let started = shell_quote(&started.to_string_lossy());
    let wait = release_wait(release);
    format!(
        "#!/bin/sh\n\
         : > {started}\n\
         {wait}\
         kill -HUP $$\n\
         exit 0\n"
    )
}

/// The body of a `.swt-check` that stalls on its `nth` invocation and passes
/// every other time, counting the invocations in a file of its own.
///
/// `counter` and `marker` are absolute paths outside both worktrees: the check
/// runs in a different directory each time it is called, and anything it wrote
/// inside a worktree would be dirt the merge guards refuse.
fn stalling_on_nth_check(counter: &Path, marker: &Path, nth: u32) -> String {
    let counter = shell_quote(&counter.to_string_lossy());
    let marker = shell_quote(&marker.to_string_lossy());
    format!(
        "#!/bin/sh\n\
         n=0\n\
         if [ -f {counter} ]; then n=$(cat {counter}); fi\n\
         n=$((n + 1))\n\
         echo \"$n\" > {counter}\n\
         if [ \"$n\" -eq {nth} ]; then : > {marker}; sleep {CHECK_HOLD_SECONDS}; fi\n\
         exit 0\n"
    )
}

/// Runs a `swt create` whose check stalls, signals it, and asserts that nothing
/// survives and that the run reports `expected_status`.
fn interrupted_create_leaves_nothing_behind(signal: c_int, expected_status: i32) {
    let repo = TestRepo::new();
    let scratch = scratch();
    let started = scratch.path().join("check-started");
    write_swt_check(repo.path(), &stalling_check(&started));
    let name = unique("interrupted");

    let mut run = RunningSwt::spawn(repo.path(), &["create", &name], None);
    run.wait_for(&started, "the green check to start");
    // The worktree's name carries a token minted inside the child, so it is
    // found rather than predicted — and by now it exists, because `create`
    // builds before it checks and the check has announced itself.
    let worktree = repo.sole_created_worktree(&name);
    assert!(
        worktree.is_dir(),
        "precondition: create must build the worktree before checking it"
    );

    run.signal(signal);
    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(
        status.code(),
        Some(expected_status),
        "an interrupted run must exit 128 + signal, not die where it stood: {status:?}\n{stderr}"
    );
    assert!(
        !worktree.exists(),
        "signal {signal} left an orphaned worktree at {}:\n{stderr}",
        worktree.display()
    );
    assert!(
        repo.created_branches(&name).is_empty(),
        "signal {signal} left an orphaned branch:\n{stderr}"
    );
    assert_eq!(
        repo.entries_beside(),
        vec!["repo".to_string()],
        "signal {signal} left something beside the repository:\n{stderr}"
    );
}

// The window `swt create` opens by building before it verifies: a user who gives
// up on a long check must not be the one paying for that ordering.
#[test]
fn an_interrupted_green_check_leaves_no_worktree_and_no_branch() {
    interrupted_create_leaves_nothing_behind(libc::SIGINT, SIGINT_STATUS);
}

// The same guarantee for the polite kill a supervisor sends, which a run under
// `timeout` or a harness is far more likely to see than a Ctrl-C.
#[test]
fn a_terminated_green_check_leaves_no_worktree_and_no_branch() {
    interrupted_create_leaves_nothing_behind(libc::SIGTERM, SIGTERM_STATUS);
}

// A registration that outlives its reader makes `swt` ignore the signal, and then
// nothing but SIGKILL stops the run. Thus a signal thread that does not start
// must leave each signal with its default action. No thread removes the worktree
// then, and the temporary directory of `TestRepo` removes it.
#[test]
fn a_run_that_cannot_start_its_signal_thread_still_dies_by_the_signal() {
    let repo = TestRepo::new();
    let scratch = scratch();
    let started = scratch.path().join("check-started");
    write_swt_check(repo.path(), &stalling_check(&started));
    let name = unique("threadless");

    let mut run = RunningSwt::spawn_without_threads(repo.path(), &["create", &name]);
    run.wait_for(&started, "the green check to start");

    run.signal(libc::SIGTERM);
    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "a run with no signal thread must die by the signal, not ignore it: {status:?}\n{stderr}"
    );
}

// A closed terminal window or a dropped SSH session sends SIGHUP.
#[test]
fn a_hung_up_green_check_leaves_no_worktree_and_no_branch() {
    interrupted_create_leaves_nothing_behind(libc::SIGHUP, SIGHUP_STATUS);
}

// `nohup` starts its child with SIGHUP set to ignore. The user asked for the
// hangup to have no effect, so `swt` must keep it ignored. The `kill -HUP $$` in
// the check is the deterministic witness. A child keeps an inherited "ignore"
// across `exec` but loses a handler, so the check survives its own hangup only
// when `swt` kept SIGHUP ignored. The signal to `swt` itself models the hangup
// that a closed terminal sends to the whole job.
#[test]
fn a_hangup_that_nohup_ignores_leaves_the_run_alone() {
    let repo = TestRepo::new();
    let scratch = scratch();
    let started = scratch.path().join("check-started");
    let release = scratch.path().join("check-release");
    write_swt_check(repo.path(), &hangup_ignoring_check(&started, &release));
    let name = unique("nohup");

    let mut run = RunningSwt::spawn_ignoring(repo.path(), &["create", &name], &[libc::SIGHUP]);
    run.wait_for(&started, "the green check to start");
    let worktree = repo.sole_created_worktree(&name);

    run.signal(libc::SIGHUP);
    fs::write(&release, "").expect("release marker");
    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(
        status.code(),
        Some(0),
        "the hangup that nohup told the run to ignore changed how it ended: {status:?}\n{stderr}"
    );
    assert!(
        worktree.is_dir(),
        "the hangup that nohup told the run to ignore removed the worktree at {}:\n{stderr}",
        worktree.display()
    );
    assert_eq!(
        repo.created_branches(&name).len(),
        1,
        "the hangup that nohup told the run to ignore removed the branch:\n{stderr}"
    );
}

// One interrupt asks `swt` to stop; a second, while it is still stopping, must
// not undo the stopping. Teardown is two git commands, and cut between them it
// leaves the worst possible state: a worktree that survived and a branch that
// cannot be deleted while it does — both orphaned by the very interrupt that
// asked for them to go away. The shim makes "the second signal arrived
// mid-teardown" a fact rather than a hope.
#[test]
fn a_second_interrupt_cannot_truncate_the_teardown_the_first_asked_for() {
    let repo = TestRepo::new();
    let scratch = scratch();
    let started = scratch.path().join("check-started");
    write_swt_check(repo.path(), &stalling_check(&started));
    let shim = HeldGit::before(scratch.path(), TEARDOWN_COMMAND);
    let name = unique("reinterrupted");

    let mut run = RunningSwt::spawn(repo.path(), &["create", &name], Some(&shim.dir));
    run.wait_for(&started, "the green check to start");
    let worktree = repo.sole_created_worktree(&name);
    assert!(
        worktree.is_dir(),
        "precondition: create must build the worktree before checking it"
    );

    run.signal(libc::SIGINT);
    run.wait_for(&shim.sentinel, "teardown to start");
    // The burst a held-down Ctrl-C sends, every one of it landing inside the
    // teardown the first one asked for.
    for _ in 0..3 {
        run.signal(libc::SIGINT);
    }
    shim.release();

    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(
        status.code(),
        Some(SIGINT_STATUS),
        "a repeated interrupt changed how the run ended: {status:?}\n{stderr}"
    );
    assert!(
        !worktree.exists(),
        "a second interrupt truncated teardown, orphaning the worktree at {}:\n{stderr}",
        worktree.display()
    );
    assert!(
        repo.created_branches(&name).is_empty(),
        "a second interrupt truncated teardown, orphaning the branch:\n{stderr}"
    );
}

/// Runs a `swt create` whose check is red, signals `swt` alone while the shim
/// holds the `git worktree remove` of the teardown, releases the shim after the
/// signal, and asserts that nothing survives.
fn signal_during_a_red_teardown_leaves_nothing_behind(signal: c_int) {
    let repo = TestRepo::new();
    let scratch = scratch();
    write_swt_check(repo.path(), &exiting_check(1));
    let shim = HeldGit::before(scratch.path(), TEARDOWN_COMMAND);
    let name = unique("red-teardown");

    let mut run = RunningSwt::spawn(repo.path(), &["create", &name], Some(&shim.dir));
    run.wait_for(&shim.sentinel, "the teardown of the red check to start");
    // The shim holds the real removal until the release below, so the worktree
    // is still there.
    let worktree = repo.sole_created_worktree(&name);

    run.signal(signal);
    shim.release();
    let status = run.wait();
    let stderr = run.stderr_text();

    // The branch first: `git branch -D` is the command that the cut teardown never starts.
    assert!(
        repo.created_branches(&name).is_empty(),
        "signal {signal} during the teardown of a red check orphaned the branch:\n{stderr}"
    );
    assert!(
        !worktree.exists(),
        "signal {signal} during the teardown of a red check orphaned the worktree at {}:\n{stderr}",
        worktree.display()
    );
    assert_eq!(
        repo.entries_beside(),
        vec!["repo".to_string()],
        "signal {signal} during the teardown of a red check left something beside the repository:\n{stderr}"
    );
    // After the teardown, the main thread and the signal thread race to end the
    // run. Either ending is honest: exit 1 for the red check, or death by the signal.
    assert!(
        status.code() == Some(1) || status.signal() == Some(signal),
        "the run ended in neither of the two honest ways: {status:?}\n{stderr}"
    );
}

// A red check starts a teardown, and the teardown takes the hold out of the
// registry before git runs. A signal in that window finds nothing at risk. It
// must still wait for both git commands, or it cuts the teardown between them
// and the branch stays behind. A user who reads "HEAD not green" and closes the
// window sends this SIGHUP.
#[test]
fn a_hangup_during_the_teardown_of_a_red_check_cannot_orphan_the_branch() {
    signal_during_a_red_teardown_leaves_nothing_behind(libc::SIGHUP);
}

// The same window for the polite kill of a supervisor.
#[test]
fn a_termination_during_the_teardown_of_a_red_check_cannot_orphan_the_branch() {
    signal_during_a_red_teardown_leaves_nothing_behind(libc::SIGTERM);
}

// The scope of the whole mechanism. `swt` only gets to alter what a signal means
// while it actually owns something that would otherwise be orphaned; a signal
// arriving before it owns anything must kill the process the way it always would
// have. `swt merge` verifies the parent worktree before it creates or locks
// anything, so that check is the one window where the answer is provably
// nothing.
fn signal_with_nothing_at_risk_kills_swt(signal: c_int) {
    let repo = TestRepo::new();
    let subagent = repo.add_worktree("bystander");
    let scratch = scratch();
    let started = scratch.path().join("parent-check-started");
    write_swt_check(repo.path(), &stalling_check(&started));
    let lock = repo.path().join(".git").join(LOCK_FILE);

    let mut run = RunningSwt::spawn(
        repo.path(),
        &["merge", &subagent.path.to_string_lossy()],
        None,
    );
    run.wait_for(&started, "the parent green check to start");
    assert!(
        !lock.exists(),
        "precondition: the parent check runs before anything is locked"
    );

    run.signal(signal);
    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(
        status.code(),
        None,
        "swt turned signal {signal}, which it owned nothing for, into an ordinary exit: {status:?}\n{stderr}"
    );
    assert_eq!(
        status.signal(),
        Some(signal),
        "the run should have died by signal {signal}, as it would have without swt: {status:?}\n{stderr}"
    );
}

#[test]
fn a_signal_with_nothing_at_risk_kills_swt_the_way_the_default_disposition_would() {
    signal_with_nothing_at_risk_kills_swt(libc::SIGINT);
}

// The arming is scoped: with nothing at risk, a hangup keeps its default
// action. This test keeps that property true for SIGHUP.
#[test]
fn a_hangup_with_nothing_at_risk_kills_swt_the_way_the_default_disposition_would() {
    signal_with_nothing_at_risk_kills_swt(libc::SIGHUP);
}

// The other thing a signal orphans, and the more expensive one: a merge lock
// left behind blocks every later merge in that repository until the staleness
// reap an hour later. The post-rebase re-verification is the one long-running
// step that happens *inside* the locked region, so a check that stalls on
// exactly that invocation puts the signal where it has to land.
fn interrupted_merge_releases_the_lock(signal: c_int, expected_status: i32) {
    let repo = TestRepo::new();
    let subagent = repo.add_worktree("locked");
    let scratch = scratch();
    let counter = scratch.path().join("check-invocations");
    let started = scratch.path().join("rebase-check-started");
    // Invocation 1 is the parent's check, 2 the subagent's, 3 the
    // re-verification after the rebase — the only one under the lock.
    write_swt_check(repo.path(), &stalling_on_nth_check(&counter, &started, 3));

    // Work on both sides, so the branches have diverged and the merge has to
    // rebase — which is what makes a third check happen at all.
    fs::write(subagent.path.join("subagent.txt"), "subagent work\n").expect("subagent work");
    git(&subagent.path, &["add", "--", "subagent.txt"]);
    git(
        &subagent.path,
        &["commit", "--quiet", "-m", "subagent work"],
    );
    repo.commit_file("parent.txt", "parent work\n");

    let lock = repo.path().join(".git").join(LOCK_FILE);
    let mut run = RunningSwt::spawn(
        repo.path(),
        &["merge", &subagent.path.to_string_lossy()],
        None,
    );
    run.wait_for(&started, "the post-rebase green check to start");
    assert!(
        lock.exists(),
        "precondition: the re-verification must run inside the locked region, \
         so a lock should exist at {}",
        lock.display()
    );

    run.signal(signal);
    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(
        status.code(),
        Some(expected_status),
        "an interrupted merge must exit 128 + signal {signal}: {status:?}\n{stderr}"
    );
    assert!(
        !lock.exists(),
        "signal {signal} left the merge lock at {} behind after the run that held it, \
         blocking every later merge until the staleness reap:\n{stderr}",
        lock.display()
    );
}

#[test]
fn a_lock_held_when_the_signal_arrives_does_not_outlive_the_run() {
    interrupted_merge_releases_the_lock(libc::SIGINT, SIGINT_STATUS);
}

// The same guarantee for a lock: a hangup must not leave the merge lock behind.
#[test]
fn a_lock_held_when_a_hangup_arrives_does_not_outlive_the_run() {
    interrupted_merge_releases_the_lock(libc::SIGHUP, SIGHUP_STATUS);
}

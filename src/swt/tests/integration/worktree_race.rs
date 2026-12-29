//! Two `swt` runs that change the worktrees of one repository at the same time.
//!
//! `git worktree add` creates the file `commondir` of its new entry, and then it
//! writes the content. Between the two steps the file is empty. Each git command
//! that reads all entries in that window stops with `fatal: failed to read …
//! commondir`. `git worktree add`, `git worktree list`, `git worktree remove` and
//! `git branch -D` are such commands. Git has no lock against this, so `swt` has
//! one (issue #666).
//!
//! The window is some microseconds long, so no test can wait for it to occur. A
//! shim makes it a fact instead. It writes such an entry when the
//! `git worktree add` of the first run starts, and it holds that command until
//! the test releases it. The second run then continues inside the window.
//!
//! Unix only: the shim and the checks are `sh` scripts.
#![cfg(unix)]

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::support::running::{real_git, release_wait, scratch, HeldGit, RunningSwt, POLL};
use crate::support::{exiting_check, run_swt, unique, write_swt_check, TestRepo};
use gitscratch::testing::git_shim::GitShim;
use shellquote::shell_quote;

/// The git command that opens the window, and that must not start in the window
/// of a different run.
const ADD: [&str; 2] = ["worktree", "add"];

/// The git command that starts the removal of a worktree.
const REMOVE: [&str; 2] = ["worktree", "remove"];

/// The git command that deletes the branch of a merged worktree, after the
/// removal of the worktree.
const BRANCH_DELETE: [&str; 2] = ["branch", "-d"];

/// The git query that `swt` runs immediately before it takes a lock. A lock file
/// is in the directory that this query names.
const LOCK_QUERY: [&str; 2] = ["rev-parse", "--git-common-dir"];

/// How long a run that waits for a lock must stay quiet before the test releases
/// the lock. A run that ignores the lock starts its git command in this time. A
/// slow machine can only hide such a run, and it cannot fail a correct one.
const QUIET_WHILE_LOCKED: Duration = Duration::from_secs(1);

/// Status a run that SIGTERM ended must report: 128 + 15.
const SIGTERM_STATUS: i32 = 143;

/// Where the worktree lock must be for a fixture repository. The path comes from
/// the layout of the fixture and not from `swt`, so the tests pin it.
fn worktree_lock(repo: &TestRepo) -> PathBuf {
    repo.path().join(".git/swt-worktrees.lock")
}

/// Where the merge lock must be for a fixture repository. The path comes from
/// the layout of the fixture, as for [`worktree_lock`].
fn merge_lock(repo: &TestRepo) -> PathBuf {
    repo.path().join(".git/swt.lock")
}

/// A shim that holds a `git worktree add` in the window: its entry exists, and
/// the `commondir` of the entry is empty. The release removes the entry again,
/// and the real git then makes its own.
fn add_held_in_its_window(repo: &TestRepo, scratch: &Path) -> HeldGit {
    let entry = repo.path().join(".git/worktrees").join(unique("half-made"));
    let entry = shell_quote(&entry.to_string_lossy());
    let worktree = shell_quote(&repo.sibling("half-made").join(".git").to_string_lossy());
    HeldGit::around(
        scratch,
        ADD,
        &format!(
            "mkdir -p {entry}\n\
             printf '%s\\n' {worktree} > {entry}/gitdir\n\
             : > {entry}/commondir\n"
        ),
        &format!("rm -rf {entry}\n"),
    )
}

/// How many calls that `git` logged so far hold `arguments`.
fn calls_of(git: &GitShim, arguments: &[&str]) -> usize {
    git.calls()
        .iter()
        .filter(|call| call.has_arguments(arguments))
        .count()
}

/// Makes one child of the branch of `repo` with a `swt create` that ends, and
/// returns the path that it printed.
fn create_child(repo: &TestRepo) -> String {
    let created = run_swt(repo.path(), &["create", &unique("child")]);
    assert!(
        created.status.success(),
        "precondition: the create of the child failed:\n{}",
        String::from_utf8_lossy(&created.stderr)
    );
    String::from_utf8_lossy(&created.stdout).trim().to_string()
}

/// Waits for [`QUIET_WHILE_LOCKED`], or until `run` ends. The test then reads
/// what the run did while something held it back.
fn stay_quiet_unless_ended(run: &mut RunningSwt) {
    let quiet_since = Instant::now();
    while quiet_since.elapsed() < QUIET_WHILE_LOCKED && !run.has_ended() {
        thread::sleep(POLL);
    }
}

/// The second run of a test: a `swt` whose git calls are logged.
struct SecondRun {
    /// The run itself.
    run: RunningSwt,
    /// The `git` that logs each call and then runs the real one.
    git: GitShim,
}

impl SecondRun {
    /// Starts `swt` in `cwd` with a `git` that logs.
    fn start(cwd: &Path, args: &[&str]) -> Self {
        let git = GitShim::new(&[]);
        let run = RunningSwt::spawn_with_path(cwd, args, &git.path_variable());
        Self { run, git }
    }

    /// Lets the run continue while the first run is in the window, until it can
    /// go no further. Returns whether it started `command` in that time.
    ///
    /// A run that takes no lock goes to its end. A run that waits for a lock made
    /// its [`LOCK_QUERY`] number `query`, and it then stays quiet.
    fn starts_in_the_window(&mut self, command: &[&str], query: usize) -> bool {
        let git = &self.git;
        self.run
            .wait_until_ended_or("the run to ask for its lock", || {
                calls_of(git, &LOCK_QUERY) >= query
            });
        stay_quiet_unless_ended(&mut self.run);
        calls_of(&self.git, command) > 0
    }
}

// The race of issue #666. The first run is inside its `git worktree add`, and the
// second run must not start its own until the first one is done. Without the lock,
// the git of the second run reads the empty `commondir` and stops, and the user
// sees `swt create` fail for a reason that has nothing to do with the check.
#[test]
fn a_create_waits_for_the_worktree_add_of_a_concurrent_create() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    let scratch = scratch();
    let held = add_held_in_its_window(&repo, scratch.path());
    let first_name = unique("first");
    let second_name = unique("second");

    let mut first = RunningSwt::spawn(repo.path(), &["create", &first_name], Some(&held.dir));
    first.wait_for(&held.sentinel, "the first worktree add to start");
    let mut second = SecondRun::start(repo.path(), &["create", &second_name]);
    let overlapped = second.starts_in_the_window(&ADD, 1);
    held.release();

    let first_status = first.wait();
    let second_status = second.run.wait();
    assert_eq!(
        second_status.code(),
        Some(0),
        "the second create failed because of the add of the first one:\n{}",
        second.run.stderr_text()
    );
    assert_eq!(
        first_status.code(),
        Some(0),
        "the first create failed:\n{}",
        first.stderr_text()
    );
    assert!(
        !overlapped,
        "the second create started its git worktree add inside the add of the first one"
    );
    for name in [&first_name, &second_name] {
        assert!(
            repo.sole_created_worktree(name).is_dir(),
            "each create must leave its worktree"
        );
        assert_eq!(
            repo.created_branches(name).len(),
            1,
            "each create must leave its branch"
        );
    }
}

// The other half of the same race. The teardown of a red check is
// `git worktree remove` and `git branch -D`, and both of them read all entries.
// In the window of a concurrent add, both stop. The worktree and the branch that
// the check refused then stay behind.
#[test]
fn the_teardown_of_a_red_check_waits_for_the_worktree_add_of_a_concurrent_create() {
    let repo = TestRepo::new();
    // A parent of its own for the first run, because each parent has one check.
    let first_parent = repo.add_worktree("first-parent");
    write_swt_check(&first_parent.path, &exiting_check(0));
    let scratch = scratch();
    let started = scratch.path().join("check-started");
    let verdict = scratch.path().join("check-verdict");
    write_swt_check(
        repo.path(),
        &format!(
            "#!/bin/sh\n: > {}\n{}exit 1\n",
            shell_quote(&started.to_string_lossy()),
            release_wait(&verdict)
        ),
    );
    let held = add_held_in_its_window(&repo, scratch.path());
    let first_name = unique("first");
    let red_name = unique("red");

    // The red run makes its worktree before the window opens. Its check then
    // waits, so that its teardown starts in the window.
    let mut red = SecondRun::start(repo.path(), &["create", &red_name]);
    red.run.wait_for(&started, "the red check to start");
    let mut first = RunningSwt::spawn(
        &first_parent.path,
        &["create", &first_name],
        Some(&held.dir),
    );
    first.wait_for(&held.sentinel, "the worktree add to start");
    fs::write(&verdict, "").expect("the file that ends the red check");
    // The first query was for the add of this run, and the second is for its
    // teardown.
    let overlapped = red.starts_in_the_window(&REMOVE, 2);
    held.release();

    let first_status = first.wait();
    let red_status = red.run.wait();
    let stderr = red.run.stderr_text();
    assert_eq!(
        red_status.code(),
        Some(1),
        "a red check must fail the command:\n{stderr}"
    );
    assert!(
        stderr.contains("Cleaned up worktree"),
        "the teardown failed because of the add of a different run:\n{stderr}"
    );
    assert!(
        !overlapped,
        "the teardown started inside the add of a different run:\n{stderr}"
    );
    assert_eq!(
        repo.created_worktrees(&red_name),
        Vec::<PathBuf>::new(),
        "the teardown left the worktree behind:\n{stderr}"
    );
    assert_eq!(
        repo.created_branches(&red_name),
        Vec::<String>::new(),
        "the teardown left the branch behind:\n{stderr}"
    );
    assert_eq!(
        first_status.code(),
        Some(0),
        "the first create failed:\n{}",
        first.stderr_text()
    );
}

// `swt merge` ends with the same two git commands. It runs them after the work
// landed in the parent, so a merge that loses the race reports a failure for work
// that is already merged, and it leaves the worktree behind.
#[test]
fn the_removal_at_the_end_of_a_merge_waits_for_the_worktree_add_of_a_create() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    let subagent = repo.add_worktree("merged");
    let scratch = scratch();
    let held = add_held_in_its_window(&repo, scratch.path());
    let first_name = unique("first");

    let mut first = RunningSwt::spawn(repo.path(), &["create", &first_name], Some(&held.dir));
    first.wait_for(&held.sentinel, "the worktree add to start");
    let mut merge = SecondRun::start(
        repo.path(),
        &["merge", subagent.path.to_str().expect("utf-8 fixture path")],
    );
    // The first query is for the merge lock, and the second is for the removal.
    let overlapped = merge.starts_in_the_window(&REMOVE, 2);
    held.release();

    let first_status = first.wait();
    let merge_status = merge.run.wait();
    assert_eq!(
        merge_status.code(),
        Some(0),
        "the merge failed because of the add of a different run:\n{}",
        merge.run.stderr_text()
    );
    assert!(
        !overlapped,
        "the merge started its removal inside the add of a different run"
    );
    assert!(
        !subagent.path.exists(),
        "the merge left the worktree behind"
    );
    assert_eq!(
        repo.branches(&subagent.branch),
        Vec::<String>::new(),
        "the merge left the branch behind"
    );
    assert_eq!(
        first_status.code(),
        Some(0),
        "the create failed:\n{}",
        first.stderr_text()
    );
}

// `git worktree list` reads all entries too. Without a second read under the lock,
// `swt list` fails in the window of a concurrent create, and a hook that checks
// the status of `swt list` then reports a failure.
#[test]
fn a_list_waits_for_the_worktree_add_of_a_concurrent_create() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    create_child(&repo);
    let scratch = scratch();
    let held = add_held_in_its_window(&repo, scratch.path());

    let mut first = RunningSwt::spawn(repo.path(), &["create", &unique("first")], Some(&held.dir));
    first.wait_for(&held.sentinel, "the worktree add to start");
    let mut list = SecondRun::start(repo.path(), &["list"]);
    let git = &list.git;
    list.run
        .wait_until_ended_or("the list to ask for its lock", || {
            calls_of(git, &LOCK_QUERY) >= 1
        });
    held.release();

    let first_status = first.wait();
    let list_status = list.run.wait();
    let stderr = list.run.stderr_text();
    assert_eq!(
        list_status.code(),
        Some(0),
        "the list failed because of the add of a different run:\n{stderr}"
    );
    assert!(
        !stderr.contains("fatal:") && !stderr.contains("No child worktrees"),
        "the list must give the child, and no error:\n{stderr}"
    );
    assert_eq!(
        first_status.code(),
        Some(0),
        "the create failed:\n{}",
        first.stderr_text()
    );
}

// The lock is for a second read only. An add holds it for the checkout and the
// `post-checkout` hook, and a list that can read the registry must not wait.
#[test]
fn a_list_that_can_read_the_registry_does_not_wait_for_the_worktree_lock() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    let child = create_child(&repo);
    let lock = worktree_lock(&repo);
    fs::write(&lock, "an add in progress").expect("the lock of an add");

    let list = run_swt(repo.path(), &["list"]);
    let stdout = String::from_utf8_lossy(&list.stdout);
    let stderr = String::from_utf8_lossy(&list.stderr);

    assert_eq!(list.status.code(), Some(0), "the list failed:\n{stderr}");
    assert!(
        stdout.contains(&child),
        "the list must give the child {child}:\n{stdout}"
    );
    assert!(
        lock.exists(),
        "the list removed the lock of a different run"
    );
    assert!(
        !stderr.contains("Waiting for the worktree lock"),
        "the list waited for the lock:\n{stderr}"
    );
}

// The lock covers the add and not the check. A check is a full build and test, so
// a lock over it makes the parallel runs of `swt` serial. The first run stays in
// its check here, and the second run must complete in that time.
#[test]
fn a_create_does_not_wait_for_the_check_of_a_concurrent_create() {
    let repo = TestRepo::new();
    let first_parent = repo.add_worktree("first-parent");
    let scratch = scratch();
    let started = scratch.path().join("check-started");
    write_swt_check(
        &first_parent.path,
        &format!(
            "#!/bin/sh\n: > {}\nsleep {}\n",
            shell_quote(&started.to_string_lossy()),
            testwait::PARTNER_LIFE.as_secs()
        ),
    );
    write_swt_check(repo.path(), &exiting_check(0));

    let mut first = RunningSwt::spawn(&first_parent.path, &["create", &unique("first")], None);
    first.wait_for(&started, "the check of the first run to start");
    let mut second = RunningSwt::spawn(repo.path(), &["create", &unique("second")], None);
    let status = second.wait();

    assert_eq!(
        status.code(),
        Some(0),
        "the second create failed:\n{}",
        second.stderr_text()
    );
    assert!(
        !first.has_ended(),
        "the first run left its check too early, so the test shows nothing:\n{}",
        first.stderr_text()
    );
}

// The two locks are two files. A merge holds the merge lock for the check that
// follows a rebase, and a create must not wait for that check.
#[test]
fn a_create_does_not_wait_for_the_merge_lock() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    let merge_lock = merge_lock(&repo);
    fs::write(&merge_lock, "a merge in progress").expect("the lock of a merge");

    let mut run = RunningSwt::spawn(repo.path(), &["create", &unique("beside-a-merge")], None);
    let status = run.wait();

    assert_eq!(
        status.code(),
        Some(0),
        "the create failed:\n{}",
        run.stderr_text()
    );
    assert!(
        merge_lock.exists(),
        "the create removed the lock of a merge"
    );
}

// A lock that a stopped run leaves behind delays each later create of the
// repository until the reap. The shim holds the add, so the signal arrives while
// the run has the lock.
#[test]
fn a_signal_during_the_worktree_add_releases_the_worktree_lock() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    let scratch = scratch();
    let held = add_held_in_its_window(&repo, scratch.path());
    let lock = worktree_lock(&repo);

    let mut run = RunningSwt::spawn(
        repo.path(),
        &["create", &unique("stopped")],
        Some(&held.dir),
    );
    run.wait_for(&held.sentinel, "the worktree add to start");
    assert!(
        lock.exists(),
        "precondition: the add must run under the lock at {}",
        lock.display()
    );
    run.signal(libc::SIGTERM);
    let status = run.wait();

    assert_eq!(
        status.code(),
        Some(SIGTERM_STATUS),
        "a run that holds a lock must exit 128 + the signal: {status:?}\n{}",
        run.stderr_text()
    );
    assert!(
        !lock.exists(),
        "the signal left the lock at {} behind",
        lock.display()
    );
}

// A lock that comes free while its add still runs lets the add of a different
// run start beside it, which is the race of issue #666. The run must thus stop
// its git, and release the lock only after that git ended. The shim keeps its
// git alive after the SIGTERM until the test lets it end.
#[test]
fn a_signal_during_the_worktree_add_ends_the_git_child_before_the_lock_goes_away() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    let scratch = scratch();
    let signalled = scratch.path().join("signalled");
    let finish = scratch.path().join("finish");
    let locked_at_end = scratch.path().join("locked-at-end");
    let lock = worktree_lock(&repo);
    let quoted = |path: &Path| shell_quote(&path.to_string_lossy());
    let on_hold = format!(
        "stopped() {{\n\
         : > {signalled}\n\
         {wait}\
         if [ -f {lock} ]; then : > {locked_at_end}; fi\n\
         exit {SIGTERM_STATUS}\n\
         }}\n\
         trap stopped TERM\n",
        signalled = quoted(&signalled),
        wait = release_wait(&finish),
        lock = quoted(&lock),
        locked_at_end = quoted(&locked_at_end),
    );
    let held = HeldGit::around(scratch.path(), ADD, &on_hold, "");

    let mut run = RunningSwt::spawn(
        repo.path(),
        &["create", &unique("stopped")],
        Some(&held.dir),
    );
    run.wait_for(&held.sentinel, "the worktree add to start");
    assert!(
        lock.exists(),
        "precondition: the add must run under the lock at {}",
        lock.display()
    );
    run.signal(libc::SIGTERM);
    run.wait_for(&signalled, "the git child to get a SIGTERM");
    stay_quiet_unless_ended(&mut run);

    assert!(
        !run.has_ended(),
        "the run ended before its git child did:\n{}",
        run.stderr_text()
    );
    assert!(
        lock.exists(),
        "the lock went away while the git child still ran"
    );
    fs::write(&finish, "").expect("the file that ends the git child");
    let status = run.wait();

    assert_eq!(
        status.code(),
        Some(SIGTERM_STATUS),
        "a run that holds a lock must exit 128 + the signal: {status:?}\n{}",
        run.stderr_text()
    );
    assert!(
        locked_at_end.exists(),
        "the lock went away before the git child ended"
    );
    assert!(
        !lock.exists(),
        "the signal left the lock at {} behind",
        lock.display()
    );
}

/// Sends a SIGTERM to a `swt merge` alone while it runs `command`, one of the two
/// git commands of its removal. The run must keep both lock files until that git
/// ended, and it must complete the removal.
fn a_signal_during_the_removal_of_a_merge_waits_for(command: [&str; 2]) {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    let subagent = repo.add_worktree("merged");
    let scratch = scratch();
    let locked_at_end = scratch.path().join("locked-at-end");
    let locks = [worktree_lock(&repo), merge_lock(&repo)];
    let quoted = |path: &Path| shell_quote(&path.to_string_lossy());
    // The shim runs the real git itself, so that it can look at the locks after
    // that git ended.
    let on_release = format!(
        "{real_git} \"$@\"\n\
         status=$?\n\
         if [ -f {worktree} ] && [ -f {merge} ]; then : > {locked_at_end}; fi\n\
         exit \"$status\"\n",
        real_git = shell_quote(&real_git()),
        worktree = quoted(&locks[0]),
        merge = quoted(&locks[1]),
        locked_at_end = quoted(&locked_at_end),
    );
    let held = HeldGit::around(scratch.path(), command, "", &on_release);

    let mut run = RunningSwt::spawn(
        repo.path(),
        &["merge", subagent.path.to_str().expect("utf-8 fixture path")],
        Some(&held.dir),
    );
    run.wait_for(&held.sentinel, "the git command of the removal to start");
    for lock in &locks {
        assert!(
            lock.exists(),
            "precondition: the removal must run under the lock at {}",
            lock.display()
        );
    }
    run.signal(libc::SIGTERM);
    stay_quiet_unless_ended(&mut run);

    assert!(
        !run.has_ended(),
        "the run ended before its git child did:\n{}",
        run.stderr_text()
    );
    for lock in &locks {
        assert!(
            lock.exists(),
            "the lock at {} went away while the git child still ran",
            lock.display()
        );
    }
    held.release();
    let status = run.wait();
    let stderr = run.stderr_text();

    assert!(
        locked_at_end.exists(),
        "a lock went away before the git child ended:\n{stderr}"
    );
    for lock in &locks {
        assert!(
            !lock.exists(),
            "the run left the lock at {} behind",
            lock.display()
        );
    }
    assert!(
        !subagent.path.exists(),
        "the signal left the worktree behind:\n{stderr}"
    );
    assert_eq!(
        repo.branches(&subagent.branch),
        Vec::<String>::new(),
        "the signal left the branch behind:\n{stderr}"
    );
    // After the removal, the main thread and the signal thread race to end the
    // run. Each of these three endings is correct.
    assert!(
        status.code() == Some(0)
            || status.code() == Some(SIGTERM_STATUS)
            || status.signal() == Some(libc::SIGTERM),
        "the run must exit 0, exit 128 + the signal, or end by the signal: {status:?}\n{stderr}"
    );
}

// A signal to `swt` alone leaves its git running. A lock that comes free while
// that git removes the worktree lets the add of a different run start beside it,
// which is the race of issue #666.
#[test]
fn a_signal_during_the_worktree_remove_of_a_merge_waits_for_git_before_the_locks_go_away() {
    a_signal_during_the_removal_of_a_merge_waits_for(REMOVE);
}

// The second git command of the removal reads all entries too. A signal between
// the two commands must not leave the branch of merged work behind.
#[test]
fn a_signal_during_the_branch_delete_of_a_merge_waits_for_git_before_the_locks_go_away() {
    a_signal_during_the_removal_of_a_merge_waits_for(BRANCH_DELETE);
}

// An add that git refuses must release the lock too, and the user must see the
// reason that git gives. A branch named `swt` is such a case: git then cannot
// make a branch below `swt/`.
#[test]
fn a_worktree_add_that_git_refuses_reports_the_reason_and_releases_the_lock() {
    let repo = TestRepo::new();
    write_swt_check(repo.path(), &exiting_check(0));
    repo.git(&["branch", "swt"]);

    let mut run = RunningSwt::spawn(repo.path(), &["create", &unique("refused")], None);
    let status = run.wait();
    let stderr = run.stderr_text();

    assert_eq!(
        status.code(),
        Some(1),
        "a refused add must fail the command:\n{stderr}"
    );
    assert!(
        stderr.contains("fatal:") && stderr.contains("refs/heads/swt"),
        "the reason that git gives must reach the user:\n{stderr}"
    );
    let lock = worktree_lock(&repo);
    assert!(
        !lock.exists(),
        "the refused add left the lock at {} behind",
        lock.display()
    );
}

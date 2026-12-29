//! What `nwt` leaves behind, and what it says, when the `post-checkout` hook of
//! a repository fails, or when a signal stops `git worktree add` or
//! `git hook run`.
//!
//! `git worktree add` runs the `post-checkout` hook after it writes the files.
//! When the hook exits non-zero, git exits with the status of the hook, but it
//! keeps the worktree. The branch that `nwt` made stays too. `nwt` then stops
//! with exit code 7. It prints no path, so the shell wrapper does not change
//! directory. Its error line names the hook, the exit status, and the place of
//! the kept worktree.
//!
//! This file is the contract for that failure. The `--sparse-exclude` path
//! (issue #487) runs the hook itself with `git hook run` after a `--no-checkout`
//! add. The plain path (issue #494) finds the kept worktree after the failed
//! add. One helper holds the assertions for both, so the two paths cannot drift
//! apart.
//!
//! When a signal stops git, `nwt` names the signal and not the hook. The
//! worktree stays after some signals, for example SIGKILL. Git removes it after
//! others, for example SIGTERM. When git does not confirm what stays, `nwt`
//! says that it does not know, and gives the command that removes a worktree.
//! A signal that stops the `git hook run` of a sparse run keeps the worktree.
//!
//! The last tests hold the other side: a failed add that kept no worktree is
//! not a failed hook, also when the repository has a hook that fails.
//!
//! Unix only: the fixture hook is a POSIX `sh` script that the Unix permission
//! bits make executable.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Output;

use gitscratch::testing::executable::write_executable;
use tempfile::TempDir;

use crate::support::fake_git::FakeGit;
use crate::support::{
    add_killed_unconfirmed_line, git_stdout, init_repo, install_post_checkout_hook,
    made_branch_stays_line, nanos, nwt_command, repo_with_smudge_filter, run_git,
    smudge_filter_that_stops_the_add, unconfirmed_worktree_line, MADE_BRANCH_PREFIX,
};

/// The exit code `nwt` returns when git does not make the worktree, or when the
/// `post-checkout` hook fails.
const WORKTREE_FAILED: i32 = 7;

/// The exit status of the fixture hook.
///
/// The value is not 1, so a run that reports the status of the hook is
/// distinguishable from a run that reports a generic failure.
const HOOK_EXIT_STATUS: i32 = 3;

/// The exit code of a git command that dies. A hook with `set -e` exits with
/// it when such a command fails.
const GIT_DIE_EXIT_CODE: i32 = 128;

/// The exit code of a git command that gets a switch that it does not know.
const GIT_UNKNOWN_SWITCH_EXIT_CODE: i32 = 129;

/// The words that git writes about a path or a branch that is already there.
///
/// A failed hook is no such collision, so `nwt` must not say them about one.
const COLLISION_WORDS: &str = "already exists";

/// The start of each error line that `nwt` writes. The lines that git writes
/// start with `error:` or `fatal:`.
const NWT_ERROR_PREFIX: &str = "Error:";

/// The name `nwt` gives the hook in its error line.
const HOOK_NAME: &str = "post-checkout";

/// The suffix `nwt` adds to the repository name to name the directory that
/// holds every new worktree.
const WORKTREES_SUFFIX: &str = "-worktrees";

/// The tracked directory that the sparse test excludes.
const HEAVY_DIR: &str = "heavy";

/// The arguments that keep each run of this file to the add and its hook: no
/// `.env` copy, and no install that sets up hooks.
const ONLY_THE_ADD: [&str; 2] = ["--no-copy-env", "--no-bootstrap-hooks"];

/// A branch name that no concurrent copy of this suite can also hold.
fn unique_branch(label: &str) -> String {
    format!("{label}-{}-{}", std::process::id(), nanos())
}

/// Resolve a path before a comparison reads it.
///
/// Git prints resolved paths, and macOS reaches every temporary directory
/// through a symbolic link: `/var` resolves to `/private/var`.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|e| panic!("canonicalize {}: {e}", path.display()))
}

/// The directory that holds each new worktree of the repository of
/// [`init_repo`], with the path that `nwt` prints. No run needs to exist yet.
fn worktrees_dir(temp: &Path) -> PathBuf {
    canonical(temp).join(format!("repo{WORKTREES_SUFFIX}"))
}

/// The one worktree in `worktrees_dir`, for a run that picks a random name.
///
/// # Panics
///
/// Panics when the directory holds no worktree, or more than one. A second
/// worktree means that `nwt` took the failed hook for a name collision and
/// tried again.
fn only_worktree(worktrees_dir: &Path) -> PathBuf {
    let entries: Vec<PathBuf> = std::fs::read_dir(worktrees_dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", worktrees_dir.display()))
        .map(|entry| entry.expect("read a directory entry").path())
        .collect();
    match entries.as_slice() {
        [worktree] => worktree.clone(),
        _ => panic!("the run must make one worktree, but it made {entries:?}"),
    }
}

/// Install a `post-checkout` hook that exits with [`HOOK_EXIT_STATUS`] into
/// `hooks_dir`, and point `core.hooksPath` of `repo` at that directory.
fn install_failing_post_checkout_hook(repo: &Path, hooks_dir: &Path) {
    install_post_checkout_hook(repo, hooks_dir, &format!("exit {HOOK_EXIT_STATUS}\n"));
}

/// The repository of [`init_repo`], with a commit that adds the tracked
/// directory [`HEAVY_DIR`].
fn init_repo_with_heavy_dir() -> (TempDir, PathBuf) {
    let (temp, repo) = init_repo();
    let heavy_file = repo.join(HEAVY_DIR).join("big.txt");
    std::fs::create_dir_all(repo.join(HEAVY_DIR)).expect("create the heavy directory");
    std::fs::write(&heavy_file, "big\n").expect("write the heavy file");
    assert!(run_git(&repo, &["add", "--", "."]), "git add failed");
    assert!(
        run_git(
            &repo,
            &["-c", "commit.gpgsign=false", "commit", "-m", "add heavy"]
        ),
        "git commit failed"
    );
    (temp, repo)
}

/// Run `nwt` in `repo` with `arguments` and [`ONLY_THE_ADD`], and hand back
/// what it wrote.
fn run_nwt(repo: &Path, arguments: &[&str]) -> Output {
    nwt_command(repo)
        .args(arguments)
        .args(ONLY_THE_ADD)
        .output()
        .expect("run the nwt binary")
}

/// Demand that `output` is a run whose `post-checkout` hook failed, and that
/// the run kept `worktree`.
///
/// The contract is the same for a plain add and for a sparse run: exit 7, no
/// path on stdout, the worktree directory kept, and the worktree still listed by
/// git, so `git worktree remove` can remove it. The one error line of `nwt`
/// names the hook, its exit status, and `worktree`.
fn assert_the_failed_hook_kept(repo: &Path, worktree: &Path, output: &Output) {
    assert_the_hook_kept_with_status(repo, worktree, output, HOOK_EXIT_STATUS);
}

/// The contract of [`assert_the_failed_hook_kept`] for a hook that exits with
/// `hook_status`.
fn assert_the_hook_kept_with_status(
    repo: &Path,
    worktree: &Path,
    output: &Output,
    hook_status: i32,
) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(WORKTREE_FAILED),
        "a failed post-checkout hook is a worktree failure:\n{stderr}"
    );
    assert!(
        stdout.is_empty(),
        "a failed run prints no path, so the shell wrapper stays put. stdout: {stdout:?}"
    );

    assert!(
        worktree.is_dir(),
        "git keeps the worktree that the hook ran in: {}",
        worktree.display()
    );
    let listing = git_stdout(repo, &["worktree", "list", "--porcelain"]);
    let entry = format!("worktree {}", canonical(worktree).display());
    assert!(
        listing.lines().any(|line| line == entry),
        "git still lists the worktree, so 'git worktree remove' can remove it:\n{listing}"
    );

    let expected = format!(
        "Error: the {HOOK_NAME} hook failed (exit status: {hook_status}). The new worktree \
         stays at '{}'.",
        worktree.display()
    );
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with(NWT_ERROR_PREFIX))
        .collect();
    assert_eq!(
        errors,
        [expected.as_str()],
        "the one error line must name the hook and the kept worktree. stderr:\n{stderr}"
    );
}

/// The start of a `git switch` in a fixture hook. The switch runs no hook, so
/// the fixture hook does not start itself again.
const SWITCH_IN_HOOK: &str = "git -c core.hooksPath=/dev/null switch --quiet";

/// Demand that a `-b <branch>` run whose hook moves `HEAD` of the new worktree
/// with `move_head`, and then exits with `hook_status`, is a failed hook.
///
/// No line says that the branch of the run stays, or that it must be deleted.
fn assert_a_hook_that_moves_head_is_a_failed_hook(branch: &str, move_head: &str, hook_status: i32) {
    let (temp, repo) = init_repo();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_post_checkout_hook(
        &repo,
        hooks.path(),
        &format!("{move_head}\nexit {hook_status}\n"),
    );

    let output = run_nwt(&repo, &["-b", branch]);

    let worktree = worktrees_dir(temp.path()).join(branch);
    assert_the_hook_kept_with_status(&repo, &worktree, &output, hook_status);
    assert_names_no_collision(&output);
    assert_no_made_branch_line(&output);
    let head = git_stdout(&worktree, &["rev-parse", "--symbolic-full-name", "HEAD"]);
    assert_ne!(
        head.trim_end(),
        format!("refs/heads/{branch}"),
        "the fixture hook must move HEAD away from the branch of the run"
    );
}

/// Demand that no line of `output` says that the run made a branch that stays.
fn assert_no_made_branch_line(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with(MADE_BRANCH_PREFIX)),
        "no line must say that a made branch stays:\n{stderr}"
    );
}

/// Demand that `output` says nothing about a path or a branch that is already
/// there.
///
/// The test whose hook writes [`COLLISION_WORDS`] itself does not call this
/// function, because `nwt` echoes what the hook writes.
fn assert_names_no_collision(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains(COLLISION_WORDS),
        "a failed hook is not a branch or a path that already exists:\n{stderr}"
    );
}

/// Demand that `branch` is a branch of `repo`.
fn assert_the_branch_is_there(repo: &Path, branch: &str) {
    let branch_ref = format!("refs/heads/{branch}");
    assert!(
        run_git(repo, &["show-ref", "--verify", "--quiet", &branch_ref]),
        "the branch {branch} that the run made stays"
    );
}

/// Demand that `output` is a failed run that does not blame the hook.
///
/// Such a run exits [`WORKTREE_FAILED`], prints no path, and names the hook in no
/// line.
fn assert_the_hook_is_not_blamed(output: &Output) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(WORKTREE_FAILED),
        "the add must fail:\n{stderr}"
    );
    assert!(stdout.is_empty(), "a failed run prints no path: {stdout:?}");
    assert!(
        !stderr.contains(HOOK_NAME),
        "the hook is not the reason of this failure, so no line names it:\n{stderr}"
    );
}

/// Demand that `output` says that the run made `branch`, and does not say that
/// the branch was there before.
fn assert_says_the_run_made(branch: &str, output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains(&format!("Branch '{branch}' {COLLISION_WORDS}.")),
        "the branch was not there before the run:\n{stderr}"
    );
    let expected = made_branch_stays_line(branch);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
}

/// Demand that `output` is a run whose `git worktree add` a signal stopped with
/// SIGKILL, and that `worktree` stayed.
///
/// The one error line of `nwt` names the signal and `worktree`, and no line
/// names the hook. The command of that line removes the worktree.
fn assert_the_signal_stopped_the_add(repo: &Path, worktree: &Path, output: &Output) {
    assert_the_hook_is_not_blamed(output);

    let stated = worktree.to_str().expect("a UTF-8 path");
    let expected = format!(
        "Error: a signal stopped 'git worktree add' (signal: 9 (SIGKILL)). The new worktree stays \
         at '{stated}', and it can be incomplete. Remove it with: git worktree remove --force \
         --force {}",
        shellquote::shell_quote(stated)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with(NWT_ERROR_PREFIX))
        .collect();
    assert_eq!(
        errors,
        [expected.as_str()],
        "the one error line must name the signal and the kept worktree. stderr:\n{stderr}"
    );

    assert!(
        run_git(repo, &["worktree", "remove", "--force", "--force", stated]),
        "the command of the error line must remove the worktree"
    );
    assert!(!worktree.exists(), "the worktree is gone: {stated}");
}

/// A plain add that a signal stops during the checkout keeps a locked worktree,
/// and the repository has no hook. The error line names the signal.
///
/// The out-of-memory killer does the same.
#[test]
fn a_git_that_a_signal_stops_during_the_checkout_does_not_blame_a_hook() {
    let (_filters, temp, repo) = repo_whose_checkout_stops_the_add("KILL");

    let branch = unique_branch("checkout-killed");
    let output = run_nwt(&repo, &["-b", &branch]);

    let listing = git_stdout(&repo, &["worktree", "list", "--porcelain"]);
    assert!(
        listing.lines().any(|line| line == "locked initializing"),
        "the fixture must stop git before it removes its lock:\n{listing}"
    );
    let worktree = worktrees_dir(temp.path()).join(&branch);
    assert_the_signal_stopped_the_add(&repo, &worktree, &output);
    assert_says_the_run_made(&branch, &output);
}

/// The exit status of a listing that
/// [`git_that_gives_no_worktree_listing`] refuses.
const REFUSED_LISTING_EXIT_CODE: i32 = 97;

/// The line that each fake git of this file writes about a listing that it
/// refuses.
const REFUSED_LISTING_LINE: &str = "fake git refuses the listing";

/// A fake git that refuses each `git worktree list` call after `nwt` started
/// `git worktree add`, thus `nwt` gets no listing of the worktrees then.
///
/// `nwt` runs `git worktree list --porcelain` before the add to find the main
/// worktree, so the fake refuses only the later calls. The add runs through
/// `exec`, so a signal stops the direct child of `nwt`.
fn git_that_gives_no_worktree_listing() -> FakeGit {
    let refusal = shellquote::shell_quote(REFUSED_LISTING_LINE);
    FakeGit::scripted(|real, dir| {
        format!(
            "#!/bin/sh\n\
             case \"$1 $2\" in\n\
             \x20 'worktree add') : > '{dir}/add-started' ;;\n\
             \x20 'worktree list') if [ -e '{dir}/add-started' ]; then\n\
             \x20     echo {refusal} >&2; exit {REFUSED_LISTING_EXIT_CODE}\n\
             \x20   fi ;;\n\
             esac\n\
             exec '{real}' \"$@\"\n"
        )
    })
}

/// The file that the fake of [`git_with_no_z_for_the_worktree_listing`] writes
/// when it refuses a call.
const REFUSED_Z_MARKER: &str = "refused-z";

/// A fake git that refuses `git worktree list --porcelain -z`, as git before
/// 2.36.0 does for a switch that it does not know. It gives the listing with no
/// `-z`.
///
/// Other git calls of `nwt` also take `-z`, so the fake refuses only that one
/// call. It then writes [`REFUSED_Z_MARKER`].
fn git_with_no_z_for_the_worktree_listing() -> FakeGit {
    let refusal = shellquote::shell_quote(REFUSED_LISTING_LINE);
    FakeGit::scripted(|real, dir| {
        let marker = shellquote::shell_quote(&format!("{dir}/{REFUSED_Z_MARKER}"));
        format!(
            "#!/bin/sh\n\
             case \"$*\" in\n\
             \x20 'worktree list --porcelain -z') : > {marker}; \
             echo {refusal} >&2; exit {GIT_UNKNOWN_SWITCH_EXIT_CODE} ;;\n\
             esac\n\
             exec '{real}' \"$@\"\n"
        )
    })
}

/// Demand that `fake` refused the listing with `-z`. The refusal shows in no
/// output of `nwt`.
fn assert_refused_the_z(fake: &FakeGit) {
    assert!(
        fake.wrote(REFUSED_Z_MARKER),
        "nwt must ask the fake git for the listing with -z"
    );
}

/// Run `nwt` as [`run_nwt`] does, with `fake` first on the `PATH` of the child.
fn run_nwt_with_fake(repo: &Path, fake: &FakeGit, arguments: &[&str]) -> Output {
    nwt_command(repo)
        .args(arguments)
        .args(ONLY_THE_ADD)
        .env("PATH", fake.path_env())
        .output()
        .expect("run the nwt binary")
}

/// A signal stops the add, the worktree stays, and git gives no listing. `nwt`
/// does not know what stays. It says that something is at the path, and gives
/// the command that removes a worktree there.
#[test]
fn a_git_that_gives_no_listing_after_a_signal_does_not_deny_the_worktree() {
    let (_filters, temp, repo) = repo_whose_checkout_stops_the_add("KILL");
    let fake = git_that_gives_no_worktree_listing();

    let branch = unique_branch("no-listing");
    let output = run_nwt_with_fake(&repo, &fake, &["-b", &branch]);

    assert_the_hook_is_not_blamed(&output);
    let worktree = worktrees_dir(temp.path()).join(&branch);
    assert!(
        worktree.is_dir(),
        "the worktree stays: {}",
        worktree.display()
    );
    let stated = worktree.to_str().expect("a UTF-8 path");
    let expected = add_killed_unconfirmed_line(stated);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with(NWT_ERROR_PREFIX))
        .collect();
    assert_eq!(
        errors,
        [expected.as_str()],
        "the one error line must not deny the worktree. stderr:\n{stderr}"
    );
    assert_says_the_run_made(&branch, &output);

    assert!(
        run_git(&repo, &["worktree", "remove", "--force", "--force", stated]),
        "the command of the error line must remove the worktree"
    );
    assert!(!worktree.exists(), "the worktree is gone: {stated}");
}

/// The repository of [`repo_with_smudge_filter`], whose smudge filter is the one
/// of [`smudge_filter_that_stops_the_add`] for `signal`. The first value keeps
/// the filter alive.
fn repo_whose_checkout_stops_the_add(signal: &str) -> (TempDir, TempDir, PathBuf) {
    let (filters, command) = smudge_filter_that_stops_the_add(signal);
    let (temp, repo) = repo_with_smudge_filter("stop", &command);
    (filters, temp, repo)
}

/// Run `nwt` as [`run_nwt`] does, with each stop signal at its default action.
/// A test run that ignores a signal would give that to git too.
fn run_nwt_with_default_signals(repo: &Path, arguments: &[&str]) -> Output {
    let mut command = nwt_command(repo);
    command.args(arguments).args(ONLY_THE_ADD);
    stopsignals::testing::start_with_dispositions(&mut command, &[]);
    command.output().expect("run the nwt binary")
}

/// Demand that `output` is a run whose `git worktree add` a signal stopped, and
/// that no worktree stays. `status` is the text of the exit status.
/// `made_branch_stays` tells if a branch that the run made stays.
///
/// The one error line of `nwt` names the signal, and no line names the hook.
/// The same command fails while a made branch stays, so the error line tells
/// the user to run it again only when no made branch stays.
fn assert_the_signal_left_no_worktree(status: &str, made_branch_stays: bool, output: &Output) {
    assert_the_hook_is_not_blamed(output);

    let next_step = if made_branch_stays {
        ""
    } else {
        " Run the same command again."
    };
    let expected = format!(
        "Error: a signal stopped 'git worktree add' ({status}), and no worktree stays.{next_step}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with(NWT_ERROR_PREFIX))
        .collect();
    assert_eq!(
        errors,
        [expected.as_str()],
        "the one error line must name the signal. stderr:\n{stderr}"
    );
}

/// Demand that a `-b <branch>` run whose add `signal` stops, and whose worktree
/// git removes, names `status` and the branch that stays.
fn assert_a_new_branch_run_names_the_signal(signal: &str, status: &str) {
    let (_filters, temp, repo) = repo_whose_checkout_stops_the_add(signal);
    let branch = unique_branch("add-removes");

    let output = run_nwt_with_default_signals(&repo, &["-b", &branch]);

    let worktree = worktrees_dir(temp.path()).join(&branch);
    assert!(
        !worktree.exists(),
        "the fixture must stop git with a signal that removes the worktree: {}",
        worktree.display()
    );
    assert_the_signal_left_no_worktree(status, true, &output);
    assert_says_the_run_made(&branch, &output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr
            .lines()
            .any(|line| line.contains("Run the same command again")),
        "the same command fails while the branch stays:\n{stderr}"
    );
}

/// SIGTERM lets git remove its worktree before it stops. The error line names
/// the signal also then.
#[test]
fn a_sigterm_that_removes_the_worktree_names_the_signal() {
    assert_a_new_branch_run_names_the_signal("TERM", "signal: 15 (SIGTERM)");
}

/// SIGINT does the same as SIGTERM.
#[test]
fn a_sigint_that_removes_the_worktree_names_the_signal() {
    assert_a_new_branch_run_names_the_signal("INT", "signal: 2 (SIGINT)");
}

/// A `-c <ref>` run whose worktree git removes names the signal, and says
/// nothing about a branch that it made.
#[test]
fn a_signal_that_removes_the_worktree_of_a_checkout_run_names_the_signal() {
    let (_filters, _temp, repo) = repo_whose_checkout_stops_the_add("TERM");
    let tag = unique_branch("removed-tag");
    assert!(run_git(&repo, &["tag", &tag]), "git tag failed");

    let output = run_nwt_with_default_signals(&repo, &["-c", &tag]);

    assert_the_signal_left_no_worktree("signal: 15 (SIGTERM)", false, &output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with(MADE_BRANCH_PREFIX)),
        "the run made no branch:\n{stderr}"
    );
}

/// A plain add that a signal stops while the hook runs keeps a worktree with no
/// lock. The error line names the signal, and not the hook.
#[test]
fn a_git_that_a_signal_stops_during_the_hook_names_the_signal() {
    let (temp, repo) = init_repo();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_post_checkout_hook(&repo, hooks.path(), "kill -KILL \"$PPID\"\n");

    let branch = unique_branch("add-killed");
    let output = run_nwt(&repo, &["-b", &branch]);

    let listing = git_stdout(&repo, &["worktree", "list", "--porcelain"]);
    assert!(
        !listing.lines().any(|line| line.starts_with("locked")),
        "git removes its lock before the hook runs:\n{listing}"
    );
    let worktree = worktrees_dir(temp.path()).join(&branch);
    assert_the_signal_stopped_the_add(&repo, &worktree, &output);
    assert_says_the_run_made(&branch, &output);
}

/// A hook renames the branch of the run, and then a signal stops the add. The
/// branch is not there, so no line says that it stays.
#[test]
fn a_signal_after_a_rename_does_not_say_that_the_branch_stays() {
    let (temp, repo) = init_repo();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    let renamed = shellquote::shell_quote(&unique_branch("renamed"));
    install_post_checkout_hook(
        &repo,
        hooks.path(),
        &format!("git branch -m {renamed}\nkill -KILL \"$PPID\"\n"),
    );

    let branch = unique_branch("rename-killed");
    let output = run_nwt(&repo, &["-b", &branch]);

    let worktree = worktrees_dir(temp.path()).join(&branch);
    assert_the_signal_stopped_the_add(&repo, &worktree, &output);
    assert_no_made_branch_line(&output);
}

/// A smudge filter deletes the branch of the run and then fails, so git removes
/// the worktree. The branch is not there, so no line says that it stays.
#[test]
fn a_failed_checkout_that_lost_the_branch_does_not_say_that_the_branch_stays() {
    let branch = unique_branch("lost");
    let branch_ref = shellquote::shell_quote(&format!("refs/heads/{branch}"));
    let (_temp, repo) =
        repo_with_smudge_filter("lose", &format!("git update-ref -d {branch_ref}; false"));

    let output = run_nwt(&repo, &["-b", &branch]);

    assert_the_hook_is_not_blamed(&output);
    let stated = format!("refs/heads/{branch}");
    assert!(
        !run_git(&repo, &["show-ref", "--verify", "--quiet", &stated]),
        "the fixture must delete the branch during the checkout"
    );
    assert_no_made_branch_line(&output);
}

/// A `-c <ref>` run whose add a signal stops made no branch, so it says nothing
/// about one. Nothing proves that the worktree at the path is of this run, so
/// the one error line says that git did not confirm it.
#[test]
fn a_signal_that_stops_a_checkout_run_leaves_no_made_branch() {
    let (temp, repo) = init_repo();
    let tag = unique_branch("killed-tag");
    assert!(run_git(&repo, &["tag", &tag]), "git tag failed");
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_post_checkout_hook(&repo, hooks.path(), "kill -KILL \"$PPID\"\n");

    let output = run_nwt(&repo, &["-c", &tag]);

    assert_the_hook_is_not_blamed(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let worktree = only_worktree(&worktrees_dir(temp.path()));
    let expected = add_killed_unconfirmed_line(worktree.to_str().expect("a UTF-8 path"));
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with(NWT_ERROR_PREFIX))
        .collect();
    assert_eq!(
        errors,
        [expected.as_str()],
        "the one error line must not call the worktree new. stderr:\n{stderr}"
    );
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with(MADE_BRANCH_PREFIX)),
        "the run made no branch:\n{stderr}"
    );
}

/// A `-c <ref>` run made no branch, and its hook exits with the code that git
/// also uses for its own refusal. The listed worktree is still of this run.
#[test]
fn a_checkout_run_whose_hook_exits_128_is_a_failed_hook() {
    let (temp, repo) = init_repo();
    let tag = unique_branch("die-tag");
    assert!(run_git(&repo, &["tag", &tag]), "git tag failed");
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_post_checkout_hook(&repo, hooks.path(), &format!("exit {GIT_DIE_EXIT_CODE}\n"));

    let output = run_nwt(&repo, &["-c", &tag]);

    let worktree = only_worktree(&worktrees_dir(temp.path()));
    assert_the_hook_kept_with_status(&repo, &worktree, &output, GIT_DIE_EXIT_CODE);
    assert_names_no_collision(&output);
}

/// A hook that a signal kills is a failed hook. Git does not stop: it exits 137.
#[test]
fn a_hook_that_a_signal_stops_is_a_failed_hook() {
    let (temp, repo) = init_repo();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_post_checkout_hook(&repo, hooks.path(), "kill -KILL $$\n");

    let branch = unique_branch("hook-killed");
    let output = run_nwt(&repo, &["-b", &branch]);

    let worktree = worktrees_dir(temp.path()).join(&branch);
    let expected = format!(
        "Error: the {HOOK_NAME} hook failed (exit status: 137). The new worktree stays at '{}'.",
        worktree.display()
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with(NWT_ERROR_PREFIX))
        .collect();
    assert_eq!(output.status.code(), Some(WORKTREE_FAILED), "{stderr}");
    assert_eq!(errors, [expected.as_str()], "stderr:\n{stderr}");
}

/// A plain add for `-b <branch>` whose `post-checkout` hook fails keeps the
/// worktree and the branch, and the error line names the hook.
///
/// The run made the branch, so the question "is this branch there?" gives yes
/// after the failure. Issue #494: `nwt` answered that the branch already exists.
#[test]
fn a_failed_post_checkout_hook_keeps_the_worktree_and_the_branch() {
    let (temp, repo) = init_repo();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());

    let branch = unique_branch("hook-fails");
    let output = run_nwt(&repo, &["-b", &branch]);

    let worktree = worktrees_dir(temp.path()).join(&branch);
    assert_the_failed_hook_kept(&repo, &worktree, &output);
    assert_names_no_collision(&output);
    assert_the_branch_is_there(&repo, &branch);
    assert!(
        worktree.join("README.md").is_file(),
        "a plain add writes the files before the hook runs"
    );
}

/// A plain add with a random name whose `post-checkout` hook fails keeps the
/// worktree and the branch, and the error line names the hook.
///
/// The branch takes the random name of the directory, so the run makes it, as
/// for `-b`.
#[test]
fn a_failed_post_checkout_hook_with_a_random_name_names_the_hook() {
    let (temp, repo) = init_repo();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());

    let output = run_nwt(&repo, &[]);

    let worktree = only_worktree(&worktrees_dir(temp.path()));
    assert_the_failed_hook_kept(&repo, &worktree, &output);
    assert_names_no_collision(&output);
    let branch = worktree
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a random name is UTF-8");
    assert_the_branch_is_there(&repo, branch);
}

/// A plain add for `-c <ref>` whose `post-checkout` hook fails keeps the
/// worktree, and the error line names the hook.
///
/// Issue #494: `nwt` answered `Failed to create worktree:` and all that git and
/// the hook wrote.
#[test]
fn a_failed_post_checkout_hook_with_a_checkout_names_the_hook() {
    let (temp, repo) = init_repo();
    let branch = unique_branch("checkout-hook-fails");
    assert!(run_git(&repo, &["branch", &branch]), "git branch failed");
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());

    let output = run_nwt(&repo, &["-c", &branch]);

    let worktree = only_worktree(&worktrees_dir(temp.path()));
    assert_the_failed_hook_kept(&repo, &worktree, &output);
    assert_names_no_collision(&output);
}

/// The repository of [`init_repo`] with a new tag, and a `post-checkout` hook
/// that writes [`COLLISION_WORDS`] and then exits with [`HOOK_EXIT_STATUS`].
/// The values are the directory of the fixture, the repository, the tag, and
/// the directory of the hook, which keeps the hook alive.
fn repo_whose_hook_writes_the_words_of_a_collision() -> (TempDir, PathBuf, String, TempDir) {
    let (temp, repo) = init_repo();
    let tag = unique_branch("tag");
    assert!(run_git(&repo, &["tag", &tag]), "git tag failed");
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_post_checkout_hook(
        &repo,
        hooks.path(),
        &format!("echo \"fatal: 'it' {COLLISION_WORDS}\" >&2\nexit {HOOK_EXIT_STATUS}\n"),
    );
    (temp, repo, tag, hooks)
}

/// A git with no `-z` for `git worktree list` still names the failed hook of a
/// `-b <branch>` run.
#[test]
fn a_git_with_no_z_for_the_listing_still_names_the_failed_hook() {
    let (temp, repo) = init_repo();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());
    let fake = git_with_no_z_for_the_worktree_listing();

    let branch = unique_branch("no-z-hook-fails");
    let output = run_nwt_with_fake(&repo, &fake, &["-b", &branch]);
    assert_refused_the_z(&fake);

    let worktree = worktrees_dir(temp.path()).join(&branch);
    assert_the_failed_hook_kept(&repo, &worktree, &output);
    assert_names_no_collision(&output);
}

/// A git with no `-z` for `git worktree list` does not make a second worktree
/// for a failed hook that writes [`COLLISION_WORDS`].
#[test]
fn a_git_with_no_z_for_the_listing_does_not_try_a_new_name_after_a_failed_hook() {
    let (temp, repo, tag, _hooks) = repo_whose_hook_writes_the_words_of_a_collision();
    let fake = git_with_no_z_for_the_worktree_listing();

    let output = run_nwt_with_fake(&repo, &fake, &["-c", &tag]);
    assert_refused_the_z(&fake);

    let worktree = only_worktree(&worktrees_dir(temp.path()));
    assert_the_failed_hook_kept(&repo, &worktree, &output);
}

/// The place of the line in the stderr of `output` that is `expected`.
///
/// # Panics
///
/// Panics when no line of stderr is `expected`.
fn place_of_line(output: &Output, expected: &str) -> usize {
    let stderr = String::from_utf8_lossy(&output.stderr);
    stderr
        .lines()
        .position(|line| line == expected)
        .unwrap_or_else(|| panic!("stderr must hold the line {expected:?}:\n{stderr}"))
}

/// Demand that `output` is a failed run that says that something is at
/// `worktree`, and that git did not confirm that it is the new worktree. The
/// result is the place of that line in stderr.
fn assert_says_something_is_at(worktree: &Path, output: &Output) -> usize {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(WORKTREE_FAILED),
        "the add must fail:\n{stderr}"
    );
    assert!(
        output.stdout.is_empty(),
        "a failed run prints no path:\n{stderr}"
    );
    let stated = worktree.to_str().expect("a UTF-8 path");
    place_of_line(output, &unconfirmed_worktree_line(stated))
}

/// A hook that writes [`COLLISION_WORDS`] and then fails, and a git that gives
/// no listing after the add. `nwt` does not know what stays. It says that
/// something is at the path, and it does not try a new name.
#[test]
fn a_git_that_gives_no_listing_after_a_failed_add_does_not_try_a_new_name() {
    let (temp, repo, tag, _hooks) = repo_whose_hook_writes_the_words_of_a_collision();
    let fake = git_that_gives_no_worktree_listing();

    let output = run_nwt_with_fake(&repo, &fake, &["-c", &tag]);

    let worktree = only_worktree(&worktrees_dir(temp.path()));
    assert_says_something_is_at(&worktree, &output);
}

/// A failed `-b <branch>` add, and a git that gives no listing after it. `nwt`
/// says that something is at the path, and then that the branch stays. Git
/// refuses to delete the branch while the worktree uses it, so the order
/// matters.
#[test]
fn a_git_that_gives_no_listing_after_a_failed_add_names_the_path_before_the_branch() {
    let (temp, repo) = init_repo();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());
    let fake = git_that_gives_no_worktree_listing();

    let branch = unique_branch("no-listing-hook-fails");
    let output = run_nwt_with_fake(&repo, &fake, &["-b", &branch]);

    let worktree = worktrees_dir(temp.path()).join(&branch);
    let at_the_path = assert_says_something_is_at(&worktree, &output);
    let at_the_branch = place_of_line(&output, &made_branch_stays_line(&branch));
    assert!(
        at_the_path < at_the_branch,
        "the line about the path comes first:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Demand that a `-b <branch>` run does not say that something is at the path,
/// when `spoil` made the worktrees directory a path where git can make no
/// worktree. The path of the worktree then gives an error that is not "not
/// found".
fn assert_a_spoiled_worktrees_directory_holds_nothing(spoil: impl FnOnce(&Path)) {
    let (temp, repo) = init_repo();
    let worktrees = worktrees_dir(temp.path());
    spoil(&worktrees);

    let branch = unique_branch("spoiled");
    let output = run_nwt(&repo, &["-b", &branch]);

    assert_the_hook_is_not_blamed(&output);
    assert_says_the_run_made(&branch, &output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stated = worktrees.join(&branch);
    let line = unconfirmed_worktree_line(stated.to_str().expect("a UTF-8 path"));
    assert!(!stderr.contains(&line), "nothing is at the path:\n{stderr}");
}

/// A regular file is where the worktrees directory must be.
#[test]
fn a_worktrees_directory_that_is_a_file_holds_nothing() {
    assert_a_spoiled_worktrees_directory_holds_nothing(|worktrees| {
        std::fs::write(worktrees, "").expect("write the file at the worktrees directory");
    });
}

/// The worktrees directory is a symbolic link to itself, so nothing can read a
/// path below it. That is not a git that gives no listing.
#[test]
fn a_worktrees_directory_that_is_a_link_to_itself_holds_nothing() {
    assert_a_spoiled_worktrees_directory_holds_nothing(|worktrees| {
        std::os::unix::fs::symlink(worktrees, worktrees).expect("link the directory to itself");
    });
}

/// A signal stops the add of a run whose worktrees directory is a regular file.
/// Nothing can be at the path, so the one error line says that no worktree stays.
#[test]
fn a_signal_below_a_file_leaves_no_worktree() {
    let (temp, repo) = init_repo();
    std::fs::write(worktrees_dir(temp.path()), "").expect("write the file");
    let fake = FakeGit::scripted(|real, _dir| {
        format!(
            "#!/bin/sh\n\
             [ \"$1 $2\" != 'worktree add' ] || kill -KILL $$\n\
             exec '{real}' \"$@\"\n"
        )
    });

    let branch = unique_branch("killed-below-a-file");
    let output = run_nwt_with_fake(&repo, &fake, &["-b", &branch]);

    assert_the_signal_left_no_worktree("signal: 9 (SIGKILL)", true, &output);
    assert_says_the_run_made(&branch, &output);
}

/// A fake git that puts a directory with a file in it at the path of the first
/// `git worktree add` call, one time, and then runs the real git. Another
/// program that takes the path between the check and the add does the same.
fn git_with_a_path_that_another_program_takes() -> FakeGit {
    FakeGit::scripted(|real, dir| {
        format!(
            "#!/bin/sh\n\
             if [ \"$1 $2\" = 'worktree add' ] && [ ! -e '{dir}/path-taken' ]; then\n\
             \x20 printf '%s' \"$3\" > '{dir}/path-taken'\n\
             \x20 mkdir -p \"$3\" && : > \"$3/in-use\"\n\
             fi\n\
             exec '{real}' \"$@\"\n"
        )
    })
}

/// A directory that another program made at the path is not in the listing of
/// git, so `nwt` tries a new name.
#[test]
fn a_path_that_the_listing_does_not_hold_gets_a_new_name() {
    let (temp, repo) = init_repo();
    let tag = unique_branch("taken-tag");
    assert!(run_git(&repo, &["tag", &tag]), "git tag failed");
    let fake = git_with_a_path_that_another_program_takes();

    let output = run_nwt_with_fake(&repo, &fake, &["-c", &tag]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "the run must succeed:\n{stderr}");
    let printed = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim_end());
    let entries: Vec<PathBuf> = std::fs::read_dir(worktrees_dir(temp.path()))
        .expect("read the worktrees directory")
        .map(|entry| entry.expect("read a directory entry").path())
        .collect();
    let taken: Vec<&PathBuf> = entries
        .iter()
        .filter(|path| path.join("in-use").is_file())
        .collect();
    assert_eq!(
        taken.len(),
        1,
        "the fixture must take one path: {entries:?}"
    );
    assert_ne!(canonical(&printed), canonical(taken[0]), "{stderr}");
    assert!(printed.join("README.md").is_file(), "a new worktree");
}

/// A hook that writes [`COLLISION_WORDS`] and then fails is a failed hook, and
/// not a directory name that is taken.
///
/// The stderr of git holds all that the hook writes. `-c <ref>` picks a random
/// directory name, and a taken name makes `nwt` try again with a new one. The
/// ref is a tag, so each new attempt can check it out, and each one leaves one
/// more worktree. [`only_worktree`] demands one worktree.
#[test]
fn a_hook_that_writes_the_words_of_a_collision_is_still_a_failed_hook() {
    let (temp, repo, tag, _hooks) = repo_whose_hook_writes_the_words_of_a_collision();

    let output = run_nwt(&repo, &["-c", &tag]);

    let worktree = only_worktree(&worktrees_dir(temp.path()));
    assert_the_failed_hook_kept(&repo, &worktree, &output);
}

/// A worktrees directory that a symbolic link names does not hide the kept
/// worktree.
///
/// Git lists the resolved path of a worktree, and `nwt` prints the path that
/// `nwt.worktreesDir` states. The two name one directory.
#[test]
fn a_failed_post_checkout_hook_below_a_symbolic_link_names_the_hook() {
    let (temp, repo) = init_repo();
    let real = temp.path().join("real");
    std::fs::create_dir(&real).expect("create the real worktrees directory");
    let link = temp.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("link the worktrees directory");
    let stated = link.to_str().expect("a UTF-8 path");
    assert!(
        run_git(&repo, &["config", "nwt.worktreesDir", stated]),
        "git config nwt.worktreesDir failed"
    );
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());

    let branch = unique_branch("linked-hook-fails");
    let output = run_nwt(&repo, &["-b", &branch]);

    assert_the_failed_hook_kept(&repo, &link.join(&branch), &output);
    assert_names_no_collision(&output);
}

/// Run [`assert_a_hook_that_moves_head_is_a_failed_hook`] with a hook that
/// renames the branch of the run.
fn assert_a_rename_is_a_failed_hook(hook_status: i32) {
    let branch = unique_branch("renames");
    let renamed = shellquote::shell_quote(&unique_branch("renamed"));
    let move_head = format!("git branch -m {renamed}");
    assert_a_hook_that_moves_head_is_a_failed_hook(&branch, &move_head, hook_status);
}

/// Run [`assert_a_hook_that_moves_head_is_a_failed_hook`] with a hook that
/// switches to a new branch.
fn assert_a_switch_is_a_failed_hook(hook_status: i32) {
    let branch = unique_branch("switches");
    let other = shellquote::shell_quote(&unique_branch("other"));
    let move_head = format!("{SWITCH_IN_HOOK} -c {other}");
    assert_a_hook_that_moves_head_is_a_failed_hook(&branch, &move_head, hook_status);
}

/// Run [`assert_a_hook_that_moves_head_is_a_failed_hook`] with a hook that
/// detaches `HEAD`.
fn assert_a_detach_is_a_failed_hook(hook_status: i32) {
    let branch = unique_branch("detaches");
    let move_head = format!("{SWITCH_IN_HOOK} --detach");
    assert_a_hook_that_moves_head_is_a_failed_hook(&branch, &move_head, hook_status);
}

/// A hook that renames the branch of the run and then fails is a failed hook.
#[test]
fn a_hook_that_renames_the_branch_and_fails_is_a_failed_hook() {
    assert_a_rename_is_a_failed_hook(HOOK_EXIT_STATUS);
}

/// A hook that switches to a new branch and then fails is a failed hook.
#[test]
fn a_hook_that_switches_to_a_new_branch_and_fails_is_a_failed_hook() {
    assert_a_switch_is_a_failed_hook(HOOK_EXIT_STATUS);
}

/// A hook that detaches `HEAD` and then fails is a failed hook.
#[test]
fn a_hook_that_detaches_head_and_fails_is_a_failed_hook() {
    assert_a_detach_is_a_failed_hook(HOOK_EXIT_STATUS);
}

/// A hook that switches to two new branches and then fails is a failed hook.
///
/// The branch before `HEAD` is then the first of the two, and the branch of the
/// run is still there. So only the exit code tells that git kept the worktree of
/// this run.
#[test]
fn a_hook_that_moves_head_two_times_and_fails_is_a_failed_hook() {
    let branch = unique_branch("switches-twice");
    let first = shellquote::shell_quote(&unique_branch("first"));
    let second = shellquote::shell_quote(&unique_branch("second"));
    let move_head = format!("{SWITCH_IN_HOOK} -c {first}\n{SWITCH_IN_HOOK} -c {second}");
    assert_a_hook_that_moves_head_is_a_failed_hook(&branch, &move_head, HOOK_EXIT_STATUS);
}

/// A rename, then the exit code of a git that refuses.
#[test]
fn a_hook_that_renames_the_branch_and_exits_128_is_a_failed_hook() {
    assert_a_rename_is_a_failed_hook(GIT_DIE_EXIT_CODE);
}

/// A switch to a new branch, then the exit code of a git that refuses.
#[test]
fn a_hook_that_switches_to_a_new_branch_and_exits_128_is_a_failed_hook() {
    assert_a_switch_is_a_failed_hook(GIT_DIE_EXIT_CODE);
}

/// A detach, then the exit code of a git that refuses.
#[test]
fn a_hook_that_detaches_head_and_exits_128_is_a_failed_hook() {
    assert_a_detach_is_a_failed_hook(GIT_DIE_EXIT_CODE);
}

/// A sparse run whose `post-checkout` hook fails keeps the same contract as a
/// plain add.
///
/// The hook runs after the sparse files are written, so the worktree is sparse
/// and stays sparse.
#[test]
fn a_failed_post_checkout_hook_on_the_sparse_path_keeps_the_worktree_and_the_branch() {
    let (temp, repo) = init_repo_with_heavy_dir();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());

    let branch = unique_branch("sparse-hook-fails");
    let output = run_nwt(&repo, &["-b", &branch, "--sparse-exclude", HEAVY_DIR]);

    let worktree = worktrees_dir(temp.path()).join(&branch);
    assert_the_failed_hook_kept(&repo, &worktree, &output);
    assert_names_no_collision(&output);
    assert_the_branch_is_there(&repo, &branch);
    assert!(
        worktree.join("README.md").is_file(),
        "the sparse files are written before the hook runs"
    );
    assert!(
        !worktree.join(HEAVY_DIR).exists(),
        "the kept worktree stays sparse: {}",
        worktree.display()
    );
}

/// A sparse run whose `git hook run` a signal stops keeps the worktree and the
/// branch. The error line names the signal, and does not say that the hook
/// failed. The command of that line removes the worktree.
#[test]
fn a_git_hook_run_that_a_signal_stops_names_the_signal() {
    let (temp, repo) = init_repo_with_heavy_dir();
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_post_checkout_hook(&repo, hooks.path(), "kill -KILL \"$PPID\"\n");

    let branch = unique_branch("hook-run-killed");
    let output = run_nwt(&repo, &["-b", &branch, "--sparse-exclude", HEAVY_DIR]);

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(WORKTREE_FAILED), "{stderr}");
    assert!(stdout.is_empty(), "a failed run prints no path: {stdout:?}");

    let worktree = worktrees_dir(temp.path()).join(&branch);
    let stated = worktree.to_str().expect("a UTF-8 path");
    let expected = format!(
        "Error: a signal stopped 'git hook run' (signal: 9 (SIGKILL)), so the {HOOK_NAME} hook \
         can be incomplete. The new worktree stays at '{stated}'. Remove it with: git worktree \
         remove --force {}",
        shellquote::shell_quote(stated)
    );
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with(NWT_ERROR_PREFIX))
        .collect();
    assert_eq!(
        errors,
        [expected.as_str()],
        "the one error line must name the signal and the kept worktree. stderr:\n{stderr}"
    );

    assert!(worktree.is_dir(), "the worktree stays: {stated}");
    assert_the_branch_is_there(&repo, &branch);
    assert!(
        run_git(&repo, &["worktree", "remove", "--force", stated]),
        "the command of the error line must remove the worktree"
    );
    assert!(!worktree.exists(), "the worktree is gone: {stated}");
}

/// A branch that was there before the run is still named as such, in a
/// repository whose `post-checkout` hook fails.
///
/// `git branch` refuses the name, so no add starts and no hook runs.
#[test]
fn a_branch_that_was_there_before_the_run_is_not_a_failed_hook() {
    let (temp, repo) = init_repo();
    let branch = unique_branch("taken");
    assert!(run_git(&repo, &["branch", &branch]), "git branch failed");
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());

    let output = run_nwt(&repo, &["-b", &branch]);

    assert_the_hook_is_not_blamed(&output);
    let worktree = worktrees_dir(temp.path()).join(&branch);
    assert!(
        !worktree.exists(),
        "a refused branch name makes no worktree: {}",
        worktree.display()
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = format!("Error: Branch '{branch}' {COLLISION_WORDS}.");
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
}

/// A path that git still lists, but whose directory is gone, is not a kept
/// worktree.
///
/// A person who removes a worktree with `rm -rf` leaves its entry in the
/// listing. Git refuses a new add at that path, and it runs no hook. So the
/// entry alone does not prove that this run made a worktree.
#[test]
fn a_stale_entry_in_the_worktree_listing_is_not_a_failed_hook() {
    let (temp, repo) = init_repo();
    let branch = unique_branch("stale");
    let worktree = worktrees_dir(temp.path()).join(&branch);
    let stated = worktree.to_str().expect("a UTF-8 path");
    assert!(
        run_git(&repo, &["worktree", "add", "--detach", stated]),
        "git worktree add failed"
    );
    std::fs::remove_dir_all(&worktree).expect("remove the worktree without git");
    let listing = git_stdout(&repo, &["worktree", "list", "--porcelain"]);
    assert!(
        listing.contains(&branch),
        "the fixture must start with a stale entry:\n{listing}"
    );
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());

    let output = run_nwt(&repo, &["-b", &branch]);

    assert_the_hook_is_not_blamed(&output);
    assert_says_the_run_made(&branch, &output);
    assert!(
        !worktree.exists(),
        "the refused add makes no worktree: {}",
        worktree.display()
    );
}

/// A directory that another program makes at the path during the run is not a
/// kept worktree.
///
/// `nwt` looks at the path before the add, so only a directory that arrives
/// later gets here. The fixture makes it at a known moment: git runs the
/// `reference-transaction` hook when `nwt` makes the branch, before the add,
/// and that hook makes the directory with a file in it. Git then refuses the
/// path, and it does not list it. So the directory alone does not prove that
/// this run made a worktree.
#[test]
fn a_directory_that_git_does_not_list_is_not_a_failed_hook() {
    let (temp, repo) = init_repo();
    let branch = unique_branch("intruder");
    let worktree = worktrees_dir(temp.path()).join(&branch);
    let hooks = tempfile::TempDir::new().expect("create the hooks directory");
    install_failing_post_checkout_hook(&repo, hooks.path());
    let intruder = shellquote::shell_quote(worktree.to_str().expect("a UTF-8 path"));
    write_executable(
        hooks.path().join("reference-transaction"),
        format!("#!/bin/sh\nmkdir -p {intruder}\necho intruder > {intruder}/file\n"),
    )
    .expect("write the reference-transaction hook");

    let output = run_nwt(&repo, &["-b", &branch]);

    assert_the_hook_is_not_blamed(&output);
    assert_says_the_run_made(&branch, &output);
    assert!(
        worktree.join("file").is_file(),
        "the fixture must make the directory during the run: {}",
        worktree.display()
    );
}

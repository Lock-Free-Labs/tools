//! What `nwt` says when another run takes the same branch during its own run.
//!
//! Two runs of `nwt -b <name>` can start at the same time. Git makes a ref
//! atomically, so only one run gets the branch. The other run must say that the
//! branch is there. It must not blame a hook, and it must not tell the user to
//! delete the branch or the worktree of the first run.
//!
//! No test starts a real race. A fake `git` does the work of the other run with
//! the real git, one time, immediately before a chosen command of `nwt`.
//!
//! Unix only: the fake git is a POSIX `sh` script.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Output;

use crate::branch_tracks_remote::{
    clone_whose_remote_holds, run_nwt, run_nwt_with_path, REMOTE_BRANCH,
};
use crate::support::fake_git::FakeGit;
use crate::support::{
    add_killed_unconfirmed_line, git_stdout, init_repo, made_branch_stays_line, nanos, nwt_command,
    run_git, MADE_BRANCH_PREFIX,
};

/// The exit code `nwt` returns when git does not make the worktree.
const WORKTREE_FAILED: i32 = 7;

/// The exit code `nwt` returns when the directory of the worktree is taken.
const NAME_COLLISION: i32 = 5;

/// The exit code `nwt` returns when a git command cannot start.
const GIT_COMMAND_ERROR: i32 = 6;

/// The name `nwt` gives the hook in its error line.
const HOOK_NAME: &str = "post-checkout";

/// The exit status of the fake git when the work of the other run fails.
const OTHER_RUN_FAILED_STATUS: i32 = 98;

/// The `case` pattern of `"$1 $2"` for the first command of `nwt` that can make
/// the branch.
const MAKES_THE_BRANCH: &str = "'branch '*|'worktree add'";

/// The `case` pattern of `"$1 $2"` for the worktree add of `nwt`.
const ADDS_THE_WORKTREE: &str = "'worktree add'";

/// A branch name that no concurrent copy of this suite can also hold.
fn unique_branch(label: &str) -> String {
    format!("{label}-{}-{}", std::process::id(), nanos())
}

/// The line that `nwt` writes when `branch` is there.
fn branch_exists_line(branch: &str) -> String {
    format!("Error: Branch '{branch}' already exists.")
}

/// The path that `nwt` gives the worktree of `branch`, for a repository at
/// `<temp>/repo`.
fn worktree_path(temp: &Path, branch: &str) -> PathBuf {
    std::fs::canonicalize(temp)
        .expect("resolve the temporary directory")
        .join("repo-worktrees")
        .join(branch)
}

/// A fake git that runs the real git with `other_run`, one time, immediately
/// before the first call whose `"$1 $2"` matches `pattern`.
fn git_with_another_run_before(pattern: &str, other_run: &[&str]) -> FakeGit {
    git_with_another_run(pattern, other_run, "")
}

/// A fake git that does as [`git_with_another_run_before`] says, but it stops
/// itself with SIGKILL in place of the matched call.
fn git_with_another_run_and_a_signal(pattern: &str, other_run: &[&str]) -> FakeGit {
    git_with_another_run(pattern, other_run, "\n      kill -KILL $$")
}

/// The script of the two fake gits above. `then` is what the fake git does
/// after the other run, before it runs the matched call.
fn git_with_another_run(pattern: &str, other_run: &[&str], then: &str) -> FakeGit {
    let other_run: Vec<String> = other_run
        .iter()
        .map(|argument| shellquote::shell_quote(argument))
        .collect();
    let other_run = other_run.join(" ");
    FakeGit::scripted(|real, dir| {
        format!(
            "#!/bin/sh\n\
             if [ ! -e '{dir}/other-run-done' ]; then\n\
             \x20 case \"$1 $2\" in\n\
             \x20   {pattern})\n\
             \x20     : > '{dir}/other-run-done'\n\
             \x20     '{real}' {other_run} > /dev/null 2>&1 || exit {OTHER_RUN_FAILED_STATUS}{then} ;;\n\
             \x20 esac\n\
             fi\n\
             exec '{real}' \"$@\"\n"
        )
    })
}

/// Run `nwt -b <branch>` in `repo` with `fake` first on the `PATH` of the
/// child.
fn run_nwt_with(repo: &Path, fake: &FakeGit, branch: &str) -> Output {
    nwt_command(repo)
        .args(["-b", branch, "--no-copy-env", "--no-bootstrap-hooks"])
        .env("PATH", fake.path_env())
        .output()
        .expect("run the nwt binary")
}

/// Demand that `output` is a run that exits `code`, prints no path, and does
/// not blame the hook.
fn assert_failed_without_the_hook(output: &Output, code: i32) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "stderr:\n{stderr}");
    assert!(output.stdout.is_empty(), "a failed run prints no path");
    assert!(
        !stderr.contains(HOOK_NAME),
        "no hook ran, so no line names it:\n{stderr}"
    );
}

/// Demand that `output` is a run that lost `branch` to another run.
fn assert_the_branch_is_taken(output: &Output, branch: &str) {
    assert_failed_without_the_hook(output, WORKTREE_FAILED);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = branch_exists_line(branch);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with(MADE_BRANCH_PREFIX)),
        "this run did not make the branch:\n{stderr}"
    );
}

/// Demand that `branch` is a branch of `repo`.
fn assert_the_branch_is_there(repo: &Path, branch: &str) {
    let branch_ref = format!("refs/heads/{branch}");
    assert!(
        run_git(repo, &["show-ref", "--verify", "--quiet", &branch_ref]),
        "the branch {branch} must stay"
    );
}

/// Demand that git lists a worktree at `worktree` that has `branch` checked
/// out.
fn assert_the_worktree_is_there(repo: &Path, worktree: &Path, branch: &str) {
    let listing = git_stdout(repo, &["worktree", "list", "--porcelain"]);
    let path_line = format!("worktree {}", worktree.display());
    let branch_line = format!("branch refs/heads/{branch}");
    assert!(
        listing.split("\n\n").any(|entry| {
            entry.lines().any(|line| line == path_line)
                && entry.lines().any(|line| line == branch_line)
        }),
        "the worktree of the other run must stay at {}:\n{listing}",
        worktree.display()
    );
}

/// Demand that `output` says that git did not confirm the worktree at
/// `worktree`, and does not say that the new worktree stays there. The run that
/// the signal stopped has no proof that the worktree is its own.
fn assert_the_worktree_is_not_confirmed(output: &Output, worktree: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = add_killed_unconfirmed_line(worktree);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
    assert!(
        !stderr.contains("The new worktree stays"),
        "the worktree at the path is of the other run:\n{stderr}"
    );
}

/// The other run made the branch and a worktree at the same path, as a second
/// `nwt -b <name>` does.
#[test]
fn another_run_with_the_same_branch_and_path_is_a_branch_that_exists() {
    let (temp, repo) = init_repo();
    let branch = unique_branch("same-run");
    let worktree = worktree_path(temp.path(), &branch);
    let stated = worktree.to_str().expect("a UTF-8 path");
    let fake = git_with_another_run_before(
        MAKES_THE_BRANCH,
        &["worktree", "add", stated, "-b", &branch],
    );

    let output = run_nwt_with(&repo, &fake, &branch);

    assert_the_branch_is_taken(&output, &branch);
    assert_the_branch_is_there(&repo, &branch);
    assert_the_worktree_is_there(&repo, &worktree, &branch);
}

/// The other run made only the branch.
#[test]
fn a_branch_that_another_run_makes_during_the_run_is_a_branch_that_exists() {
    let (_temp, repo) = init_repo();
    let branch = unique_branch("same-branch");
    let fake = git_with_another_run_before(MAKES_THE_BRANCH, &["branch", &branch]);

    let output = run_nwt_with(&repo, &fake, &branch);

    assert_the_branch_is_taken(&output, &branch);
    assert_the_branch_is_there(&repo, &branch);
}

/// The other run made a worktree at the same path with a different branch, as
/// `nwt -b a/b` and `nwt -b a_b` can do. This run made its branch, and it says
/// so.
#[test]
fn another_worktree_at_the_path_is_not_a_failed_hook() {
    let (temp, repo) = init_repo();
    let branch = unique_branch("same-path");
    let other_branch = format!("{branch}-other");
    let worktree = worktree_path(temp.path(), &branch);
    let stated = worktree.to_str().expect("a UTF-8 path");
    let fake = git_with_another_run_before(
        ADDS_THE_WORKTREE,
        &["worktree", "add", stated, "-b", &other_branch],
    );

    let output = run_nwt_with(&repo, &fake, &branch);

    assert_failed_without_the_hook(&output, WORKTREE_FAILED);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = made_branch_stays_line(&branch);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
    assert_the_worktree_is_there(&repo, &worktree, &other_branch);
}

/// The other run made a worktree at the same path with a different branch, and
/// then a signal stopped the add of this run. Git did not look at the path, so
/// the worktree there is not the new worktree.
#[test]
fn another_worktree_at_the_path_after_a_signal_is_not_the_new_worktree() {
    let (temp, repo) = init_repo();
    let branch = unique_branch("killed-same-path");
    let other_branch = format!("{branch}-other");
    let worktree = worktree_path(temp.path(), &branch);
    let stated = worktree.to_str().expect("a UTF-8 path");
    let fake = git_with_another_run_and_a_signal(
        ADDS_THE_WORKTREE,
        &["worktree", "add", stated, "-b", &other_branch],
    );

    let output = run_nwt_with(&repo, &fake, &branch);

    assert_failed_without_the_hook(&output, WORKTREE_FAILED);
    assert_the_worktree_is_not_confirmed(&output, stated);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let made = made_branch_stays_line(&branch);
    assert!(
        stderr.lines().any(|line| line == made),
        "stderr must hold the line {made:?}:\n{stderr}"
    );
    assert_the_worktree_is_there(&repo, &worktree, &other_branch);
}

/// A repository with no commit at `HEAD`, at `<temp>/repo`.
fn repo_with_no_commit() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::TempDir::new().expect("create a temporary directory");
    let repo = temp.path().join("repo");
    std::fs::create_dir(&repo).expect("create the repository directory");
    assert!(run_git(&repo, &["init"]), "git init failed");
    (temp, repo)
}

/// In a repository with no commit, git runs no hook. So a worktree that the
/// other run made at the path is a directory that is taken.
#[test]
fn another_worktree_in_a_repository_with_no_commit_is_a_taken_directory() {
    let (temp, repo) = repo_with_no_commit();
    let branch = unique_branch("orphan-race");
    let worktree = worktree_path(temp.path(), &branch);
    let stated = worktree.to_str().expect("a UTF-8 path");
    let fake = git_with_another_run_before(
        ADDS_THE_WORKTREE,
        &["worktree", "add", stated, "-b", &branch],
    );

    let output = run_nwt_with(&repo, &fake, &branch);

    assert_failed_without_the_hook(&output, NAME_COLLISION);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = format!("Error: Directory '{stated}' already exists");
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
    assert!(worktree.is_dir(), "the worktree of the other run stays");
}

/// In a repository with no commit, the run makes no branch before the add. The
/// other run made a worktree at the path, and then a signal stopped the add of
/// this run. Nothing proves that the worktree there is of this run.
#[test]
fn another_worktree_in_a_repository_with_no_commit_after_a_signal_is_not_the_new_worktree() {
    let (temp, repo) = repo_with_no_commit();
    let branch = unique_branch("orphan-killed");
    let other_branch = format!("{branch}-other");
    let worktree = worktree_path(temp.path(), &branch);
    let stated = worktree.to_str().expect("a UTF-8 path");
    let fake = git_with_another_run_and_a_signal(
        ADDS_THE_WORKTREE,
        &["worktree", "add", stated, "-b", &other_branch],
    );

    let output = run_nwt_with(&repo, &fake, &branch);

    assert_failed_without_the_hook(&output, WORKTREE_FAILED);
    assert_the_worktree_is_not_confirmed(&output, stated);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with(MADE_BRANCH_PREFIX)),
        "this run made no branch:\n{stderr}"
    );
    assert_the_worktree_is_there(&repo, &worktree, &other_branch);
}

/// A repository with no commit has no `HEAD` commit for a new branch. Git makes
/// an orphan worktree, and `nwt` prints its path.
#[test]
fn a_repository_with_no_commit_gets_its_worktree() {
    let (temp, repo) = repo_with_no_commit();
    let branch = unique_branch("orphan");

    let output = nwt_command(&repo)
        .args(["-b", &branch, "--no-copy-env", "--no-bootstrap-hooks"])
        .output()
        .expect("run the nwt binary");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "stderr:\n{stderr}");
    let worktree = worktree_path(temp.path(), &branch);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim_end(),
        worktree.to_str().expect("a UTF-8 path")
    );
    assert!(worktree.is_dir(), "stderr:\n{stderr}");
}

/// A lock on `.git/config` stops git when it writes the upstream. The run made
/// the branch before that, so it says so.
#[test]
fn an_upstream_that_git_cannot_write_leaves_a_branch_that_the_run_made() {
    let fixture = clone_whose_remote_holds(REMOTE_BRANCH);
    std::fs::write(fixture.clone.join(".git").join("config.lock"), "")
        .expect("write the lock file");

    let output = run_nwt(&fixture, &["-b", REMOTE_BRANCH]);

    assert_failed_without_the_hook(&output, WORKTREE_FAILED);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = made_branch_stays_line(REMOTE_BRANCH);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
    assert!(
        !stderr.contains(&branch_exists_line(REMOTE_BRANCH)),
        "the branch was not there before the run:\n{stderr}"
    );
    assert_the_branch_is_there(&fixture.clone, REMOTE_BRANCH);
}

/// With `branch.autoSetupMerge=always`, `git branch` makes a branch at `HEAD`
/// and then writes its upstream. A lock on `.git/config` stops that write, and
/// git exits 1. The branch was not there before the run, so `nwt` gives the
/// reason of git. It does not know who made the branch, and it says so.
#[test]
fn a_branch_at_head_whose_upstream_git_cannot_write_is_not_a_branch_that_exists() {
    let (_temp, repo) = init_repo();
    assert!(
        run_git(&repo, &["config", "branch.autoSetupMerge", "always"]),
        "git config failed"
    );
    std::fs::write(repo.join(".git").join("config.lock"), "").expect("write the lock file");
    let branch = unique_branch("locked-config");

    let output = nwt_command(&repo)
        .args(["-b", &branch, "--no-copy-env", "--no-bootstrap-hooks"])
        .output()
        .expect("run the nwt binary");

    assert_failed_without_the_hook(&output, WORKTREE_FAILED);
    assert_the_branch_is_there(&repo, &branch);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let taken = branch_exists_line(&branch);
    assert!(
        !stderr.lines().any(|line| line == taken),
        "the branch was not there before the run:\n{stderr}"
    );
    assert!(
        stderr
            .lines()
            .any(|line| line.starts_with("Failed to create worktree: ") && line.contains("config")),
        "stderr must give the reason of git:\n{stderr}"
    );
    let expected = unsure_branch_line(&branch);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
}

/// Git refuses `<branch>/child` when `<branch>` is there, with the exit code for
/// a name that is taken. No branch has the refused name, so `nwt` gives only the
/// reason of git.
#[test]
fn a_refused_name_that_no_branch_has_is_not_a_branch_that_exists() {
    let (_temp, repo) = init_repo();
    let parent = unique_branch("parent");
    assert!(run_git(&repo, &["branch", &parent]), "git branch failed");
    let child = format!("{parent}/child");

    let output = nwt_command(&repo)
        .args(["-b", &child, "--no-copy-env", "--no-bootstrap-hooks"])
        .output()
        .expect("run the nwt binary");

    assert_failed_without_the_hook(&output, WORKTREE_FAILED);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let about_the_branch = [
        branch_exists_line(&child),
        unsure_branch_line(&child),
        made_branch_stays_line(&child),
    ];
    assert!(
        !stderr
            .lines()
            .any(|line| about_the_branch.iter().any(|about| about == line)),
        "no branch has the name:\n{stderr}"
    );
    assert!(
        stderr
            .lines()
            .any(|line| line.starts_with("Failed to create worktree: ") && line.contains(&child)),
        "stderr must give the reason of git:\n{stderr}"
    );
}

/// A fake git that runs each call with the real git, and removes itself after
/// `git branch`. With [`FakeGit::alone_on_path`], the next git command of `nwt`
/// cannot start.
fn git_that_vanishes_after_the_branch() -> FakeGit {
    FakeGit::scripted(|real, dir| {
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = branch ]; then\n\
             \x20 '{real}' \"$@\"; status=$?; /bin/rm -f '{dir}/git'; exit $status\n\
             fi\n\
             exec '{real}' \"$@\"\n"
        )
    })
}

/// Demand that `output` is a run in which a git command could not start, and
/// that it names `branch`, which the run made and which stays in `repo`.
fn assert_cannot_start_and_names_the_branch(output: &Output, repo: &Path, branch: &str) {
    assert_failed_without_the_hook(output, GIT_COMMAND_ERROR);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = made_branch_stays_line(branch);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
    assert_the_branch_is_there(repo, branch);
}

/// Git can fail to start after `git branch` made the branch. The run then says
/// that it made the branch.
#[test]
fn a_worktree_add_that_cannot_start_names_the_branch_that_the_run_made() {
    let (_temp, repo) = init_repo();
    let branch = unique_branch("add-cannot-start");
    let fake = git_that_vanishes_after_the_branch();

    let output = nwt_command(&repo)
        .args(["-b", &branch, "--no-copy-env", "--no-bootstrap-hooks"])
        .env("PATH", fake.alone_on_path())
        .output()
        .expect("run the nwt binary");

    assert_cannot_start_and_names_the_branch(&output, &repo, &branch);
}

/// The same for a run that tracks a remote branch. There the command that
/// cannot start is the `git branch` that sets the upstream.
#[test]
fn an_upstream_command_that_cannot_start_names_the_branch_that_the_run_made() {
    let fixture = clone_whose_remote_holds(REMOTE_BRANCH);
    let fake = git_that_vanishes_after_the_branch();

    let output = run_nwt_with_path(&fixture, &fake.alone_on_path(), &["-b", REMOTE_BRANCH]);

    assert_cannot_start_and_names_the_branch(&output, &fixture.clone, REMOTE_BRANCH);
}

/// The line that `nwt` writes when SIGKILL stops a `git branch` of the run.
const BRANCH_STOPPED_LINE: &str =
    "Failed to create worktree: a signal stopped 'git branch' (signal: 9 (SIGKILL))";

/// The start of the line that `nwt` writes when it does not know who made the
/// branch.
const UNSURE_BRANCH_PREFIX: &str = "The branch '";

/// The line that `nwt` writes when a signal stopped `git branch` and `branch`
/// is there.
fn unsure_branch_line(branch: &str) -> String {
    format!(
        "{UNSURE_BRANCH_PREFIX}{branch}' is there, and nwt does not know if this run made it. \
         If it holds no work of yours, delete it before you run the same command again, with: \
         git branch -D {}",
        shellquote::shell_quote(branch)
    )
}

/// A fake git that stops itself with SIGKILL when an argument matches the
/// `case` pattern `pattern`, and runs each other call with the real git.
fn git_that_a_signal_stops_on(pattern: &str) -> FakeGit {
    FakeGit::scripted(|real, _dir| {
        format!(
            "#!/bin/sh\n\
             for argument in \"$@\"; do\n\
             \x20 case \"$argument\" in\n\
             \x20   {pattern}) kill -KILL $$ ;;\n\
             \x20 esac\n\
             done\n\
             exec '{real}' \"$@\"\n"
        )
    })
}

/// Demand that `output` is a failed run whose `git branch` a signal stopped.
fn assert_names_the_stopped_branch_command(output: &Output) {
    assert_failed_without_the_hook(output, WORKTREE_FAILED);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.lines().any(|line| line == BRANCH_STOPPED_LINE),
        "stderr must hold the line {BRANCH_STOPPED_LINE:?}:\n{stderr}"
    );
}

/// A signal stops the `git branch` that makes the branch. Git writes nothing,
/// so `nwt` gives the reason.
#[test]
fn a_signal_that_stops_git_branch_is_the_reason() {
    let (_temp, repo) = init_repo();
    let branch = unique_branch("branch-killed");
    let fake = git_that_a_signal_stops_on("branch");

    let output = run_nwt_with(&repo, &fake, &branch);

    assert_names_the_stopped_branch_command(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with(MADE_BRANCH_PREFIX)),
        "this run did not make the branch:\n{stderr}"
    );
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with(UNSURE_BRANCH_PREFIX)),
        "the branch is not there:\n{stderr}"
    );
}

/// A fake git that runs `git branch` with the real git, and then stops itself
/// with SIGKILL. It runs each other call with the real git.
fn git_that_a_signal_stops_after_the_branch() -> FakeGit {
    FakeGit::scripted(|real, _dir| {
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = branch ]; then\n\
             \x20 '{real}' \"$@\"; kill -KILL $$\n\
             fi\n\
             exec '{real}' \"$@\"\n"
        )
    })
}

/// A signal stops `git branch` after git made the branch. `nwt` gives the
/// signal as the reason. It does not know who made the branch, and it says so.
#[test]
fn a_signal_after_git_made_the_branch_is_the_reason() {
    let (_temp, repo) = init_repo();
    let branch = unique_branch("killed-after-ref");
    let fake = git_that_a_signal_stops_after_the_branch();

    let output = run_nwt_with(&repo, &fake, &branch);

    assert_names_the_stopped_branch_command(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = unsure_branch_line(&branch);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
    let taken = branch_exists_line(&branch);
    assert!(
        !stderr.lines().any(|line| line == taken),
        "a signal stopped git, so the branch is not the reason:\n{stderr}"
    );
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with(MADE_BRANCH_PREFIX)),
        "nwt does not know who made the branch:\n{stderr}"
    );
    assert_the_branch_is_there(&repo, &branch);
}

/// A signal stops the `git branch` that sets the upstream. The run made the
/// branch before that, so it says so.
#[test]
fn a_signal_that_stops_the_upstream_command_is_the_reason() {
    let fixture = clone_whose_remote_holds(REMOTE_BRANCH);
    let fake = git_that_a_signal_stops_on("--set-upstream-to=*");

    let output = run_nwt_with_path(&fixture, &fake.path_env(), &["-b", REMOTE_BRANCH]);

    assert_names_the_stopped_branch_command(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = made_branch_stays_line(REMOTE_BRANCH);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
    assert_the_branch_is_there(&fixture.clone, REMOTE_BRANCH);
}

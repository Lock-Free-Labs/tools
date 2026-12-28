//! Integration tests pinning what `nwt` says when the branch already exists.
//!
//! `nwt -b <branch>` asks git for a new branch. When that branch is already
//! there, git refuses, and the user needs to hear which of two different
//! problems they have: a branch that exists, which `--checkout` solves, or a
//! directory that exists, which `--random-directory` solves.
//!
//! `nwt` read git's message to tell the two apart, and it read the message for
//! a capital letter git does not write. Git says `fatal: a branch named 'x'
//! already exists`, and the check looked for `A branch named`. The check missed
//! every time, the next check caught the words `already exists`, and every
//! branch collision was reported as a directory collision. The named directory
//! did not exist, and the advice was for the wrong problem.
//!
//! With a random directory name the same miss cost more. A directory collision
//! is a reason to try another name, so `nwt` tried ten of them against the one
//! branch that could never work, and then reported a name collision that never
//! happened.
//!
//! So these tests read the message a user reads. They also drive the case that
//! retries, because a wrong answer there is the expensive one.
//!
//! `nwt` makes the branch before `git worktree add`. When the checkout of the
//! add fails, git removes the worktree, and the branch stays. That branch was
//! not there before the run, so `nwt` gives the reason of git, and it says that
//! this run made the branch.

use std::path::Path;
use std::process::Output;

use crate::support::{
    git_stdout, init_repo, made_branch_stays_line, nanos, nwt_command, repo_with_smudge_filter,
    run_git, MADE_BRANCH_PREFIX,
};

/// Exit code `nwt` returns when git refuses to make the worktree.
const WORKTREE_FAILED: i32 = 7;

/// A branch name no other copy of this suite can be using.
fn unique_branch(label: &str) -> String {
    format!("{label}-{}-{}", std::process::id(), nanos())
}

/// A repository with one commit and `branch` already on it.
fn repo_with_branch(branch: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let (temp, repo) = init_repo();
    assert!(run_git(&repo, &["branch", branch]), "git branch failed");
    (temp, repo)
}

/// Demand that `output` is a run that failed because `branch` was there before
/// the run, and that the advice is the one that solves this collision.
fn assert_names_the_branch_that_exists(branch: &str, output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(WORKTREE_FAILED),
        "a branch collision is a worktree failure, not a name collision:\n{stderr}"
    );
    assert!(
        stderr.contains(&format!("Branch '{branch}' already exists.")),
        "the message must name the branch:\n{stderr}"
    );
    assert!(
        stderr.contains("Use --checkout"),
        "the advice must be the one that solves a branch collision:\n{stderr}"
    );
}

#[test]
fn a_branch_that_exists_is_named_as_a_branch() {
    let branch = unique_branch("taken");
    let (_temp, repo) = repo_with_branch(&branch);

    let output = nwt_command(&repo)
        .args(["-b", &branch, "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");

    assert_names_the_branch_that_exists(&branch, &output);
}

/// `HEAD` can name a branch that has no commit while the repository has other
/// branches, for example after `git checkout --orphan`. Git then refuses the
/// add because of `HEAD`, but the branch collision is the reason to tell: the
/// advice of `nwt` works in this state.
#[test]
fn a_branch_that_exists_is_named_when_head_has_no_commit() {
    let branch = unique_branch("taken-unborn-head");
    let (_temp, repo) = repo_with_branch(&branch);
    let unborn = format!("refs/heads/{}", unique_branch("unborn"));
    assert!(
        run_git(&repo, &["symbolic-ref", "HEAD", &unborn]),
        "git symbolic-ref failed"
    );

    let output = nwt_command(&repo)
        .args(["-b", &branch, "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");

    assert_names_the_branch_that_exists(&branch, &output);

    let advised = nwt_command(&repo)
        .args(["-c", &branch, "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");
    assert!(
        advised.status.success(),
        "the advice must work:\n{}",
        String::from_utf8_lossy(&advised.stderr)
    );
}

#[test]
fn a_branch_that_exists_is_never_reported_as_a_directory() {
    let branch = unique_branch("taken");
    let (temp, repo) = repo_with_branch(&branch);

    let output = nwt_command(&repo)
        .args(["-b", &branch, "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");

    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !stderr.contains("Directory"),
        "the directory does not exist, so no message may name one:\n{stderr}"
    );
    assert!(
        !stderr.contains("--random-directory"),
        "a new directory name cannot solve a branch collision:\n{stderr}"
    );
    assert!(
        !temp.path().join("repo-worktrees").exists(),
        "the run failed, so it must leave no worktrees directory"
    );
}

#[test]
fn a_branch_that_exists_stops_a_random_directory_run_at_once() {
    let branch = unique_branch("taken");
    let (_temp, repo) = repo_with_branch(&branch);

    // `--random-directory` keeps the branch fixed and asks for a new directory
    // name on each attempt. A branch collision cannot be solved that way, so the
    // run must stop at the first refusal rather than spend every attempt.
    let output = nwt_command(&repo)
        .args(["-b", &branch, "--random-directory", "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");

    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(WORKTREE_FAILED),
        "the run must fail as a worktree failure:\n{stderr}"
    );
    assert!(
        stderr.contains(&format!("Branch '{branch}' already exists.")),
        "the message must name the branch:\n{stderr}"
    );
    assert!(
        !stderr.contains("after 10 attempts"),
        "no attempt after the first can succeed, so none may be spent:\n{stderr}"
    );

    // How many attempts the run spent. `--quiet` silences nwt, so every line of
    // standard error comes from git, and git writes one `fatal:` for each
    // command that fails. The count is thus the number of attempts, and it was
    // ten before this fix.
    //
    // The count reads `fatal:` and not the sentence after it. That prefix is
    // how git marks an error in every message it writes, so it survives the
    // rewording that defeated the check this test exists for.
    let quiet = nwt_command(&repo)
        .args([
            "-b",
            &branch,
            "--random-directory",
            "--no-bootstrap-hooks",
            "-q",
        ])
        .output()
        .expect("failed to run nwt");

    let quiet_stderr = String::from_utf8_lossy(&quiet.stderr);
    assert_eq!(
        quiet_stderr.matches("fatal:").count(),
        1,
        "git must be asked for the branch once, not once for each attempt:\n{quiet_stderr}"
    );
}

#[test]
fn a_ref_checked_out_elsewhere_is_still_named_as_a_ref() {
    // The branch check must not capture the other failures git reports. This ref
    // exists and is checked out in a worktree, so the answer is the ref, not the
    // branch.
    let branch = unique_branch("busy");
    let (_temp, repo) = repo_with_branch(&branch);

    let first = nwt_command(&repo)
        .args(["-c", &branch, "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");
    assert!(
        first.status.success(),
        "the first checkout must succeed:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );

    let output = nwt_command(&repo)
        .args(["-c", &branch, "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");

    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(WORKTREE_FAILED),
        "a ref in use is a worktree failure:\n{stderr}"
    );
    assert!(
        stderr.contains(&format!(
            "The ref '{branch}' is already checked out in another worktree."
        )),
        "the message must name the ref:\n{stderr}"
    );
}

#[test]
fn a_branch_that_does_not_exist_still_gets_its_worktree() {
    // The guard on the fix: asking git about the branch must not refuse a run
    // that has no branch collision at all.
    let branch = unique_branch("fresh");
    let (_temp, repo) = init_repo();

    let output = nwt_command(&repo)
        .args(["-b", &branch, "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "a branch that does not exist must be created:\n{stderr}"
    );

    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    assert!(
        std::path::Path::new(&path).is_dir(),
        "nwt must print the path of the worktree it made, got {path:?}"
    );
}

/// A repository in which each checkout fails, because a required filter fails.
fn repo_whose_checkout_fails() -> (tempfile::TempDir, std::path::PathBuf) {
    repo_with_smudge_filter("broken", "false")
}

/// The names of all local branches of `repo`.
fn local_branches(repo: &Path) -> Vec<String> {
    git_stdout(
        repo,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

/// Demand that `output` is a run whose checkout failed after git made `branch`.
///
/// `nwt` gives the reason of git, says that the run made the branch, and does
/// not say that the branch was there before.
fn assert_the_run_made_the_branch(repo: &Path, branch: &str, output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(WORKTREE_FAILED),
        "a failed checkout is a worktree failure:\n{stderr}"
    );
    assert!(output.stdout.is_empty(), "a failed run prints no path");
    assert!(
        !stderr.contains(&format!("Branch '{branch}' already exists.")),
        "the branch was not there before the run:\n{stderr}"
    );
    assert!(
        !stderr.contains("Use --checkout"),
        "--checkout does not repair a failed checkout:\n{stderr}"
    );
    assert!(
        stderr
            .lines()
            .any(|line| line.starts_with("Failed to create worktree:")),
        "the message must give the reason of git:\n{stderr}"
    );
    let expected = made_branch_stays_line(branch);
    assert!(
        stderr.lines().any(|line| line == expected),
        "stderr must hold the line {expected:?}:\n{stderr}"
    );
    let branch_ref = format!("refs/heads/{branch}");
    assert!(
        run_git(repo, &["show-ref", "--verify", "--quiet", &branch_ref]),
        "the branch {branch} that the run made stays"
    );
}

#[test]
fn a_branch_that_a_failed_checkout_leaves_is_not_a_branch_that_exists() {
    let branch = unique_branch("broken-checkout");
    let (_temp, repo) = repo_whose_checkout_fails();

    let output = nwt_command(&repo)
        .args(["-b", &branch, "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");

    assert_the_run_made_the_branch(&repo, &branch, &output);
}

#[test]
fn a_random_branch_that_a_failed_checkout_leaves_is_named() {
    let (_temp, repo) = repo_whose_checkout_fails();
    let before = local_branches(&repo);

    let output = nwt_command(&repo)
        .arg("--no-bootstrap-hooks")
        .output()
        .expect("failed to run nwt");

    let made: Vec<String> = local_branches(&repo)
        .into_iter()
        .filter(|branch| !before.contains(branch))
        .collect();
    let [branch] = made.as_slice() else {
        panic!(
            "the run must make one branch, but it made {made:?}:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    assert_the_run_made_the_branch(&repo, branch, &output);
}

#[test]
fn a_failed_checkout_of_a_branch_that_was_there_made_no_branch() {
    // The guard on the line: a `-c` run does not make a branch that blocks the
    // same command, so it says nothing about one.
    let branch = unique_branch("was-there");
    let (_temp, repo) = repo_whose_checkout_fails();
    assert!(run_git(&repo, &["branch", &branch]), "git branch failed");

    let output = nwt_command(&repo)
        .args(["-c", &branch, "--no-bootstrap-hooks"])
        .output()
        .expect("failed to run nwt");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(WORKTREE_FAILED), "{stderr}");
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with(MADE_BRANCH_PREFIX)),
        "the run made no branch:\n{stderr}"
    );
}

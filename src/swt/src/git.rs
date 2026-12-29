//! git — the single entrance for running git from `swt`, and the guard on the
//! names that reach it.
//!
//! Every git command goes through here as an argv array handed straight to the
//! process, with no shell in between. That is deliberate and load-bearing:
//! branch names and worktree paths are built from caller-supplied argv, so a
//! shell in the middle turns `swt create 'a; rm -rf ~'` into arbitrary code
//! execution, and even a benign space silently word-splits into the wrong branch
//! and the wrong path. There is intentionally no string-command variant here —
//! adding a new git call means adding an argv array, which cannot be injected
//! into.
//!
//! Argv arrays close the injection hole but not the *nonsense* hole, which is
//! what [`validate_worktree_name`] is for.
//!
//! Two newtypes carry names across this boundary. A [`WorktreeName`] passed
//! [`validate_worktree_name`]. A [`BranchName`] came from git through
//! [`local_branch`], which reads the ref of a HEAD for [`head_branch`] and the
//! branch of each registered worktree for `list`. No other module can make
//! either one.

use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Read};
use std::path::Path;
use std::process::{self, Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::green_check::Outcome;

/// The program every call in this module runs. Named once so it is impossible
/// for a new call site to reach a different binary, and so the "could not run
/// git" message names the same thing that was looked for.
const GIT: &str = "git";

/// Status [`git_must`] exits with when the command it was told cannot fail did.
/// The conventional "the command failed" status, distinct from the `2` `swt`
/// exits with for a command line usage error.
const GIT_MUST_EXIT_STATUS: i32 = 1;

/// The subcommand [`worktree_dirt`] asks for a worktree's uncommitted state.
const STATUS_SUBCOMMAND: &str = "status";

/// Machine-readable status output, stable across git versions by contract —
/// which is what makes "empty means clean" a fact rather than a hope.
const PORCELAIN_FLAG: &str = "--porcelain";

/// Excludes untracked files from the listing. Only ever added, never negated:
/// untracked files are in the porcelain listing unless this says otherwise.
const NO_UNTRACKED_FLAG: &str = "--untracked-files=no";

/// The query that [`head_branch`] runs. It asks for the full ref that HEAD
/// points at. `--quiet` makes git exit 1 with no output for a detached HEAD.
///
/// It uses neither `--short` nor `rev-parse --abbrev-ref`. When a tag has the
/// same name as the branch, both of those print `heads/<branch>`.
const HEAD_REF_ARGS: [&str; 3] = ["symbolic-ref", "--quiet", "HEAD"];

/// The namespace of the local branches. [`head_branch`] removes it from the
/// full ref, so the name it returns is the branch as a person spells it.
const LOCAL_BRANCH_NAMESPACE: &str = "refs/heads/";

/// A git command that failed somewhere the caller cannot treat failure as an
/// answer, carrying git's combined output as the explanation.
///
/// Most of this module reports failure as an ordinary [`Outcome`] — "that git
/// command said no" is usually a fact to print and fold together with another
/// one. [`worktree_dirt`] is the exception: its successful answer is a *string*,
/// and the empty string already means "clean". A git that never ran would
/// otherwise be indistinguishable from a spotless worktree, and would wave a
/// merge straight past the guard that calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFailure(String);

impl GitFailure {
    /// Borrows git's combined output as it was captured.
    #[must_use]
    pub fn output(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for GitFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GitFailure {}

/// Runs git and captures its combined output.
///
/// Public only so the process-group guard in the test suite can exercise this
/// exact call rather than a hand-rolled imitation of it; production callers want
/// [`git`], [`git_must`] or [`remove_worktree`], which fix `shielded` to the
/// value their situation calls for.
///
/// `args` are handed to the process one argv entry per element, never through a
/// shell. `cwd` is the directory to run git in; `None` means the current
/// working directory. `shielded` decides whether git is put in a process group
/// of its own, out of reach of a signal aimed at `swt`'s — see
/// [`remove_worktree`] for why that is the right call for teardown and the wrong
/// one for everything else.
///
/// Returns git's success flag and its stdout followed by its stderr. A git that
/// could not be spawned at all is a failure carrying the reason, not a panic:
/// every caller here already has to handle a git that said no.
pub fn run_git<I, S>(args: I, cwd: Option<&Path>, shielded: bool) -> Outcome
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = git_command(args, cwd);

    // The shield. `process_group(0)` is `setpgid(0, 0)` performed in the child
    // between fork and exec, so git becomes the leader of a new process group
    // and a signal aimed at swt's group never reaches it. This one line is the
    // whole of the guarantee described on `remove_worktree`, which is why the
    // suite asserts on the process group git actually ran in rather than on the
    // fact that this call is written here.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        if shielded {
            command.process_group(0);
        }
    }
    // Process groups are a POSIX notion. Everything else in swt already assumes
    // a POSIX `sh`, so elsewhere the shield is an explicit no-op rather than a
    // half-ported imitation of one that would claim a protection it cannot give.
    #[cfg(not(unix))]
    {
        let _ = shielded;
    }

    match command.output() {
        // stdout first, then stderr — the order a terminal would have shown them
        // in for the overwhelmingly common case of a command that only writes to
        // one of them. Lossy decoding keeps a non-UTF-8 byte in a filename from
        // turning git's explanation into no explanation at all.
        Ok(output) => Outcome::new(
            output.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        ),
        Err(err) => could_not_run(&err),
    }
}

/// The git command for `args`, to run in `cwd`. `None` means the current
/// working directory.
fn git_command<I, S>(args: I, cwd: Option<&Path>) -> Command
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = childenv::command(GIT);
    command.args(args);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    command
}

/// The outcome of a git that did not run.
///
/// It is a failure, as for a git that said no, because every caller already
/// handles that. The reason goes in `out` so [`git_must`] prints something
/// rather than exiting in silence.
fn could_not_run(err: &io::Error) -> Outcome {
    Outcome::failed(format!("could not run {GIT}: {err}\n"))
}

/// The git child that a signal can stop, while it runs. See [`stoppable_git`].
static STOPPABLE_GIT: Mutex<Option<Child>> = Mutex::new(None);

/// Borrows the registry of the stoppable git, ignoring poisoning. Each change of
/// the registry is one store, so a panic leaves no half of a change.
fn stoppable_child() -> MutexGuard<'static, Option<Child>> {
    STOPPABLE_GIT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs a git command as [`git`] does, and registers the child, so that
/// [`with_git_stopped`] can stop it. `swt` runs one such command at a time.
///
/// The output holds stdout and stderr in the order of the writes.
pub(crate) fn stoppable_git<I, S>(args: I, cwd: Option<&Path>) -> Outcome
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    stoppable_output(git_command(args, cwd)).unwrap_or_else(|err| could_not_run(&err))
}

/// Runs `command` as the registered child, and captures its output.
///
/// It starts no thread, because `swt` also runs where each start of a thread
/// fails. Thus stdout and stderr share one pipe. The registry is not borrowed
/// during the read, so that a stop can reach the child.
///
/// The borrow starts before the spawn and ends after the registration. A stop
/// thus finds each child that runs, and no child starts during a stop.
fn stoppable_output(mut command: Command) -> io::Result<Outcome> {
    let (mut reader, writer) = io::pipe()?;
    command
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let mut running = stoppable_child();
    let child = command.spawn()?;
    // The command holds the write ends of the pipe. The read does not end while
    // they are open.
    drop(command);
    *running = Some(child);
    drop(running);

    let mut output = Vec::new();
    let read = reader.read_to_end(&mut output);

    // The child is reaped under the borrow, also when the read failed.
    let mut running = stoppable_child();
    let status = running.as_mut().map(Child::wait);
    *running = None;
    drop(running);

    read?;
    let status = status.ok_or_else(|| io::Error::other("the registry lost the git child"))??;
    Ok(Outcome::new(
        status.success(),
        String::from_utf8_lossy(&output).into_owned(),
    ))
}

/// Stops the registered git child, if there is one, and then runs `f`.
///
/// The child gets a SIGTERM, and this function waits until it ended. There is no
/// time limit and no SIGKILL. A SIGKILL at the wrong moment leaves a worktree
/// entry with an empty `commondir`, and each later git command that reads the
/// entries then fails.
///
/// The signal goes to the child only, and not to a process group. A process
/// group of its own puts the add in the background of the terminal. A checkout
/// filter that asks for a password on `/dev/tty` then gets SIGTTIN and hangs.
///
/// The borrow of the registry stays until `f` returned, for two reasons:
///
/// - The caller of [`stoppable_git`] gets its answer only through this borrow.
///   It thus cannot report the stopped git and exit before `f` ends the process.
/// - The child is reaped only under this borrow, so its PID still belongs to it
///   when the signal goes out.
#[cfg(unix)]
pub(crate) fn with_git_stopped<T>(f: impl FnOnce() -> T) -> T {
    use rustix::process::{kill_process, Pid, Signal};

    let mut running = stoppable_child();
    if let Some(child) = running.as_mut() {
        // Best effort: a child that already ended needs no signal.
        let _ = kill_process(Pid::from_child(child), Signal::TERM);
        let _ = child.wait();
    }
    let result = f();
    drop(running);
    result
}

/// Runs a git command, capturing its combined output.
///
/// Arguments are passed to git directly rather than through a shell, so spaces,
/// `;`, `$(…)` and every other metacharacter in `args` are always literal
/// argument text.
///
/// Interruptible: a Ctrl-C reaches this git the same way it reaches `swt`, which
/// is what you want for work the user is waiting on and can abandon.
///
/// `args` are the arguments to git, one element per argv entry, and `cwd` the
/// directory to run it in — `None` meaning the current working directory.
/// Returns git's success flag and its combined stdout/stderr.
pub fn git<I, S>(args: I, cwd: Option<&Path>) -> Outcome
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run_git(args, cwd, false)
}

/// Runs a git command that has no sensible failure handling, aborting the
/// process with git's own output when it fails.
///
/// `args` are the arguments to git, one element per argv entry, and `cwd` the
/// directory to run it in — `None` meaning the current working directory.
/// Returns git's trimmed combined output; on failure it writes that output to
/// stderr and exits with status 1 rather than returning.
pub fn git_must<I, S>(args: I, cwd: Option<&Path>) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let outcome = git(args, cwd);
    if !outcome.ok {
        eprint!("{}", outcome.out);
        process::exit(GIT_MUST_EXIT_STATUS);
    }
    outcome.out.trim().to_string()
}

/// Tears down a worktree and the branch checked out in it, forcing both.
///
/// Teardown is best-effort by nature — git refuses to remove a working tree
/// whose `.git` link has gone missing, and refuses to delete a branch a
/// registered worktree still claims — so the outcome is *reported* rather than
/// assumed. Both commands are attempted even when the first fails, and both
/// outputs come back: a caller shown only the first complaint would not know
/// whether the branch is still lying around too, which is the difference between
/// a usable recovery instruction and a wrong one.
///
/// Best-effort is not the same as abandonable, though, so unlike every other git
/// call in `swt` these two run in a process group of their own. Teardown is most
/// often what a Ctrl-C *asked for*, and a terminal sends Ctrl-C to the whole
/// foreground process group — so an impatient second one would kill the very
/// command carrying out the first. Cut between these two calls, that leaves the
/// worst possible state: a worktree that survived and a branch that cannot be
/// deleted while it does. Out of the group, teardown finishes on its own terms,
/// and finishes even if `swt` itself is killed once it has started.
///
/// `root` is the repository worktree to run git from — never the one being
/// removed — `path` the worktree directory to delete, and `branch` the branch
/// checked out in it. Returns ok only when both commands succeeded; `out` is
/// their combined output.
pub fn remove_worktree(root: &Path, path: &Path, branch: &str) -> Outcome {
    // Both run before either verdict is consulted. Short-circuiting on the
    // first failure is the bug this shape exists to prevent: the branch delete
    // is what a failed removal makes *more* likely to be needed, not less.
    let removed = run_git(
        [
            OsStr::new("worktree"),
            OsStr::new("remove"),
            OsStr::new("--force"),
            path.as_os_str(),
        ],
        Some(root),
        true,
    );
    let deleted = run_git(
        [OsStr::new("branch"), OsStr::new("-D"), OsStr::new(branch)],
        Some(root),
        true,
    );
    Outcome::new(removed.ok && deleted.ok, removed.out + &deleted.out)
}

/// Reports a worktree's uncommitted state as git's own porcelain listing.
///
/// `cwd` is the worktree root to inspect. `include_untracked` decides whether
/// untracked files count as dirt, and the two answers are both load-bearing:
/// `swt merge` excludes them in the parent, because the documented `.swt-check`
/// escape hatch is by definition an untracked file at the parent root, and
/// includes them in the subagent worktree, because `git worktree remove` deletes
/// the whole directory and everything untracked in it.
///
/// Returns the trimmed porcelain listing; an empty string means clean.
///
/// # Errors
///
/// Returns a [`GitFailure`] carrying git's combined output when git itself
/// fails. A git that never answered is emphatically not a clean worktree.
pub fn worktree_dirt(cwd: &Path, include_untracked: bool) -> Result<String, GitFailure> {
    let mut args = vec![STATUS_SUBCOMMAND, PORCELAIN_FLAG];
    // Untracked files are in the listing by default, so the flag is only needed
    // to take them *out* — which is the case that has to be asked for.
    if !include_untracked {
        args.push(NO_UNTRACKED_FLAG);
    }
    let outcome = git(&args, Some(cwd));
    if outcome.ok {
        Ok(outcome.out.trim().to_string())
    } else {
        Err(GitFailure(outcome.out))
    }
}

/// The name of a local branch, as git reported it for a checked-out HEAD,
/// without the `refs/heads/` namespace.
///
/// The private field has the same job as the one in [`WorktreeName`]. Only
/// this module makes one, and only from an answer of git. A `BranchName` in a
/// signature is thus a name that git gave, never a string that a caller typed.
/// The name keeps every `/` it has, so `feat/foo` stays `feat/foo`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BranchName(String);

impl BranchName {
    /// Borrows the branch name as git spells it, for example `feat/foo`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BranchName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a worktree has checked out, as [`head_branch`] reads it.
///
/// Both outcomes are answers, not errors. A caller that needs a branch must
/// handle the second outcome explicitly, because a detached HEAD has no branch
/// to name anything after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadBranch {
    /// HEAD points at this local branch.
    Branch(BranchName),
    /// HEAD points at no local branch. Usually HEAD is detached and holds a
    /// commit. A HEAD that points at a ref outside `refs/heads/` also gives
    /// this outcome, because it has no local branch either.
    Detached,
}

/// Reads the branch that a worktree has checked out.
///
/// `cwd` is a directory in the worktree to ask about. `None` means the current
/// working directory. `swt create` reads the parent branch with this function
/// and puts it into the branch of the child.
///
/// It reads the full ref with `git symbolic-ref --quiet HEAD` and removes
/// `refs/heads/`. It does not read the short name. When a tag has the same
/// name as the branch, git spells the short name `heads/<branch>`. A child
/// would then name a parent branch that does not exist.
///
/// Returns [`HeadBranch::Branch`] for a local branch. Returns
/// [`HeadBranch::Detached`] when HEAD is detached, or when HEAD points at a ref
/// outside `refs/heads/`.
///
/// # Errors
///
/// Returns a [`GitFailure`] that carries the output of git when git fails for
/// a different reason, for example outside a repository. A detached HEAD is
/// not an error. Under `--quiet`, git exits 1 and writes nothing for it.
pub fn head_branch(cwd: Option<&Path>) -> Result<HeadBranch, GitFailure> {
    head_branch_from(git(HEAD_REF_ARGS, cwd))
}

/// Turns the outcome of the HEAD query into the answer of [`head_branch`].
///
/// The pure half of [`head_branch`]. It takes the outcome as an argument, so
/// the unit tests pin each outcome without a repository. The unit tests of the
/// naming step in `create` also make their `BranchName` values here.
///
/// `read` is the outcome of [`HEAD_REF_ARGS`]. The ref is its first line,
/// because [`run_git`] puts stdout before stderr. A warning on stderr thus
/// cannot become part of the branch name.
pub(crate) fn head_branch_from(read: Outcome) -> Result<HeadBranch, GitFailure> {
    if !read.ok {
        // Under `--quiet`, git reports a detached HEAD only through its exit
        // status. Any output explains a different failure, and the user must
        // see it.
        return if read.out.trim().is_empty() {
            Ok(HeadBranch::Detached)
        } else {
            Err(GitFailure(read.out))
        };
    }
    let full_ref = read.out.lines().next().unwrap_or_default();
    Ok(local_branch(full_ref).map_or(HeadBranch::Detached, HeadBranch::Branch))
}

/// Reads a local branch out of a full ref that git gave, for example
/// `refs/heads/feat/foo`.
///
/// The one constructor of [`BranchName`]. [`head_branch_from`] reads the ref of
/// HEAD here, and `list` reads the `branch` field of each registered worktree
/// here. Both refs come from git, so the rule of [`BranchName`] holds. No
/// second copy of the namespace rule exists.
///
/// Removes `refs/heads/` and keeps every `/` after it. Returns `None` for a ref
/// outside `refs/heads/`, and for `refs/heads/` with no name after it, because
/// neither names a local branch.
pub(crate) fn local_branch(full_ref: &str) -> Option<BranchName> {
    full_ref
        .strip_prefix(LOCAL_BRANCH_NAMESPACE)
        .filter(|branch| !branch.is_empty())
        .map(|branch| BranchName(branch.to_string()))
}

/// Human-readable statement of what a worktree name may contain.
///
/// Kept as one string so the rule a name was judged against and the rule quoted
/// back to the user can never drift apart.
pub const WORKTREE_NAME_RULE: &str =
    "allowed: letters, digits, '.', '_' and '-'; must not start with '-' or '.', and must not contain '..'";

/// The characters that a worktree name must not start with.
///
/// The name opens the last component of the branch
/// `swt/<parent branch>/<name>-<token>`, and git refuses a ref component that
/// starts with `.` (`git help check-ref-format`, rule 1). The limit on a
/// leading `.` also refuses `.` and `..`. The name opens the directory name
/// `<name>-<token>.swt` only when the parent worktree has no name, as for `/`.
/// A command that gets a relative path that starts with `-` reads it as
/// options: `ls -b-abc123.swt` fails.
const FORBIDDEN_FIRST_CHARS: [char; 2] = ['-', '.'];

/// A sequence that git refuses anywhere in a ref (`git help check-ref-format`,
/// rule 3). The allowed characters let git refuse a branch for this reason and
/// for a leading `.` only: they exclude every other character that git
/// refuses, and the token comes after the name, so the component cannot end
/// with `.` or `.lock`.
const FORBIDDEN_SEQUENCE: &str = "..";

/// The character set a worktree name may be built from — the Rust spelling of
/// the original `/^[A-Za-z0-9._-]+$/`.
///
/// Deliberately a `char` predicate rather than a regular expression: the rule is
/// a one-line membership test, and expressing it directly keeps a regex engine
/// out of the dependency tree for no loss of clarity. Iterating `chars()` also
/// means a multi-byte character is judged as the single character it is instead
/// of as the bytes it happens to encode to.
fn is_worktree_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// A worktree base name that has passed [`validate_worktree_name`] and is
/// therefore safe to splice into a branch name and a filesystem path.
///
/// The private field is the Rust equivalent of the TypeScript original's unique
/// symbol brand, and it does the same job: nothing outside this module can
/// produce one, so a `WorktreeName` in a signature is proof the check ran rather
/// than a request that it should have.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorktreeName(String);

impl WorktreeName {
    /// Borrows the validated name as it was originally spelled.
    ///
    /// Validation neither rewrites nor normalizes: the string that comes back is
    /// byte for byte the one the caller supplied, which is what lets the same
    /// value name both the branch and the directory.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorktreeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Checks that a caller-supplied worktree base name is safe to turn into a
/// branch name and a worktree path.
///
/// Passing git argv arrays already removes the injection risk, but an unchecked
/// name still yields nonsense: `../..` escapes the worktree parent directory,
/// `/` silently nests the branch, a leading `.` or a `..` anywhere gives a
/// branch that git refuses, and a leading `-` can give a directory name that
/// reads as options.
///
/// `name` is the raw string as supplied on the command line. Returns the
/// validated name, or `None` if it violates [`WORKTREE_NAME_RULE`] — callers are
/// expected to quote the rule back to the user on `None` rather than invent
/// their own wording.
#[must_use]
pub fn validate_worktree_name(name: &str) -> Option<WorktreeName> {
    // `all` is vacuously true for an empty name, so the emptiness check is what
    // stands in for the `+` in the original pattern.
    if name.is_empty() || !name.chars().all(is_worktree_name_char) {
        return None;
    }
    if name.starts_with(FORBIDDEN_FIRST_CHARS) || name.contains(FORBIDDEN_SEQUENCE) {
        return None;
    }
    Some(WorktreeName(name.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{
        head_branch_from, validate_worktree_name, BranchName, GitFailure, HeadBranch, WorktreeName,
    };
    use crate::green_check::Outcome;
    #[cfg(unix)]
    use {
        super::{stoppable_child, stoppable_output, with_git_stopped},
        crate::teardown::serialize_at_risk,
        std::sync::atomic::{AtomicBool, Ordering},
        std::sync::mpsc,
        std::thread,
        std::time::{Duration, Instant},
        tempfile::TempDir,
    };

    /// How long a stop stays quiet. A thread that the stop does not hold back
    /// does its work in this time. A slow machine can only hide such a thread,
    /// and it cannot fail a correct one.
    #[cfg(unix)]
    const QUIET_DURING_A_STOP: Duration = Duration::from_millis(500);

    /// How long a test waits between two looks at the registry.
    #[cfg(unix)]
    const REGISTRY_POLL: Duration = Duration::from_millis(10);

    /// The answer that the tests expect for a checked-out branch `raw`.
    fn branch(raw: &str) -> HeadBranch {
        HeadBranch::Branch(BranchName(raw.to_string()))
    }

    // The reason to read the full ref: only `refs/heads/` comes off, so a
    // branch keeps every `/` that it has.
    #[test]
    fn a_ref_under_refs_heads_is_that_branch_with_its_slashes() {
        for (full_ref, expected) in [
            ("refs/heads/issue-42\n", "issue-42"),
            ("refs/heads/feat/foo\n", "feat/foo"),
        ] {
            assert_eq!(
                head_branch_from(Outcome::succeeded(full_ref)),
                Ok(branch(expected)),
                "{full_ref:?}"
            );
        }
    }

    // `run_git` puts stdout before stderr, so the ref is the first line. A
    // warning after it must not become part of the branch name.
    #[test]
    fn output_after_the_first_line_is_not_part_of_the_branch() {
        assert_eq!(
            head_branch_from(Outcome::succeeded("refs/heads/main\nwarning: noise\n")),
            Ok(branch("main"))
        );
    }

    // Under `--quiet`, git exits 1 and writes nothing for a detached HEAD.
    #[test]
    fn a_failure_with_no_output_is_a_detached_head() {
        assert_eq!(
            head_branch_from(Outcome::failed("")),
            Ok(HeadBranch::Detached)
        );
    }

    // Every other failure writes an explanation, and the user must see it. A
    // detached answer here would hide that explanation.
    #[test]
    fn a_failure_with_output_is_a_git_failure_that_carries_it() {
        let complaint = "fatal: not a git repository (or any of the parent directories): .git\n";
        assert_eq!(
            head_branch_from(Outcome::failed(complaint)),
            Err(GitFailure(complaint.to_string()))
        );
    }

    // HEAD can point at a ref outside `refs/heads/`. That is not a local
    // branch, so it gets the same answer as a detached HEAD. An empty name
    // gets that answer too, because it cannot name a branch.
    #[test]
    fn a_ref_outside_refs_heads_is_no_branch() {
        for full_ref in [
            "refs/remotes/origin/main\n",
            "refs/tags/v1\n",
            "refs/heads/\n",
            "",
        ] {
            assert_eq!(
                head_branch_from(Outcome::succeeded(full_ref)),
                Ok(HeadBranch::Detached),
                "{full_ref:?}"
            );
        }
    }

    #[test]
    fn a_branch_name_reads_back_as_git_spells_it() {
        let Ok(HeadBranch::Branch(name)) =
            head_branch_from(Outcome::succeeded("refs/heads/feat/foo\n"))
        else {
            panic!("a ref under refs/heads/ must read back as a branch");
        };
        assert_eq!(name.as_str(), "feat/foo");
        assert_eq!(name.to_string(), "feat/foo", "Display must match as_str");
    }

    /// Names that survive validation, paired with why each shape has to keep
    /// working: between them they cover every character class the rule allows.
    const ACCEPTED: &[(&str, &str)] = &[
        ("fix-parser", "a plain hyphenated name is the common case"),
        ("fix_parser", "underscores are allowed"),
        ("issue42", "digits are allowed"),
        ("v1.2.3", "dots inside the name are allowed"),
        ("A-Z_a-z.0-9", "every allowed class at once"),
        ("x", "a single character is enough"),
    ];

    /// Names that must be refused, paired with the damage accepting them would
    /// do. The reason is the test's real subject: each of these is rejected for
    /// a *specific* failure it would otherwise cause.
    const REJECTED: &[(&str, &str)] = &[
        ("fix parser", "a space splits the branch name from the path"),
        ("a;rm -rf /", "a semicolon is a command separator"),
        ("$(touch pwned)", "command substitution"),
        ("feat/foo", "a slash silently nests the branch and the path"),
        ("a\\b", "a backslash is a path separator on Windows"),
        (
            "..",
            "check-ref-format rules 1 and 3: a leading '.', and a '..'",
        ),
        (
            ".",
            "check-ref-format rule 1: a ref component must not start with '.'",
        ),
        (
            ".hidden",
            "check-ref-format rule 1: a ref component must not start with '.'",
        ),
        (
            "v1..2",
            "check-ref-format rule 3: a ref must not contain '..'",
        ),
        (
            "a..",
            "check-ref-format rule 3: a ref must not contain '..'",
        ),
        (
            "...x",
            "check-ref-format rules 1 and 3: a leading '.', and a '..'",
        ),
        ("../evil", "path traversal"),
        (
            "-b",
            "a leading dash can give a directory name that reads as options",
        ),
        (
            "-rf",
            "a leading dash can give a directory name that reads as options",
        ),
        ("", "an empty name yields an empty path component"),
        ("with\nnewline", "a newline breaks ref parsing"),
        ("'quoted'", "quotes are not part of a name"),
        ("\"quoted\"", "quotes are not part of a name"),
        ("日本語", "non-ASCII is outside the allowed set"),
        ("café", "one non-ASCII character is still non-ASCII"),
        ("🎉", "a multi-byte emoji is outside the allowed set"),
    ];

    #[test]
    fn accepts_names_built_from_the_allowed_characters() {
        for (name, why) in ACCEPTED {
            assert!(
                validate_worktree_name(name).is_some(),
                "{name:?} should be accepted: {why}"
            );
        }
    }

    #[test]
    fn rejects_names_that_would_name_the_wrong_thing() {
        for (name, why) in REJECTED {
            assert_eq!(
                validate_worktree_name(name),
                None,
                "{name:?} should be rejected: {why}"
            );
        }
    }

    #[test]
    fn an_accepted_name_round_trips_unchanged() {
        for (name, _) in ACCEPTED {
            let validated: WorktreeName =
                validate_worktree_name(name).expect("accepted name should validate");
            assert_eq!(
                validated.as_str(),
                *name,
                "validation must not rewrite the name it accepts"
            );
            assert_eq!(validated.to_string(), *name, "Display must match as_str");
        }
    }

    // A signal can arrive after `swt` takes the worktree lock and before the add
    // starts. The stop then finds no child. An add that starts at that point has
    // no lock any more, because the stop releases it.
    #[cfg(unix)]
    #[test]
    fn no_stoppable_git_starts_during_a_stop() {
        let _serial = serialize_at_risk();
        let dir = TempDir::new().expect("temp dir");
        let marker = dir.path().join("started");
        let mut command = childenv::fixture_command("sh");
        command.args(["-c", ": > \"$1\"", "sh"]).arg(&marker);
        let (about_to_start, starting) = mpsc::channel();

        let started_during_the_stop = thread::scope(|scope| {
            with_git_stopped(|| {
                scope.spawn(move || {
                    about_to_start.send(()).expect("the test waits");
                    stoppable_output(command).expect("sh runs");
                });
                starting
                    .recv_timeout(testwait::EVENT_BOUND)
                    .expect("the thread starts");
                thread::sleep(QUIET_DURING_A_STOP);
                marker.exists()
            })
        });

        assert!(!started_during_the_stop, "a git started during a stop");
        assert!(marker.exists(), "the git must start after the stop");
    }

    // The thread that waits for a stopped git must not report it before the
    // stop is over. Else it prints the error of that git and exits 1, before the
    // signal thread exits with 128 + the signal.
    #[cfg(unix)]
    #[test]
    fn a_stopped_git_gives_no_answer_until_the_stop_is_over() {
        let _serial = serialize_at_risk();
        let mut command = childenv::fixture_command("sh");
        command.args([
            "-c",
            &format!("exec sleep {}", testwait::PARTNER_LIFE.as_secs()),
        ]);
        let answered = AtomicBool::new(false);

        let (answered_during_the_stop, outcome) = thread::scope(|scope| {
            let answered = &answered;
            let git = scope.spawn(move || {
                let outcome = stoppable_output(command).expect("sh runs");
                answered.store(true, Ordering::SeqCst);
                outcome
            });
            let deadline = Instant::now() + testwait::EVENT_BOUND;
            while stoppable_child().is_none() {
                assert!(Instant::now() < deadline, "no child was registered");
                thread::sleep(REGISTRY_POLL);
            }
            let during = with_git_stopped(|| {
                thread::sleep(QUIET_DURING_A_STOP);
                answered.load(Ordering::SeqCst)
            });
            (during, git.join().expect("the thread of the git ends"))
        });

        assert!(
            !answered_during_the_stop,
            "the stopped git gave its answer during the stop"
        );
        assert!(!outcome.ok, "a stopped git is a failure");
    }
}

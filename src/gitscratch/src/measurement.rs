//! The one sequence that measures a replay of HEAD against a branch.
//!
//! `grind`, `grime` and `gsw` ask the same questions in the same order: is this
//! a repository, does HEAD hold a commit, which branch did the user mean, does
//! that branch resolve, and how many files are uncommitted. Only then does one
//! of them build a scratch worktree and replay. Each tool had its own copy of
//! that sequence, and the words around the calls were different already.
//!
//! [`Measurement`] owns the sequence, and [`Operation`] owns the words that
//! belong to one operation. A tool keeps its arguments and its output.
//!
//! The sequence has two steps, because `gsw` does work between them. It shows
//! the name of the branch before a replay starts, and it runs two replays from
//! one prepared value. [`Measurement::prepare`] asks each cheap question, and it
//! builds no scratch worktree. [`Measurement::replay`] builds one, replays in
//! it, and removes it. So the order is a property of the types: a caller has no
//! replay before it has a prepared value, and the prepared value holds the
//! answers already.

use std::path::Path;

use anyhow::{Context, Result};

use crate::diffs::HaltDiffs;
use crate::metrics::Uncommitted;
use crate::progress::ReplayObserver;
use crate::repo::Repo;
use crate::scratch::{Capture, Conflicts, Scratch};

/// An operation that a [`Measurement`] replays, and the words that belong to it.
///
/// Each tool reads these words here, so two tools cannot word one operation in
/// two ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation<'a> {
    /// `git rebase <branch>`: the commits of `<branch>..HEAD`, onto the branch.
    Rebase,
    /// `git rebase --onto <new base> <branch>`: the commits of `<branch>..HEAD`,
    /// onto the new base that this variant names.
    RebaseOnto(&'a str),
    /// `git merge <branch>`: the branch, into HEAD.
    Merge,
}

impl Operation<'_> {
    /// The one word for the operation: `rebase` or `merge`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Rebase | Self::RebaseOnto(_) => "rebase",
            Self::Merge => "merge",
        }
    }

    /// What a replay of this operation against `branch` does, as the phrase that
    /// [`UnwordedReport::describing`](crate::UnwordedReport::describing) takes.
    #[must_use]
    pub fn action(self, branch: &str) -> String {
        match self {
            Self::Rebase => format!("replaying HEAD onto {branch}"),
            Self::RebaseOnto(new_base) => format!("replaying {branch}..HEAD onto {new_base}"),
            Self::Merge => format!("merging {branch} into HEAD"),
        }
    }

    /// Whether the words of a result name the count of stops.
    ///
    /// A rebase stops one time for each commit that conflicts, so its count is a
    /// measurement. A merge stops one time or not at all, so its count is a
    /// constant. A reader who sees that constant compares it with the count of a
    /// rebase, and the comparison has no meaning.
    ///
    /// Only the words leave the count out. [`Conflicts`](crate::Conflicts)
    /// records the stop of a merge, because a caller that adds replays together
    /// adds their stops.
    #[must_use]
    pub fn names_stops(self) -> bool {
        match self {
            Self::Rebase | Self::RebaseOnto(_) => true,
            Self::Merge => false,
        }
    }

    /// The refusal of a repository with no commit at HEAD.
    ///
    /// `git worktree add` refuses such a repository too, but its words are
    /// `fatal: invalid reference: HEAD` around a temporary path that is gone.
    /// Those words tell a person with an empty repository nothing.
    fn no_commit_at_head(self) -> &'static str {
        match self {
            Self::Rebase | Self::RebaseOnto(_) => {
                "a replay starts from HEAD, and there is no commit at HEAD to start from \
                 - an empty repository, or a branch nothing has been committed to yet"
            }
            Self::Merge => {
                "a merge starts from HEAD, and there is no commit at HEAD to merge into \
                 - an empty repository, or a branch nothing has been committed to yet"
            }
        }
    }
}

/// A repository that is ready for a replay of HEAD against one branch.
///
/// The value holds the answer to each question that comes before a replay. The
/// module documentation says why the sequence has two steps.
///
/// # A tool cannot write a second copy
///
/// Two questions belong to this sequence and to nothing else: which branch the
/// user meant, and how many files are uncommitted. The two methods of
/// [`Repo`] that answer them are crate-private. So a tool that builds the
/// sequence from the parts again does not compile, and this type is its one
/// way to the answers.
///
/// This block compiles:
///
/// ```no_run
/// let workdir = std::path::Path::new(".");
/// let repo = gitscratch::Repo::open(workdir).expect("a repository");
/// let measurement =
///     gitscratch::Measurement::prepare(workdir, gitscratch::Operation::Rebase, None)
///         .expect("a branch to measure against");
/// let branch = measurement.branch();
/// let uncommitted = measurement.uncommitted();
/// ```
///
/// Each of these two is the same setup with one line that asks the repository:
///
/// ```compile_fail
/// let workdir = std::path::Path::new(".");
/// let repo = gitscratch::Repo::open(workdir).expect("a repository");
/// let branch = repo.branch_or_default(None);
/// ```
///
/// ```compile_fail
/// let workdir = std::path::Path::new(".");
/// let repo = gitscratch::Repo::open(workdir).expect("a repository");
/// let uncommitted = repo.uncommitted_files();
/// ```
#[derive(Debug)]
pub struct Measurement {
    repo: Repo,
    branch: String,
    uncommitted: Uncommitted,
}

impl Measurement {
    /// Ask each question that comes before a replay, and build no scratch
    /// worktree.
    ///
    /// `workdir` is any directory in the repository. `named` is the branch that
    /// the user gave, and `None` picks the first of
    /// [`DEFAULT_BRANCHES`](crate::DEFAULT_BRANCHES) that the repository holds.
    /// `operation` is the replay that the caller runs first. It words the
    /// refusal of a repository with no commit at HEAD, because that refusal
    /// stands in the place of its answer.
    ///
    /// A scratch worktree costs a temporary directory, a `git worktree add`, and
    /// state in the repository of the user. So a revision that does not resolve
    /// is refused here, by its name. In a scratch worktree, the same mistake
    /// looks like a replay that failed.
    ///
    /// The count of uncommitted files is also read here, because a scratch
    /// worktree can stand inside the repository. A `TMPDIR` under the repository
    /// is sufficient for that, and `git status` then counts the scratch worktree
    /// as work of the user. A count that cannot be read is a count of zero. It
    /// costs the note and not the answer: `git status` cannot run in a bare
    /// repository, but a replay can.
    ///
    /// # Errors
    ///
    /// Returns an error if `workdir` is not in a git repository, if there is no
    /// commit at HEAD, if `named` is `None` and no default branch resolves, or
    /// if the branch does not name a commit. The questions come in that order.
    pub fn prepare(workdir: &Path, operation: Operation<'_>, named: Option<&str>) -> Result<Self> {
        let repo = Repo::open(workdir)?;
        repo.resolve("HEAD")
            .with_context(|| operation.no_commit_at_head())?;
        // The choice gives a named branch back with no check, so the next line
        // resolves it. One message then covers a branch that does not exist,
        // from the user or from the default.
        let branch = repo.branch_or_default(named)?;
        repo.resolve(&branch)?;
        let uncommitted = repo.uncommitted_files().unwrap_or_default();

        Ok(Self {
            repo,
            branch,
            uncommitted,
        })
    }

    /// The branch that each replay of this value measures against.
    #[must_use]
    pub fn branch(&self) -> &str {
        &self.branch
    }

    /// How many files were uncommitted when this value was prepared.
    ///
    /// A replay starts from HEAD, so no result includes these files.
    #[must_use]
    pub fn uncommitted(&self) -> Uncommitted {
        self.uncommitted
    }

    /// Replay `operation` in a scratch worktree of HEAD, and count its conflicts.
    ///
    /// The scratch worktree is gone when this method returns, also after an
    /// error. So a caller that replays two times never holds two of them.
    ///
    /// This entrance reports no progress, and it starts no git process for a
    /// report.
    ///
    /// # Errors
    ///
    /// Returns an error if the new base of [`Operation::RebaseOnto`] does not
    /// name a commit, if the scratch worktree cannot be made, or if the replay
    /// fails and leaves no conflict to measure. A new base that names no commit
    /// is refused before a scratch worktree exists.
    pub fn replay(&self, operation: Operation<'_>) -> Result<Conflicts> {
        self.replay_in(operation, Capture::Nothing, |repo| repo.scratch("HEAD"))
            .map(|(conflicts, _)| conflicts)
    }

    /// Replay `operation` as [`Measurement::replay`] does, report the progress
    /// to `observer`, and capture the halt diffs that `capture` asks for.
    ///
    /// With [`Capture::Nothing`], the [`HaltDiffs`] are empty, and
    /// [`Report::render_diffs`](crate::Report::render_diffs) gives no text for
    /// them. So a tool with a `--diff` flag has one path for a run with the flag
    /// and for a run without it. Neither argument changes the counts.
    ///
    /// The report of [`Phase::Replay`](crate::Phase::Replay) arrives when the
    /// scratch worktree exists and the operation has not started. The quit test
    /// of `gsw` holds a run at that point.
    ///
    /// # Errors
    ///
    /// Returns an error in each case [`Measurement::replay`] does, and in no
    /// other.
    pub fn replay_with_progress(
        &self,
        operation: Operation<'_>,
        capture: Capture,
        observer: impl ReplayObserver + 'static,
    ) -> Result<(Conflicts, HaltDiffs)> {
        self.replay_in(operation, capture, |repo| {
            repo.scratch_with_progress("HEAD", observer)
        })
    }

    /// The one replay behind the two entrances.
    ///
    /// The new base is the last revision of a run, and it resolves before
    /// `build` makes the scratch worktree, as the other two did in
    /// [`Measurement::prepare`].
    fn replay_in(
        &self,
        operation: Operation<'_>,
        capture: Capture,
        build: impl FnOnce(&Repo) -> Result<Scratch>,
    ) -> Result<(Conflicts, HaltDiffs)> {
        if let Operation::RebaseOnto(new_base) = operation {
            self.repo.resolve(new_base)?;
        }
        build(&self.repo)?.replay(operation, &self.branch, capture)
    }
}

#[cfg(test)]
mod tests {
    use super::Operation;

    /// `gsw` names each half of its line with this word.
    #[test]
    fn each_operation_has_one_word() {
        assert_eq!(Operation::Rebase.name(), "rebase");
        assert_eq!(Operation::RebaseOnto("main").name(), "rebase");
        assert_eq!(Operation::Merge.name(), "merge");
    }

    /// These are the sentences that `grind` and `grime` print, so a change here
    /// changes the output of a tool.
    #[test]
    fn each_operation_says_what_its_replay_does() {
        assert_eq!(Operation::Rebase.action("main"), "replaying HEAD onto main");
        assert_eq!(
            Operation::RebaseOnto("main").action("parent"),
            "replaying parent..HEAD onto main"
        );
        assert_eq!(Operation::Merge.action("main"), "merging main into HEAD");
    }

    #[test]
    fn only_a_merge_leaves_its_stops_out_of_the_words() {
        assert!(Operation::Rebase.names_stops());
        assert!(Operation::RebaseOnto("main").names_stops());
        assert!(!Operation::Merge.names_stops());
    }
}

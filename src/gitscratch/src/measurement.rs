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

use anyhow::{bail, Result};

use crate::metrics::Uncommitted;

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
        ""
    }

    /// What a replay of this operation against `branch` does, as the phrase that
    /// [`UnwordedReport::describing`](crate::UnwordedReport::describing) takes.
    #[must_use]
    pub fn action(self, branch: &str) -> String {
        let _ = branch;
        String::new()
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
        false
    }
}

/// A repository that is ready for a replay of HEAD against one branch.
#[derive(Debug)]
pub struct Measurement {
    branch: String,
    uncommitted: Uncommitted,
}

impl Measurement {
    /// Ask each question that comes before a replay, and build no scratch
    /// worktree.
    ///
    /// # Errors
    ///
    /// Returns an error if a question has no answer.
    pub fn prepare(workdir: &Path, operation: Operation<'_>, named: Option<&str>) -> Result<Self> {
        let _ = (workdir, operation, named);
        bail!("Measurement::prepare asks no question yet")
    }

    /// The branch that each replay of this value measures against.
    #[must_use]
    pub fn branch(&self) -> &str {
        &self.branch
    }

    /// How many files were uncommitted when this value was prepared.
    #[must_use]
    pub fn uncommitted(&self) -> Uncommitted {
        self.uncommitted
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

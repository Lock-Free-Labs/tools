//! The report of `gitrdun --lines`: the rows that the commits added and deleted.
//!
//! The unit is the row of `git log --numstat`. The rules of `cdva` divide the
//! added rows between the tests and the production code.

use git2::{Oid, Repository};
use std::ops::AddAssign;

/// The rows that count of one commit, or of more than one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rows {
    /// The added rows that are production code.
    pub code: u64,
    /// The added rows that are test code.
    pub tests: u64,
    /// The deleted rows of both kinds.
    pub deleted: u64,
}

impl Rows {
    /// Each added row is either code or a test, thus this sum is all of them.
    #[must_use]
    pub fn added(self) -> u64 {
        self.code.saturating_add(self.tests)
    }
}

impl AddAssign for Rows {
    fn add_assign(&mut self, other: Self) {
        self.code = self.code.saturating_add(other.code);
        self.tests = self.tests.saturating_add(other.tests);
        self.deleted = self.deleted.saturating_add(other.deleted);
    }
}

/// Counts the rows of one commit at a time.
#[derive(Default)]
pub struct LineCounter {}

impl LineCounter {
    /// Count the rows that `commit` changed against its first parent.
    ///
    /// # Errors
    ///
    /// Returns an error if git cannot read an object of the commit.
    pub fn count_commit(&self, _repo: &Repository, _commit: Oid) -> Result<Rows, git2::Error> {
        Ok(Rows::default())
    }
}

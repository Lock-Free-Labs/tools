//! The report of `gitrdun --lines`: the rows that the commits added and deleted.
//!
//! The unit is the row of `git log --numstat`. The rules of `cdva` divide the
//! added rows between the tests and the production code.

use crate::git::CommitInfo;
use cdva::{Counter, Language, PathRules, Span, TreeMode, TreeRules};
use git2::{
    Delta, Diff, DiffFile, DiffFindOptions, DiffLineType, DiffOptions, FileMode, Oid, Patch,
    Repository,
};
use std::ops::AddAssign;
use std::path::PathBuf;

/// The languages of `cdva` that hold text or data, and not code. The lock files
/// that `cdva` knows are in this list too, because each one is JSON or YAML.
const NOT_CODE: &[Language] = &[
    Language::Ini,
    Language::Json,
    Language::Markdown,
    Language::Toml,
    Language::Xml,
    Language::Yaml,
];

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

/// The rows of one commit that counts.
#[derive(Debug, Clone)]
pub struct CountedCommit {
    pub commit: CommitInfo,
    pub rows: Rows,
}

/// The squash commits that do not count, for the footer of the report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NotCounted {
    /// The squash commits whose branch still exists.
    pub branch_exists: u64,
    /// With `--claude`, the squash commits that have no trailer and whose branch
    /// is gone.
    pub no_trailer: u64,
    /// The added rows of the `no_trailer` commits.
    pub no_trailer_rows: u64,
}

/// The commits of one repository in the report.
#[derive(Debug, Clone)]
pub struct RepositoryLines {
    /// The main worktree.
    pub path: PathBuf,
    pub commits: Vec<CountedCommit>,
    pub not_counted: NotCounted,
}

/// Counts the rows of one commit at a time.
pub struct LineCounter {
    counter: Counter,
}

impl Default for LineCounter {
    fn default() -> Self {
        Self {
            counter: Counter::new(PathRules::builtin())
                .with_tree_rules(TreeRules::new(), TreeMode::Auto),
        }
    }
}

impl LineCounter {
    /// Count the rows of each commit of `commits` that counts.
    ///
    /// # Errors
    ///
    /// Returns an error if git cannot read a branch or an object of a commit.
    pub fn count_repository(
        &self,
        repo: &Repository,
        path: PathBuf,
        commits: Vec<CommitInfo>,
        _claude_only: bool,
    ) -> Result<RepositoryLines, git2::Error> {
        let mut counted = Vec::new();
        for commit in commits {
            let rows = self.count_commit(repo, commit.oid)?;
            counted.push(CountedCommit { commit, rows });
        }
        Ok(RepositoryLines {
            path,
            commits: counted,
            not_counted: NotCounted::default(),
        })
    }

    /// Count the rows that `commit` changed against its first parent.
    ///
    /// The diff finds renames, thus a moved file counts only its changed rows.
    ///
    /// # Errors
    ///
    /// Returns an error if git cannot read an object of the commit.
    pub fn count_commit(&self, repo: &Repository, commit: Oid) -> Result<Rows, git2::Error> {
        let commit = repo.find_commit(commit)?;
        let parent = match commit.parent_count() {
            0 => None,
            _ => Some(commit.parent(0)?.tree()?),
        };
        let mut diff = repo.diff_tree_to_tree(
            parent.as_ref(),
            Some(&commit.tree()?),
            Some(DiffOptions::new().context_lines(0)),
        )?;
        diff.find_similar(Some(DiffFindOptions::new().renames(true)))?;

        let mut rows = Rows::default();
        for file in 0..diff.deltas().len() {
            rows += self.count_file(repo, &diff, file)?;
        }
        Ok(rows)
    }

    /// Count the changed rows of one file of `diff`.
    fn count_file(
        &self,
        repo: &Repository,
        diff: &Diff<'_>,
        index: usize,
    ) -> Result<Rows, git2::Error> {
        let mut rows = Rows::default();
        let Some(delta) = diff.get_delta(index) else {
            return Ok(rows);
        };
        let file = match delta.status() {
            Delta::Deleted => delta.old_file(),
            _ => delta.new_file(),
        };
        if !is_code(&file) {
            return Ok(rows);
        }
        // Git gives no patch for a binary file.
        let Some(patch) = Patch::from_diff(diff, index)? else {
            return Ok(rows);
        };

        let mut added = Vec::new();
        for hunk in 0..patch.num_hunks() {
            for line in 0..patch.num_lines_in_hunk(hunk)? {
                let line = patch.line_in_hunk(hunk, line)?;
                match line.origin_value() {
                    DiffLineType::Addition => added.extend(line.new_lineno()),
                    DiffLineType::Deletion => rows.deleted = rows.deleted.saturating_add(1),
                    _ => {}
                }
            }
        }
        if let (false, Some(path)) = (added.is_empty(), file.path()) {
            let blob = repo.find_blob(file.id())?;
            // Each byte that is not UTF-8 becomes one character, and no row moves.
            let source = String::from_utf8_lossy(blob.content());
            let spans = self
                .counter
                .count_source(path, path, &source)
                .map(|count| count.spans)
                .unwrap_or_default();
            rows.tests = count_in_spans(&added, &spans);
            rows.code = to_u64(added.len()).saturating_sub(rows.tests);
        }
        Ok(rows)
    }
}

/// Whether the rows of `file` count: a regular file of a language that is code.
fn is_code(file: &DiffFile<'_>) -> bool {
    // The text of a symbolic link is a path, and a submodule has no text.
    let regular = matches!(
        file.mode(),
        FileMode::Blob | FileMode::BlobGroupWritable | FileMode::BlobExecutable
    );
    regular
        && file
            .path()
            .and_then(Language::from_path)
            .is_some_and(|language| !NOT_CODE.contains(&language))
}

/// Count the rows of `rows` that are in one or more of `spans`.
///
/// `rows` goes from the smallest number to the largest. Two spans can hold the
/// same row, and that row counts one time.
fn count_in_spans(rows: &[u32], spans: &[Span]) -> u64 {
    let mut spans: Vec<_> = spans
        .iter()
        .map(|span| (span.first_row, span.last_row))
        .collect();
    spans.sort_unstable();
    let mut count = 0;
    let mut rest = rows;
    for (first, last) in spans {
        let (_, from_first) = rest.split_at(rest.partition_point(|row| *row < first));
        let (inside, after) = from_first.split_at(from_first.partition_point(|row| *row <= last));
        count += inside.len();
        rest = after;
    }
    to_u64(count)
}

/// A count of rows in memory. It always fits.
fn to_u64(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

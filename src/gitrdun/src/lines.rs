//! The report of `gitrdun --lines`: the rows that the commits added and deleted.
//!
//! The unit is the row of `git log --numstat`. The rules of `cdva` divide the
//! added rows between the tests and the production code.

use crate::git::{self, CommitInfo};
use cdva::{Counter, Language, PathRules, Span, TreeMode, TreeRules};
use chrono::{Datelike, NaiveDate};
use git2::{
    Delta, Diff, DiffFile, DiffFindOptions, DiffLineType, DiffOptions, FileMode, Oid, Patch,
    Repository,
};
use num_format::{Locale, ToFormattedString};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ops::AddAssign;
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;
use unicode_width::UnicodeWidthStr;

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

/// A commit with more added rows than this number is in the footer. A format run
/// or a data import is not written code, and one of them can be most of a total.
pub const LARGE_COMMIT_ROWS: u64 = 10_000;

/// Write the report of `repositories` for the days from `first_day` to
/// `last_day`.
///
/// The first table has one row for each repository, from the most added rows to
/// the fewest. The second table has one row for each day with a commit, and it
/// shows only if the range holds more than one day. The footer names the large
/// commits and gives the squash commits that do not count.
#[must_use]
pub fn render(
    repositories: &[RepositoryLines],
    first_day: NaiveDate,
    last_day: NaiveDate,
) -> String {
    let named = with_labels(repositories);
    let mut parts = Vec::new();
    if !named.is_empty() {
        parts.push(repository_table(&named));
        if first_day != last_day {
            parts.push(day_table(&named, first_day.year() != last_day.year()));
        }
    }
    let footer = large_commits(&named) + &not_counted(repositories);
    if !footer.is_empty() {
        parts.push(footer);
    }
    parts.join("\n")
}

/// Each repository that has a commit, with its label.
///
/// The label is the directory name. If two repositories have the same directory
/// name, the label of each one is its path.
fn with_labels(repositories: &[RepositoryLines]) -> Vec<(String, &RepositoryLines)> {
    let counted: Vec<_> = repositories
        .iter()
        .filter(|repository| !repository.commits.is_empty())
        .collect();
    counted
        .iter()
        .map(|repository| {
            let name = repository.path.file_name();
            let same_name = counted
                .iter()
                .filter(|other| other.path.file_name() == name)
                .count();
            let label = match name {
                Some(name) if same_name == 1 => name.to_string_lossy(),
                _ => repository.path.to_string_lossy(),
            };
            (label.into_owned(), *repository)
        })
        .collect()
}

/// One row of a table.
#[derive(Debug, Clone, Default)]
struct TableRow {
    label: String,
    commits: u64,
    rows: Rows,
}

impl TableRow {
    /// Add `rows` of `commits` commits.
    fn add(&mut self, commits: u64, rows: Rows) {
        self.commits = self.commits.saturating_add(commits);
        self.rows += rows;
    }

    fn cells(&self) -> Vec<String> {
        let numbers = [
            self.commits,
            self.rows.code,
            self.rows.tests,
            self.rows.added(),
            self.rows.deleted,
        ];
        let mut cells = vec![self.label.clone()];
        cells.extend(numbers.map(grouped));
        cells
    }
}

fn repository_table(named: &[(String, &RepositoryLines)]) -> String {
    let mut table: Vec<_> = named
        .iter()
        .map(|(label, repository)| {
            let mut row = TableRow {
                label: label.clone(),
                ..TableRow::default()
            };
            for commit in &repository.commits {
                row.add(1, commit.rows);
            }
            row
        })
        .collect();
    table.sort_by(|a, b| {
        let largest_first = b.rows.added().cmp(&a.rows.added());
        largest_first.then_with(|| a.label.cmp(&b.label))
    });
    let mut total = TableRow {
        label: "Total".to_string(),
        ..TableRow::default()
    };
    for row in &table {
        total.add(row.commits, row.rows);
    }
    draw_table("Repository", &table, Some(&total))
}

fn day_table(named: &[(String, &RepositoryLines)], with_year: bool) -> String {
    let format = if with_year {
        "%a %b %-d %Y"
    } else {
        "%a %b %-d"
    };
    let mut days: BTreeMap<NaiveDate, TableRow> = BTreeMap::new();
    for commit in named.iter().flat_map(|(_, repository)| &repository.commits) {
        let day = commit.commit.date.date_naive();
        let row = days.entry(day).or_insert_with(|| TableRow {
            label: day.format(format).to_string(),
            ..TableRow::default()
        });
        row.add(1, commit.rows);
    }
    let table: Vec<_> = days.into_values().collect();
    draw_table("Day", &table, None)
}

/// Draw a table whose first column holds `heading` and the labels.
fn draw_table(heading: &str, table: &[TableRow], total: Option<&TableRow>) -> String {
    let headings = [heading, "Commits", "Code", "Tests", "Added", "Deleted"];
    let mut lines = vec![headings.map(str::to_string).to_vec()];
    lines.extend(table.iter().map(TableRow::cells));
    let total = total.map(TableRow::cells);
    let widths = column_widths(lines.iter().chain(&total));
    let gaps = widths.len().saturating_sub(1).saturating_mul(GAP.len());
    let rule = "-".repeat(widths.iter().sum::<usize>().saturating_add(gaps));

    let mut text = String::new();
    for (index, cells) in lines.iter().enumerate() {
        text += &table_line(cells, &widths);
        if index == 0 {
            text += &format!("{rule}\n");
        }
    }
    if let Some(total) = total {
        text += &format!("{rule}\n{}", table_line(&total, &widths));
    }
    text
}

/// The space between two columns.
const GAP: &str = "  ";

/// The width of the widest cell of each column.
fn column_widths<'a>(lines: impl Iterator<Item = &'a Vec<String>>) -> Vec<usize> {
    lines.fold(Vec::new(), |mut widths, cells| {
        widths.resize(cells.len(), 0);
        for (width, cell) in widths.iter_mut().zip(cells) {
            *width = cell.width().max(*width);
        }
        widths
    })
}

/// One line with the first cell on the left and each other cell on the right of
/// its column.
fn table_line(cells: &[String], widths: &[usize]) -> String {
    let cells: Vec<_> = cells
        .iter()
        .zip(widths)
        .enumerate()
        .map(|(column, (cell, width))| match column {
            0 => pad_right(cell, *width),
            _ => format!("{cell:>width$}"),
        })
        .collect();
    format!("{}\n", cells.join(GAP))
}

/// Name each commit above [`LARGE_COMMIT_ROWS`], from the largest to the
/// smallest. The text is empty when there is none.
fn large_commits(named: &[(String, &RepositoryLines)]) -> String {
    let mut large: Vec<_> = named
        .iter()
        .flat_map(|(label, repository)| repository.commits.iter().map(move |c| (label, c)))
        .filter(|(_, commit)| commit.rows.added() > LARGE_COMMIT_ROWS)
        .collect();
    if large.is_empty() {
        return String::new();
    }
    large.sort_by_key(|(_, commit)| Reverse(commit.rows.added()));
    let label_width = widest(large.iter().map(|(label, _)| label.width()));
    let added_width = widest(large.iter().map(|(_, c)| grouped(c.rows.added()).len()));

    let mut text = format!(
        "Large commits (more than {} added rows):\n",
        grouped(LARGE_COMMIT_ROWS)
    );
    for (label, counted) in large {
        let hash: String = counted.commit.hash.chars().take(SHORT_HASH).collect();
        let added = format!("+{}", grouped(counted.rows.added()));
        text += &format!(
            "    {} {hash}  {added:>width$}  {}\n",
            pad_right(label, label_width),
            counted.commit.subject(),
            width = added_width.saturating_add(1),
        );
    }
    text
}

/// The count of the characters of a commit identifier in the footer.
const SHORT_HASH: usize = 9;

/// Give the squash commits that do not count. The text is empty when there is
/// none.
fn not_counted(repositories: &[RepositoryLines]) -> String {
    let mut sum = NotCounted::default();
    for one in repositories.iter().map(|repository| repository.not_counted) {
        sum.branch_exists = sum.branch_exists.saturating_add(one.branch_exists);
        sum.no_trailer = sum.no_trailer.saturating_add(one.no_trailer);
        sum.no_trailer_rows = sum.no_trailer_rows.saturating_add(one.no_trailer_rows);
    }
    let commits = |count| match count {
        1 => ("squash commit", "its"),
        _ => ("squash commits", "their"),
    };
    let mut reasons = Vec::new();
    if sum.branch_exists > 0 {
        let (commits, their) = commits(sum.branch_exists);
        let reason = format!("{commits}, because {their} branch still exists");
        reasons.push((grouped(sum.branch_exists), reason));
    }
    if sum.no_trailer > 0 {
        let (commits, their) = commits(sum.no_trailer);
        let added = grouped(sum.no_trailer_rows);
        let rows = if sum.no_trailer_rows == 1 {
            "row"
        } else {
            "rows"
        };
        let reason = format!(
            "{commits} with no Claude trailer, +{added} {rows}, because {their} branch is gone"
        );
        reasons.push((grouped(sum.no_trailer), reason));
    }
    if reasons.is_empty() {
        return String::new();
    }
    let width = widest(reasons.iter().map(|(count, _)| count.len()));
    let mut text = "Not counted:\n".to_string();
    for (count, reason) in reasons {
        text += &format!("    {count:>width$} {reason}\n");
    }
    text
}

/// `number` with a comma between each group of three digits.
fn grouped(number: u64) -> String {
    number.to_formatted_string(&Locale::en)
}

/// `text` with spaces after it, to a width of `width` columns of a terminal.
fn pad_right(text: &str, width: usize) -> String {
    let spaces = width.saturating_sub(text.width());
    format!("{text}{}", " ".repeat(spaces))
}

fn widest(widths: impl Iterator<Item = usize>) -> usize {
    widths.max().unwrap_or(0)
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
    /// A commit with two or more parents does not count. A squash commit counts
    /// only when its branch is gone, because it repeats the commits of that
    /// branch. With `claude_only`, a commit needs a trailer that names Claude.
    ///
    /// The count uses each core, and the commits keep their order.
    ///
    /// After a cancel of `cancel`, the work stops. The result then holds only a
    /// part of the commits, thus the caller must not show it.
    ///
    /// # Errors
    ///
    /// Returns an error if git cannot read a branch or an object of a commit.
    pub fn count_repository(
        &self,
        repo: &Repository,
        path: PathBuf,
        commits: Vec<CommitInfo>,
        claude_only: bool,
        cancel: &CancellationToken,
    ) -> Result<RepositoryLines, git2::Error> {
        let branches = git::branch_names(repo)?;
        let mut lines = RepositoryLines {
            path,
            commits: Vec::new(),
            not_counted: NotCounted::default(),
        };
        let not_counted = &mut lines.not_counted;
        let mut to_count = Vec::new();
        for commit in commits {
            if commit.parent_count > 1 {
                continue;
            }
            let squashed_branch = commit.squashed_branch();
            if squashed_branch.is_some_and(|branch| branches.contains(branch)) {
                not_counted.branch_exists = not_counted.branch_exists.saturating_add(1);
                continue;
            }
            let no_trailer = claude_only && !commit.names_claude();
            if no_trailer && squashed_branch.is_none() {
                continue;
            }
            to_count.push((commit, no_trailer));
        }

        // Two threads cannot share a `Repository`, thus each one opens its own.
        let git_dir = repo.path().to_path_buf();
        let counted: Vec<_> = to_count
            .into_par_iter()
            .take_any_while(|_| !cancel.is_cancelled())
            .map_init(
                || Repository::open(&git_dir),
                |repo, (commit, no_trailer)| {
                    let repo = repo
                        .as_ref()
                        .map_err(|error| git2::Error::from_str(error.message()))?;
                    let rows = self.count_commit(repo, commit.oid)?;
                    Ok((CountedCommit { commit, rows }, no_trailer))
                },
            )
            .collect::<Result<_, git2::Error>>()?;

        for (counted, no_trailer) in counted {
            if no_trailer {
                not_counted.no_trailer = not_counted.no_trailer.saturating_add(1);
                not_counted.no_trailer_rows = not_counted
                    .no_trailer_rows
                    .saturating_add(counted.rows.added());
            } else {
                lines.commits.push(counted);
            }
        }
        Ok(lines)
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
        find_renames(&mut diff)?;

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

/// The largest count of comparisons between an added file and a deleted file. It
/// is the limit of git, whose `diff.renameLimit` is 1,000 files of each kind.
const MAX_COMPARISONS: usize = 1_000 * 1_000;

/// Find the renames of `diff` in the two steps of git: first each identical file,
/// and then each similar file.
///
/// The second step reads the files, thus it runs only below
/// [`MAX_COMPARISONS`]. `libgit2` has no such limit. It also looks at no more
/// than 1,000 deleted files for each added file, and the first step raises that
/// limit.
fn find_renames(diff: &mut Diff<'_>) -> Result<(), git2::Error> {
    let count = |diff: &Diff<'_>, status| {
        let deltas = diff.deltas();
        deltas.filter(|delta| delta.status() == status).count()
    };
    let deleted = count(diff, Delta::Deleted);
    let mut identical = DiffFindOptions::new();
    identical.renames(true).exact_match_only(true);
    diff.find_similar(Some(identical.rename_limit(deleted)))?;

    let comparisons = count(diff, Delta::Added).saturating_mul(count(diff, Delta::Deleted));
    if comparisons <= MAX_COMPARISONS {
        diff.find_similar(Some(DiffFindOptions::new().renames(true)))?;
    }
    Ok(())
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

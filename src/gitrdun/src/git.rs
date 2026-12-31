use anyhow::Result;
use git2::{BranchType, Commit, ErrorCode, Oid, ReferenceType, Repository, Sort, Time};
use globset::GlobMatcher;
use jiff::{tz::TimeZone, Timestamp, ZonedDateTime};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio_util::sync::CancellationToken;
use walkdir::WalkDir;

use crate::lines::{LineCounter, RepositoryLines};
use crate::stats::{GitStats, Timer};

/// Gets the count of the directories, the count of the repositories, and the
/// current path.
pub type ProgressCallback<'a> = dyn Fn(usize, usize, &str) + Send + Sync + 'a;

/// Options for scanning repositories
#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// Whether to search all branches
    pub search_all_branches: bool,
    /// Whether to filter commits by user email
    pub filter_by_user: bool,
    /// Whether to find nested repositories
    pub find_nested: bool,
    /// Whether to ignore access failures
    pub ignore_failures: bool,
    /// Whether to keep only the commits with a trailer that names Claude
    pub claude_only: bool,
    /// Whether to count the rows of each commit. The search then starts from each
    /// local branch and from each remote-tracking branch
    pub count_lines: bool,
    /// Leaves out each repository whose directory name one of these matches
    pub exclude_repos: Vec<GlobMatcher>,
}

impl ScanOptions {
    /// Whether `exclude_repos` leaves out the repository at `path`.
    fn excludes(&self, path: &Path) -> bool {
        let name = path.file_name().unwrap_or_default();
        self.exclude_repos.iter().any(|glob| glob.is_match(name))
    }
}

/// The committer of each commit that GitHub makes, for example a squash commit.
const GITHUB_COMMITTER: &str = "noreply@github.com";

/// The walk skips each directory with one of these names below a search path.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "vendor",
    ".idea",
    ".vscode",
    "dist",
    "build",
];

/// Get the current git user email
///
/// # Errors
///
/// Returns an error if the git config cannot be read or user.email is not set.
pub fn get_git_user_email(stats: &GitStats) -> Result<String> {
    let timer = Timer::new();

    // Try to get from global git config
    let config = git2::Config::open_default()?;
    let email = config.get_string("user.email")?;

    stats.record_email(timer.elapsed());
    Ok(email)
}

/// Get the root directory of the git repository containing the given path
pub fn get_repository_root(path: &Path) -> Option<PathBuf> {
    match Repository::discover(path) {
        Ok(repo) => repo.workdir().map(|p| p.to_path_buf()),
        Err(_) => None,
    }
}

/// Convert git2::Time to a time in `zone`.
///
/// A commit can hold any number as its time. Gives `None` for a number that is
/// not a time, and for a time that `jiff` cannot hold, for example one after the
/// year 9999.
fn git_time_to_datetime(time: &Time, zone: &TimeZone) -> Option<ZonedDateTime> {
    let at = Timestamp::from_second(time.seconds()).ok()?;
    Some(at.to_zoned_datetime(zone.clone()))
}

/// Get the current branch name of a repository
pub fn get_current_branch(repo_path: &Path) -> String {
    if let Ok(repo) = Repository::open(repo_path) {
        if let Ok(head) = repo.head() {
            if let Ok(branch_name) = head.shorthand() {
                return branch_name.to_string();
            }
        }
    }
    "HEAD".to_string() // Default fallback
}

/// Get the first line of a commit message
fn get_first_line(message: &str) -> &str {
    message.lines().next().unwrap_or("")
}

/// Commit information
#[derive(Debug, Clone)]
pub struct CommitInfo {
    pub oid: Oid,
    pub hash: String,
    pub message: String,
    pub author_name: String,
    pub author_email: String,
    pub committer_email: String,
    pub date: ZonedDateTime,
    pub parent_count: usize,
    pub full_message: String,
}

impl CommitInfo {
    /// Read `commit`, whose author wrote it at `date`.
    fn from_commit(commit: &Commit, date: ZonedDateTime) -> Self {
        let author = commit.author();
        let message = String::from_utf8_lossy(commit.message_bytes());
        Self {
            oid: commit.id(),
            hash: commit.id().to_string(),
            message: format!("{} {}", commit.id(), get_first_line(&message)),
            author_name: author.name().unwrap_or("").to_string(),
            author_email: author.email().unwrap_or("").to_string(),
            committer_email: commit.committer().email().unwrap_or("").to_string(),
            date,
            parent_count: commit.parent_count(),
            full_message: message.into_owned(),
        }
    }

    /// The first line of the message.
    pub fn subject(&self) -> &str {
        get_first_line(&self.full_message)
    }

    /// Whether a `Co-Authored-By:` trailer names Claude: the first word of its name
    /// is `Claude`, in any case.
    pub fn names_claude(&self) -> bool {
        self.trailers("Co-Authored-By").any(|name| {
            name.split(|c: char| !c.is_alphanumeric())
                .find(|word| !word.is_empty())
                .is_some_and(|word| word.eq_ignore_ascii_case("claude"))
        })
    }

    /// The branch that this commit repeats, if GitHub squashed one into it.
    ///
    /// The body of such a commit has a line `Branch: <name>`.
    pub fn squashed_branch(&self) -> Option<&str> {
        if self.committer_email != GITHUB_COMMITTER {
            return None;
        }
        self.trailers("Branch")
            .last()
            .filter(|name| !name.is_empty())
    }

    /// The value of each line `<key>: <value>` after the subject, in any case of
    /// the key.
    ///
    /// Git reads trailers only from the last paragraph. This function reads each
    /// line, because a squash commit can have its `Branch:` line in a paragraph
    /// after the other trailers. An indented line is a quotation, thus the
    /// function keeps the spaces before the key.
    fn trailers<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.full_message
            .lines()
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .filter(move |(name, _)| name.trim_end().eq_ignore_ascii_case(key))
            .map(|(_, value)| value.trim())
    }
}

/// Search results from a repository scan
#[derive(Debug, Clone)]
pub struct SearchResult {
    pub repositories: HashMap<PathBuf, Vec<CommitInfo>>,
    pub inaccessible_dirs: Vec<String>,
    pub found_commits: bool,
    pub abs_paths: Vec<PathBuf>,
    pub threshold: ZonedDateTime,
    pub end_time: Option<ZonedDateTime>,
    /// The counted rows of each repository, in path order. This list replaces
    /// `repositories` when the search counts rows.
    pub lines: Option<Vec<RepositoryLines>>,
    pub stats: GitStats,
}

impl SearchResult {
    pub fn new(threshold: ZonedDateTime, end_time: Option<ZonedDateTime>) -> Self {
        Self {
            repositories: HashMap::new(),
            inaccessible_dirs: Vec::new(),
            found_commits: false,
            abs_paths: Vec::new(),
            threshold,
            end_time,
            lines: None,
            stats: GitStats::new(),
        }
    }
}

/// One repository that a scan found.
#[derive(Debug)]
struct FoundRepository {
    /// The main worktree. The common directory for a bare repository, and if no
    /// main worktree is known.
    path: PathBuf,
    /// Whether the scan went to `path`, and `path` has a `.git` entry. If not,
    /// `path` comes from the common directory.
    scanned: bool,
    /// The commit that `HEAD` names in each worktree that the scan found.
    heads: Vec<Oid>,
}

/// Find the repositories below `paths`, and read their commits.
///
/// A repository is identified by its common directory. A linked worktree is
/// thus not a second repository, also when a different path of `paths` holds it.
///
/// After a cancel of `cancel`, the work stops. The result then holds only a part
/// of the commits, thus the caller must not show it.
///
/// # Panics
///
/// Panics if a scan thread panics.
pub fn search(
    paths: &[PathBuf],
    threshold: ZonedDateTime,
    end_time: Option<ZonedDateTime>,
    user_email: &str,
    options: &ScanOptions,
    on_progress: &ProgressCallback<'_>,
    cancel: &CancellationToken,
) -> SearchResult {
    let scan = Scan {
        options,
        on_progress,
        cancel,
        stats: GitStats::new(),
        dirs_checked: AtomicUsize::new(0),
        repositories: Mutex::default(),
        inaccessible_dirs: Mutex::default(),
    };
    std::thread::scope(|scope| {
        for path in paths {
            scope.spawn(|| scan.find_repositories(path));
        }
    });

    let mut result = SearchResult::new(threshold, end_time);
    result.abs_paths = paths
        .iter()
        .filter_map(|path| path.canonicalize().ok())
        .collect();
    let mut repositories = std::mem::take(&mut *scan.repositories.lock());
    repositories.retain(|_, found| !options.excludes(&found.path));
    let count = repositories.len();
    let counter = options.count_lines.then(LineCounter::default);
    let mut lines = Vec::new();
    for (common_dir, FoundRepository { path, heads, .. }) in repositories {
        if cancel.is_cancelled() {
            break;
        }
        scan.report_progress(count, &path);
        let read = Repository::open(&common_dir).and_then(|repo| {
            let mut commits = scan.read_commits(&repo, &path, heads, &result, user_email)?;
            if let Some(counter) = &counter {
                let path = path.clone();
                lines.push(counter.count_repository(
                    &repo,
                    path,
                    commits,
                    options.claude_only,
                    scan.cancel,
                )?);
                return Ok(());
            }
            if options.claude_only {
                commits.retain(CommitInfo::names_claude);
            }
            if !commits.is_empty() {
                result.found_commits = true;
                result.repositories.insert(path.clone(), commits);
            }
            Ok(())
        });
        if let Err(e) = read {
            scan.report_git_error(&path, &e);
        }
    }
    result.lines = counter.map(|_| lines);
    result.inaccessible_dirs = scan.inaccessible_dirs.into_inner();
    result.stats = scan.stats;
    result
}

/// The shared state of the threads of one search.
struct Scan<'a> {
    options: &'a ScanOptions,
    on_progress: &'a ProgressCallback<'a>,
    cancel: &'a CancellationToken,
    stats: GitStats,
    dirs_checked: AtomicUsize,
    /// Each repository by its common directory.
    repositories: Mutex<BTreeMap<PathBuf, FoundRepository>>,
    inaccessible_dirs: Mutex<Vec<String>>,
}

impl Scan<'_> {
    /// Find each repository below `search_path`.
    ///
    /// The walk goes into a repository only with `find_nested`. It skips each
    /// directory of `SKIP_DIRS` below `search_path`. It does not skip
    /// `search_path`, because a person named it.
    fn find_repositories(&self, search_path: &Path) {
        let mut walker = WalkDir::new(search_path)
            .follow_links(true)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_str().unwrap_or("");
                e.depth() == 0 || !e.file_type().is_dir() || !SKIP_DIRS.contains(&name)
            });

        while let Some(entry) = walker.next() {
            if self.cancel.is_cancelled() {
                break;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    self.report_failure(format!("Walk error: {e}"));
                    continue;
                }
            };
            if !entry.file_type().is_dir() {
                continue;
            }

            self.dirs_checked.fetch_add(1, Ordering::Relaxed);
            let found = self.repositories.lock().len();
            self.report_progress(found, entry.path());

            let timer = Timer::new();
            let repo = Repository::open(entry.path());
            self.stats.record_git_dir(timer.elapsed());
            match repo {
                Ok(repo) => {
                    self.add_repository(entry.path(), &repo);
                    if !self.options.find_nested {
                        walker.skip_current_dir();
                    }
                }
                // Most directories are not repositories, and their error says
                // nothing.
                Err(e) if has_git_entry(entry.path()) => self.report_git_error(entry.path(), &e),
                Err(_) => {}
            }
        }
    }

    /// Add the worktree at `path` to its repository.
    fn add_repository(&self, path: &Path, repo: &Repository) {
        // Only `head` can tell that the branch of the worktree has no commit. A
        // lost commit gives `NotFound` from the peel, and that is a failure.
        let head = match repo.head() {
            Err(e) if e.code() == ErrorCode::UnbornBranch => None,
            head => match head.and_then(|head| head.peel_to_commit()) {
                Ok(commit) => Some(commit.id()),
                Err(e) => {
                    self.report_git_error(path, &e);
                    None
                }
            },
        };
        let common_dir = canonical(repo.commondir());
        let mut repositories = self.repositories.lock();
        let found = repositories
            .entry(common_dir)
            .or_insert_with_key(|common_dir| FoundRepository {
                path: main_worktree(common_dir),
                scanned: false,
                heads: Vec::new(),
            });
        found.heads.extend(head);
        // The scan can also go into a git directory, for example through a link
        // with a different name. That path is not the main worktree.
        if !repo.is_worktree() && !found.scanned && has_git_entry(path) {
            found.path = canonical(path);
            found.scanned = true;
        }
    }

    /// Read the commits of `repo`, at `path`, that are in the range of `result`.
    ///
    /// One walk starts from `starts` and from each branch that the options name,
    /// thus a commit on more than one branch comes one time.
    fn read_commits(
        &self,
        repo: &Repository,
        path: &Path,
        mut starts: Vec<Oid>,
        result: &SearchResult,
        user_email: &str,
    ) -> Result<Vec<CommitInfo>, git2::Error> {
        let timer = Timer::new();
        let mut walk = repo.revwalk()?;
        walk.set_sorting(Sort::TIME)?;
        if self.options.search_all_branches || self.options.count_lines {
            starts.extend(self.branch_tips(repo, path, BranchType::Local)?);
        }
        // A branch that a cleanup removed locally is often still here.
        if self.options.count_lines {
            starts.extend(self.branch_tips(repo, path, BranchType::Remote)?);
        }
        // The scan threads give the heads in no fixed order, and the walk keeps the
        // order of its starts for commits of the same second.
        starts.sort_unstable();
        starts.dedup();
        for start in starts {
            walk.push(start)?;
        }

        let mut commits = Vec::new();
        for oid in walk {
            // The first `next` reads the whole history. If a commit is missing, it
            // gives this error one time, and then the walk ends with no commit.
            let commit = repo.find_commit(oid?)?;
            // The walk goes from the newest commit time to the oldest. The author
            // time has no such order, because a rebase keeps it.
            if commit.time().seconds() < result.threshold.timestamp().as_second() {
                break;
            }
            let author = commit.author();
            let Some(date) = git_time_to_datetime(&author.when(), result.threshold.time_zone())
            else {
                continue;
            };
            let in_range =
                date >= result.threshold && result.end_time.as_ref().is_none_or(|end| date <= *end);
            let by_user =
                !self.options.filter_by_user || author.email_bytes() == user_email.as_bytes();
            if in_range && by_user {
                commits.push(CommitInfo::from_commit(&commit, date));
            }
        }
        self.stats.record_log(timer.elapsed());
        Ok(commits)
    }

    /// The commit at the tip of each branch of `kind` of `repo`, at `path`.
    ///
    /// A branch whose tip does not give a commit goes into the report, and the
    /// other branches stay.
    fn branch_tips(
        &self,
        repo: &Repository,
        path: &Path,
        kind: BranchType,
    ) -> Result<Vec<Oid>, git2::Error> {
        let mut tips = Vec::new();
        for branch in repo.branches(Some(kind))? {
            let (branch, _) = branch?;
            let reference = branch.get();
            // `origin/HEAD` often names a remote branch that is gone. No commit
            // is lost, thus this is not a failure.
            if reference.kind() == Some(ReferenceType::Symbolic)
                && matches!(reference.resolve(), Err(e) if e.code() == ErrorCode::NotFound)
            {
                continue;
            }
            match reference.peel_to_commit() {
                Ok(commit) => tips.push(commit.id()),
                Err(e) => {
                    let name = String::from_utf8_lossy(branch.name_bytes()?);
                    self.report_failure(format!(
                        "{}, branch {name} (git error: {e})",
                        path.display()
                    ));
                }
            }
        }
        Ok(tips)
    }

    /// Tell the caller where the search is.
    fn report_progress(&self, repositories: usize, path: &Path) {
        let dirs = self.dirs_checked.load(Ordering::Relaxed);
        (self.on_progress)(dirs, repositories, &path.display().to_string());
    }

    /// Keep an error of git for the report.
    fn report_git_error(&self, path: &Path, error: &git2::Error) {
        self.report_failure(format!("{} (git error: {error})", path.display()));
    }

    /// Keep a failure for the report, but not with `ignore_failures`.
    fn report_failure(&self, failure: String) {
        if !self.options.ignore_failures {
            self.inaccessible_dirs.lock().push(failure);
        }
    }
}

/// `path` with each symbolic link resolved, or `path` itself if that fails.
fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Whether the directory at `path` holds an entry with the name `.git`, also a
/// symbolic link whose target is gone.
fn has_git_entry(path: &Path) -> bool {
    path.join(".git").symlink_metadata().is_ok()
}

/// The main worktree of the repository at `common_dir`, which is canonical. The
/// result is `common_dir` itself for a bare repository, and when git does not
/// open this repository at the worktree that it names.
///
/// For a separate git directory, `libgit2` names the parent of that directory,
/// which is not a worktree. A worktree that only `core.worktree` names has no
/// `.git` entry, thus git cannot open the repository there.
fn main_worktree(common_dir: &Path) -> PathBuf {
    let opens_here = |worktree: &Path| {
        Repository::open(worktree).is_ok_and(|repo| canonical(repo.commondir()) == common_dir)
    };
    Repository::open(common_dir)
        .ok()
        .and_then(|repo| repo.workdir().map(canonical))
        .filter(|worktree| opens_here(worktree))
        .unwrap_or_else(|| common_dir.to_path_buf())
}

/// The name of each local branch and of each remote-tracking branch. The name of
/// a remote-tracking branch comes without its remote.
///
/// # Errors
///
/// Returns an error if git cannot list the branches.
pub fn branch_names(repo: &Repository) -> Result<HashSet<String>, git2::Error> {
    let mut names = HashSet::new();
    for (branch, kind) in repo.branches(None)?.flatten() {
        let name = String::from_utf8_lossy(branch.name_bytes()?);
        names.insert(match kind {
            BranchType::Local => name.into_owned(),
            BranchType::Remote => without_remote(repo, &name).to_string(),
        });
    }
    Ok(names)
}

/// `name`, for example `origin/issue-1`, without the name of its remote.
fn without_remote<'a>(repo: &Repository, name: &'a str) -> &'a str {
    // The name of a remote can hold a slash, thus git finds it.
    let remote = repo.branch_remote_name(&format!("refs/remotes/{name}"));
    remote
        .ok()
        .and_then(|remote| name.strip_prefix(remote.as_str().ok()?)?.strip_prefix('/'))
        // The remote is gone from the configuration, but its branch stays.
        .or_else(|| name.split_once('/').map(|(_, branch)| branch))
        .unwrap_or(name)
}

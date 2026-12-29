//! Repositories with fixed dates and a fixed identity, for the other modules.
//!
//! Each repository is made with `git2` in a temporary directory of its test. No
//! fixture starts a `git` child or reads the configuration of the person who
//! runs the tests.

use chrono::{DateTime, Local, TimeZone};
use git2::{build::TreeUpdateBuilder, FileMode, Oid, Repository, Signature, Time};
use gitrdun::git::{self, ScanOptions, SearchResult};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// The identity whose commits a search keeps.
pub const USER: &str = "fixture@example.com";

/// The branch that `HEAD` of each fixture names.
pub const MAIN: &str = "refs/heads/main";

/// A local time in January 2026. January 5 is a Monday.
pub fn january(day: u32, hour: u32) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 1, day, hour, 0, 0)
        .single()
        .expect("a local time that exists one time")
}

/// A temporary directory that holds the repositories of one test.
pub struct Workspace {
    dir: TempDir,
}

impl Workspace {
    pub fn new() -> Self {
        Self {
            dir: TempDir::new().expect("the temporary directory must exist"),
        }
    }

    /// The path of the directory, with each symbolic link resolved.
    pub fn path(&self) -> PathBuf {
        self.dir
            .path()
            .canonicalize()
            .expect("the temporary directory must resolve")
    }

    /// Makes an empty repository at `name`, which can hold more than one level.
    pub fn repository(&self, name: &str) -> Fixture {
        let mut options = git2::RepositoryInitOptions::new();
        options.initial_head("main");
        let repo = Repository::init_opts(self.path().join(name), &options)
            .expect("the fixture repository must initialize");
        Fixture { repo }
    }

    /// Makes a repository with three commits on Monday, January 5.
    pub fn three_commits(&self, name: &str) -> Fixture {
        let fixture = self.repository(name);
        for hour in 9..12 {
            fixture
                .commit(january(5, hour))
                .message(&format!("commit {hour}"))
                .create();
        }
        fixture
    }

    /// Searches all of the workspace from January 5.
    pub fn search(&self, options: &ScanOptions) -> SearchResult {
        search(&[self.path()], options)
    }
}

/// Searches `paths` from Monday, January 5, at 12:00 AM.
pub fn search(paths: &[PathBuf], options: &ScanOptions) -> SearchResult {
    git::search(paths, january(5, 0), None, USER, options, &|_, _, _| {})
}

/// The options of a run with no flag.
pub fn options() -> ScanOptions {
    ScanOptions {
        filter_by_user: true,
        ..ScanOptions::default()
    }
}

/// One repository of a test.
pub struct Fixture {
    pub repo: Repository,
}

impl Fixture {
    /// Starts a commit on `main` with this author time and commit time.
    pub fn commit(&self, at: DateTime<Local>) -> NewCommit<'_> {
        NewCommit {
            repo: &self.repo,
            reference: MAIN.to_string(),
            parents: None,
            author: USER.to_string(),
            committer: USER.to_string(),
            authored: at,
            committed: at,
            message: "fixture".to_string(),
            files: Vec::new(),
        }
    }

    /// Points `reference` at `commit`.
    pub fn point(&self, reference: &str, commit: Oid) {
        self.repo
            .reference(reference, commit, true, "fixture")
            .expect("the fixture reference must write");
    }

    /// The commit that `reference` names.
    pub fn tip(&self, reference: &str) -> Oid {
        self.repo
            .refname_to_id(reference)
            .expect("the fixture reference must exist")
    }

    /// Adds a linked worktree at `path`, on a new branch `name` at `HEAD`.
    pub fn worktree(&self, name: &str, path: &Path) {
        self.repo
            .worktree(name, path, None)
            .expect("the fixture worktree must be added");
    }
}

/// A commit that a test describes before it exists.
pub struct NewCommit<'repo> {
    repo: &'repo Repository,
    reference: String,
    parents: Option<Vec<Oid>>,
    author: String,
    committer: String,
    authored: DateTime<Local>,
    committed: DateTime<Local>,
    message: String,
    /// Each path, with its mode and its content, or `None` for a file to remove.
    files: Vec<(String, Option<(FileMode, Vec<u8>)>)>,
}

impl NewCommit<'_> {
    pub fn on(mut self, reference: &str) -> Self {
        self.reference = reference.to_string();
        self
    }

    /// Sets the parents. The default is the commit that the branch names now.
    pub fn parents(mut self, parents: &[Oid]) -> Self {
        self.parents = Some(parents.to_vec());
        self
    }

    pub fn authored(mut self, at: DateTime<Local>) -> Self {
        self.authored = at;
        self
    }

    pub fn message(mut self, message: &str) -> Self {
        self.message = message.to_string();
        self
    }

    /// Writes the commit, moves its branch to it, and gives its identifier.
    pub fn create(self) -> Oid {
        let parents: Vec<_> = self
            .parents
            .unwrap_or_else(|| {
                self.repo
                    .refname_to_id(&self.reference)
                    .into_iter()
                    .collect()
            })
            .into_iter()
            .map(|parent| self.repo.find_commit(parent).expect("a parent must exist"))
            .collect();
        let baseline = match parents.first() {
            Some(parent) => parent.tree().expect("the tree of a parent must exist"),
            None => {
                let empty = self
                    .repo
                    .treebuilder(None)
                    .and_then(|builder| builder.write())
                    .expect("the empty tree must write");
                self.repo
                    .find_tree(empty)
                    .expect("the empty tree must exist")
            }
        };
        let mut update = TreeUpdateBuilder::new();
        for (path, file) in &self.files {
            match file {
                Some((mode, content)) => {
                    let blob = self.repo.blob(content).expect("a fixture file must write");
                    update.upsert(path.as_str(), blob, *mode);
                }
                None => {
                    update.remove(path.as_str());
                }
            }
        }
        let tree = update
            .create_updated(self.repo, &baseline)
            .and_then(|tree| self.repo.find_tree(tree))
            .expect("the fixture tree must write");
        let signature = |email: &str, at: DateTime<Local>| {
            Signature::new("Fixture", email, &Time::new(at.timestamp(), 0))
                .expect("the signature must be valid")
        };
        let commit = self
            .repo
            .commit(
                None,
                &signature(&self.author, self.authored),
                &signature(&self.committer, self.committed),
                &self.message,
                &tree,
                &parents.iter().collect::<Vec<_>>(),
            )
            .expect("the fixture commit must write");
        self.repo
            .reference(&self.reference, commit, true, "fixture")
            .expect("the fixture branch must move");
        commit
    }
}

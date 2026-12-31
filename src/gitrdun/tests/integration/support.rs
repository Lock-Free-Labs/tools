//! Repositories with fixed dates and a fixed identity, for the other modules.
//!
//! Each repository is made with `git2` in a temporary directory of its test. No
//! fixture starts a `git` child or copies the template of the person who runs the
//! tests, and each commit has the fixed identity. `git2` still loads the global
//! configuration of that person when it opens a repository.

use git2::{build::TreeUpdateBuilder, FileMode, ObjectType, Oid, Repository, Signature, Time};
use gitrdun::git::{self, ScanOptions, SearchResult};
use jiff::{civil::date, ZonedDateTime};
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

/// The identity whose commits a search keeps.
pub const USER: &str = "fixture@example.com";

/// The branch that `HEAD` of each fixture names.
pub const MAIN: &str = "refs/heads/main";

/// A local time that exists in each time zone that these tests can run in.
pub fn local(year: i16, month: i8, day: i8, hour: i8, minute: i8) -> ZonedDateTime {
    clocktext::system_zone()
        .to_ambiguous_zoned_datetime(date(year, month, day).at(hour, minute, 0, 0))
        .unambiguous()
        .expect("a local time that exists one time")
}

/// A local time in January 2026. January 5 is a Monday.
pub fn january(day: i8, hour: i8) -> ZonedDateTime {
    local(2026, 1, day, hour, 0)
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
        // The template is on by default, and `init.templatedir` names it.
        options
            .initial_head("main")
            .expect("the name of a branch holds no NUL byte")
            .external_template(false);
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

/// Searches `paths` from Monday, January 5, at 12:00 AM, with no end.
pub fn search(paths: &[PathBuf], options: &ScanOptions) -> SearchResult {
    search_until(paths, None, options)
}

/// Searches `paths` from Monday, January 5, at 12:00 AM, to `end`, which is in
/// the range. `None` gives no end.
pub fn search_until(
    paths: &[PathBuf],
    end: Option<ZonedDateTime>,
    options: &ScanOptions,
) -> SearchResult {
    git::search(
        paths,
        january(5, 0),
        end,
        USER,
        options,
        &|_, _, _| {},
        &CancellationToken::new(),
    )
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
    pub fn commit(&self, at: ZonedDateTime) -> NewCommit<'_> {
        NewCommit {
            repo: &self.repo,
            reference: MAIN.to_string(),
            author: USER.to_string(),
            committer: USER.to_string(),
            authored: at.clone(),
            committed: at,
            message: "fixture".to_string(),
            merged: None,
            changes: TreeUpdateBuilder::new(),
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

    /// Writes a copy of `commit` whose author time is `seconds`, and gives its
    /// identifier. `git2` writes only the low 32 bits of the time of a signature,
    /// thus the copy goes around it.
    pub fn with_author_time(&self, commit: Oid, seconds: i64) -> Oid {
        let odb = self.repo.odb().expect("the object database must open");
        let object = odb.read(commit).expect("the commit must be readable");
        let text = std::str::from_utf8(object.data()).expect("a fixture commit is UTF-8");
        let copy: Vec<_> = text
            .split('\n')
            .map(|line| match line.rsplitn(3, ' ').last() {
                Some(author) if line.starts_with("author ") => {
                    format!("{author} {seconds} +0000")
                }
                _ => line.to_string(),
            })
            .collect();
        odb.write(ObjectType::Commit, copy.join("\n").as_bytes())
            .expect("the copy must write")
    }

    /// Deletes `object`, as a damaged disk does.
    pub fn lose(&self, object: Oid) {
        let name = object.to_string();
        let (directory, file) = name.split_at(2);
        std::fs::remove_file(self.repo.path().join("objects").join(directory).join(file))
            .expect("the object must be a loose one");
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
    author: String,
    committer: String,
    authored: ZonedDateTime,
    committed: ZonedDateTime,
    message: String,
    merged: Option<Oid>,
    changes: TreeUpdateBuilder,
}

impl NewCommit<'_> {
    pub fn on(mut self, reference: &str) -> Self {
        self.reference = reference.to_string();
        self
    }

    pub fn authored(mut self, at: ZonedDateTime) -> Self {
        self.authored = at;
        self
    }

    pub fn author(mut self, email: &str) -> Self {
        self.author = email.to_string();
        self
    }

    pub fn committer(mut self, email: &str) -> Self {
        self.committer = email.to_string();
        self
    }

    /// Adds a parent after the commit that the branch names now.
    pub fn merge(mut self, other: Oid) -> Self {
        self.merged = Some(other);
        self
    }

    pub fn message(mut self, message: &str) -> Self {
        self.message = message.to_string();
        self
    }

    /// Writes a file.
    pub fn write(self, path: &str, content: impl AsRef<[u8]>) -> Self {
        let blob = self
            .repo
            .blob(content.as_ref())
            .expect("a fixture file must write");
        self.entry(path, blob, FileMode::Blob)
    }

    /// Puts any object into the tree.
    pub fn entry(mut self, path: &str, object: Oid, mode: FileMode) -> Self {
        self.changes
            .upsert(path, object, mode)
            .expect("a fixture path holds no NUL byte");
        self
    }

    pub fn remove(mut self, path: &str) -> Self {
        self.changes
            .remove(path)
            .expect("a fixture path holds no NUL byte");
        self
    }

    /// Writes the commit, moves its branch to it, and gives its identifier.
    pub fn create(mut self) -> Oid {
        let parent = self
            .repo
            .find_reference(&self.reference)
            .and_then(|branch| branch.peel_to_commit())
            .ok();
        let tree = match &parent {
            Some(parent) => parent.tree(),
            None => self
                .repo
                .treebuilder(None)
                .and_then(|empty| self.repo.find_tree(empty.write()?)),
        }
        .and_then(|tree| {
            self.repo
                .find_tree(self.changes.create_updated(self.repo, &tree)?)
        })
        .expect("the fixture tree must write");
        let merged = self
            .merged
            .map(|other| self.repo.find_commit(other).expect("a parent must exist"));
        let signature = |email: &str, at: &ZonedDateTime| {
            Signature::new("Fixture", email, &Time::new(at.timestamp().as_second(), 0))
                .expect("the signature must be valid")
        };
        let commit = self
            .repo
            .commit(
                None,
                &signature(&self.author, &self.authored),
                &signature(&self.committer, &self.committed),
                &self.message,
                &tree,
                &parent.iter().chain(&merged).collect::<Vec<_>>(),
            )
            .expect("the fixture commit must write");
        self.repo
            .reference(&self.reference, commit, true, "fixture")
            .expect("the fixture branch must move");
        commit
    }
}

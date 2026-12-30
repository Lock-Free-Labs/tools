//! Guard: only the crate `blockdev` reads [`blockdev::PATH`].
//!
//! `dca` had a private reader of this directory, and `seessd` needed the same
//! values. The crate `blockdev` holds the one reader. This guard refuses each new
//! copy, because a copy must name the directory.
//!
//! # The rule
//!
//! No Rust source file outside `src/blockdev` holds the text of [`blockdev::PATH`].
//! The text counts also with no slash before it, because a reader that takes a root
//! directory joins the relative path to it. The reader of `dca` had that form.
//!
//! The predicate is about text, thus a text match is the correct tool. It also finds
//! the path in a comment, in a doc comment, and in test code. Write `blockdev::PATH`
//! in its place, or name the crate.
//!
//! # What is read
//!
//! The files are [`git_env_sweep::source_files`], the Rust that cargo compiles,
//! without the crate `blockdev`. This file and its tests take the text from the
//! crate, thus the guard reads them too, and it needs no exemption.
//!
//! # What this guard does not prove
//!
//! - A path that code joins from parts, for example with one `join` for each
//!   directory, or a path with an escape in the literal.
//! - A read of the same counters from a different place, for example
//!   `/proc/diskstats`.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::git_env_sweep::{self, GitEnvSweepError};

/// The crate with the one reader, relative to the repository root.
const OWNER: &str = "src/blockdev";

/// The set of files, or one file of it, could not be read.
///
/// The error is a refusal, because "no copy" and "nothing was read" look the same
/// in a log of CI.
#[derive(Debug, Error)]
pub enum BlockdevWallError {
    /// The set of source files could not be found.
    #[error("cannot look for readers of {path}: {0}", path = blockdev::PATH)]
    Files(#[from] GitEnvSweepError),
    /// A file could not be read.
    #[error("cannot look for readers of {} in {}: {source}", blockdev::PATH, path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// The error of the system.
        source: std::io::Error,
    },
}

/// One line outside the crate `blockdev` that names the directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offender {
    path: PathBuf,
    line: usize,
}

impl Offender {
    /// The file, relative to the repository root.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The number of the line, from 1.
    #[must_use]
    pub fn line(&self) -> usize {
        self.line
    }
}

/// The verdict of one audit: what was read, and what it found.
#[derive(Debug, Clone)]
pub struct Report {
    files: Vec<PathBuf>,
    offenders: Vec<Offender>,
}

impl Report {
    /// True when no file outside the crate names the directory.
    #[must_use]
    pub fn is_compliant(&self) -> bool {
        self.offenders.is_empty()
    }

    /// The findings, in the order of their files and lines.
    #[must_use]
    pub fn offenders(&self) -> &[Offender] {
        &self.offenders
    }

    /// Each file that the audit read, relative to the repository root and sorted.
    #[must_use]
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let directory = blockdev::PATH;
        write!(f, "Read {} Rust source files; ", self.files.len())?;
        if self.offenders.is_empty() {
            return write!(f, "none names `{directory}` outside the crate `blockdev`.");
        }
        writeln!(
            f,
            "{} lines name `{directory}` outside the crate `blockdev`.",
            self.offenders.len()
        )?;
        writeln!(
            f,
            "Read a value with `blockdev::Reader`, and name the directory with `blockdev::PATH`. \
             If the crate does not give the value, add it to the crate."
        )?;
        for Offender { path, line } in &self.offenders {
            write!(f, "\n{}:{line}", path.display())?;
        }
        Ok(())
    }
}

/// Read each Rust source file of the workspace at `repo_root` outside the crate
/// `blockdev`, and report each line that names [`blockdev::PATH`].
///
/// # Errors
///
/// Returns [`BlockdevWallError`] when the set of files cannot be found, or when a
/// file cannot be read.
pub fn audit(repo_root: &Path) -> Result<Report, BlockdevWallError> {
    let mut files = git_env_sweep::source_files(repo_root)?;
    files.retain(|file| !file.starts_with(OWNER));

    let mut offenders = Vec::new();
    for path in &files {
        let source = fs::read(repo_root.join(path)).map_err(|source| BlockdevWallError::Read {
            path: path.clone(),
            source,
        })?;
        offenders.extend(lines_of(&source).map(|line| Offender {
            path: path.clone(),
            line,
        }));
    }
    Ok(Report { files, offenders })
}

/// The number of each line of `source` that names the directory.
fn lines_of(source: &[u8]) -> impl Iterator<Item = usize> + use<'_> {
    // A reader that takes a root writes the path with no slash before it.
    let directory = blockdev::PATH.trim_start_matches('/').as_bytes();
    source
        .split(|byte| *byte == b'\n')
        .zip(1..)
        .filter(move |(line, _)| line.windows(directory.len()).any(|part| part == directory))
        .map(|(_, number)| number)
}

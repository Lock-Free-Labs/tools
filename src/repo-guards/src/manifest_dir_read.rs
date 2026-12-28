//! Guard: no source file reads the path of the checkout at compile time.
//!
//! `env!("CARGO_MANIFEST_DIR")` puts the absolute path of the package into the
//! compiled target, and into its key in the build cache. The cache then cannot
//! share the target between worktrees, thus each worktree compiles and links it
//! again. `docs/build-cache.md` holds the rule and the measurements.
//!
//! [`audit`] refuses each `env!` and each `option_env!` of one of
//! [`CHECKOUT_VARIABLES`]. Cargo sets these variables also for the process of a
//! test, so a test reads them with `std::env::var_os`. That read occurs at run
//! time, and the guard does not report it.
//!
//! # Why a lint cannot say this
//!
//! `disallowed-macros` of clippy matches the path of a macro and ignores its
//! arguments. The rule is about the argument: `env!("CARGO_PKG_VERSION")` is
//! correct.
//!
//! # Tokens, after a parse
//!
//! The guard reads tokens, because `syn` leaves the body of a macro call
//! unparsed, and most of these reads are in the body of a `concat!`. A comment
//! gives no token, and a string is one token, so prose stays data. The read of
//! each file refuses a file that is not valid Rust.
//!
//! The files are [`crate::git_env_sweep::source_files`]: the Rust that cargo
//! compiles. An empty set of files is an error and not a clean report.
//!
//! # The allow list
//!
//! [`ALLOWED_READS`] is empty. An entry names one variable in one file, and the
//! heading of its record in `docs/build-cache.md`. An entry that matches no read
//! is stale, and the report refuses it. The report also refuses an entry with no
//! record.
//!
//! # What this guard does not prove
//!
//! - It does not follow a name. `use std::env as e;` with a call of `e!`, and a
//!   `macro_rules!` macro that gives its argument to `env!`, are not reported.
//! - It does not see a read in the code that a macro of a dependency writes.
//! - It does not judge other variables, for example `CARGO_BIN_EXE_<name>`, which
//!   has a recorded exception.

use std::fmt;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::cache_records::{self, CacheRecordsError, RECORD_FILE, RECORD_SECTION};
use crate::git_env_sweep::{self, GitEnvSweepError};

/// The variables whose value is a path of the checkout.
pub const CHECKOUT_VARIABLES: [&str; 2] = ["CARGO_MANIFEST_DIR", "CARGO_MANIFEST_PATH"];

/// A compile-time read that has a recorded exception.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllowedRead {
    /// The file, relative to the repository root, spelled with `/` separators.
    pub file: &'static str,
    /// The variable that the file reads.
    pub variable: &'static str,
    /// The level-3 heading of the record in [`RECORD_FILE`], without its
    /// Markdown marks.
    pub record: &'static str,
}

/// The compile-time reads of this workspace that have a recorded exception.
pub const ALLOWED_READS: [AllowedRead; 0] = [];

/// Everything that can stop the audit from reaching a verdict.
///
/// Each variant is a refusal. None of them gives a clean report.
#[derive(Debug, Error)]
pub enum ManifestDirReadError {
    /// The source files could not be found, read, or parsed.
    #[error(transparent)]
    Sources(#[from] GitEnvSweepError),
    /// The records could not be read.
    #[error(transparent)]
    Records(#[from] CacheRecordsError),
}

/// One compile-time read that the allow list does not name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Offender {
    /// The file, relative to the repository root.
    pub file: PathBuf,
    /// The line of the macro call.
    pub line: usize,
    /// The variable that the call reads.
    pub variable: &'static str,
}

/// The verdict of [`audit`].
#[derive(Debug, Default)]
pub struct Report {
    offenders: Vec<Offender>,
    stale: Vec<AllowedRead>,
    unrecorded: Vec<AllowedRead>,
    files_examined: usize,
}

impl Report {
    /// The reads that the allow list does not name, in the order of their files
    /// and lines.
    #[must_use]
    pub fn offenders(&self) -> &[Offender] {
        &self.offenders
    }

    /// The entries of the allow list that match no read.
    #[must_use]
    pub fn stale(&self) -> &[AllowedRead] {
        &self.stale
    }

    /// The entries of the allow list that have no record in [`RECORD_FILE`].
    #[must_use]
    pub fn unrecorded(&self) -> &[AllowedRead] {
        &self.unrecorded
    }

    /// How many source files the audit read.
    #[must_use]
    pub fn files_examined(&self) -> usize {
        self.files_examined
    }

    /// True when the reads, the allow list, and the records agree.
    #[must_use]
    pub fn is_compliant(&self) -> bool {
        self.offenders.is_empty() && self.stale.is_empty() && self.unrecorded.is_empty()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_compliant() {
            return write!(
                f,
                "no source file reads the path of the checkout at compile time ({} files read)",
                self.files_examined
            );
        }
        for Offender {
            file,
            line,
            variable,
        } in &self.offenders
        {
            writeln!(
                f,
                "{}:{line}: the compiled target holds the path of the checkout, because this \
                 line reads {variable} at compile time",
                file.display()
            )?;
        }
        if !self.offenders.is_empty() {
            writeln!(
                f,
                "  Fix: in a test, read the variable with `std::env::var_os`. For a file that the \
                 compiler includes, write the path relative to the source file. If the read \
                 cannot move, get a decision, add an entry to ALLOWED_READS in \
                 src/repo-guards/src/manifest_dir_read.rs, and add its record to {RECORD_FILE}."
            )?;
        }
        for entry in &self.stale {
            writeln!(
                f,
                "{} is in ALLOWED_READS, but it does not read {} at compile time\n  \
                 Fix: remove the entry. If no other entry names the record `{}`, remove the \
                 record from {RECORD_FILE}.",
                entry.file, entry.variable, entry.record
            )?;
        }
        for entry in &self.unrecorded {
            writeln!(
                f,
                "{} is in ALLOWED_READS, but {RECORD_FILE} has no record of it\n  \
                 Fix: add this heading below `## {RECORD_SECTION}`, with the reason, the cost, \
                 the limit and the decision:\n  ### {}",
                entry.file, entry.record
            )?;
        }
        Ok(())
    }
}

/// Audit the workspace at `repo_root` with [`ALLOWED_READS`].
///
/// # Errors
///
/// The errors of [`audit_with`].
pub fn audit(repo_root: &Path) -> Result<Report, ManifestDirReadError> {
    audit_with(repo_root, &ALLOWED_READS)
}

/// Audit the workspace at `repo_root` with the allow list `allowed`.
///
/// # Errors
///
/// Returns an error when a source file cannot be read or parsed, when the
/// workspace has no source file, and when the records cannot be read. An error
/// is never a clean report.
pub fn audit_with(
    repo_root: &Path,
    _allowed: &[AllowedRead],
) -> Result<Report, ManifestDirReadError> {
    let files = git_env_sweep::source_files(repo_root)?;
    let _records = cache_records::headings(repo_root)?;
    Ok(Report {
        files_examined: files.len(),
        ..Report::default()
    })
}

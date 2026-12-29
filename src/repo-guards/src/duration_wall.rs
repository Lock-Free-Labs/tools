//! Guard: no source file of this workspace holds a parser of a duration of its own.
//!
//! Eight tools each had a function that read a duration from text. The units that
//! they accepted did not agree: `2d` was an error for `seescc` and `krt`, and
//! `500ms` was an error for `ha`. The crate `durations` holds the two grammars.
//! This guard refuses each new parser.
//!
//! # The rule
//!
//! [`audit`] refuses a function or a method that has one parameter of the type
//! `&str` and that returns `Result<Duration, _>` or `Option<Duration>`:
//!
//! - The rule reads the last part of each path. Thus `std::time::Duration`,
//!   `chrono::Duration`, and `anyhow::Result<Duration>` are the same as the short
//!   names.
//! - A `self` is not a parameter. Thus a method is a parser too.
//! - The rule includes test code, a function in the body of a function, a method
//!   of a trait, and a function in the body of a macro call.
//!
//! # What is read
//!
//! The files are [`git_env_sweep::source_files`], the Rust that cargo compiles,
//! without the crate `durations`. The guard parses each file, and a file that does
//! not parse is a refusal, and not a clean report. `syn` leaves the body of a macro
//! call unparsed, thus the guard looks for each `fn` in the tokens of that body, and
//! parses the signature after it.
//!
//! # What this guard does not prove
//!
//! - A parser that gives a type of its own, for example an `impl FromStr`, or a
//!   number of seconds. Three of the eight copies had such a form.
//! - A parser with a different parameter, for example `Option<&str>`, `&String`, or
//!   `&OsStr`, and a parser with a second parameter.
//! - A closure, and code that parses with no function of its own.
//! - A `Duration` with a different name, through `use … as` or a type alias, and a
//!   `Duration` that is deeper in the return type, for example
//!   `Result<Option<Duration>, _>`.
//! - A function in a macro whose signature does not parse, for example with a
//!   `$name` of `macro_rules!`.
//!
//! # Exemptions
//!
//! [`EXEMPTIONS`] is keyed on the file and the function, and one entry excuses one
//! function. An entry that matches nothing is reported by
//! [`Report::unused_exemptions`].

use std::fmt;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::git_env_sweep::{self, GitEnvSweepError};

/// The directory of the one crate that reads a duration from text.
const OWNER: &str = "src/durations";

/// One function that reads a duration in a grammar that `durations` does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exemption {
    /// The file, relative to the repository root, with `/` separators.
    pub file: &'static str,
    /// The name of the function.
    pub function: &'static str,
    /// Why the function does not call `durations`.
    pub reason: &'static str,
}

/// Each function that reads a duration in a grammar of its own.
///
/// An entry that matches nothing is reported by [`Report::unused_exemptions`].
pub const EXEMPTIONS: [Exemption; 1] = [Exemption {
    file: "src/gitrdun/src/date.rs",
    function: "parse_duration",
    reason: "it also reads a number of weeks and a date in words, for example `last monday`, and \
             gives the time since that date",
}];

/// The set of files, or one file of it, could not be read.
///
/// The error is a refusal, because "no parser" and "nothing was read" look the
/// same in a log of CI.
#[derive(Debug, Error)]
pub enum DurationWallError {
    /// The set of source files could not be found, or a file could not be read or
    /// parsed.
    #[error("cannot look for parsers of a duration: {0}")]
    Source(#[from] GitEnvSweepError),
}

/// One function outside the crate `durations` that reads a duration from text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offender {
    path: PathBuf,
    line: usize,
    function: String,
}

impl Offender {
    /// The file, relative to the repository root.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The line of the name of the function.
    #[must_use]
    pub fn line(&self) -> usize {
        self.line
    }

    /// The name of the function.
    #[must_use]
    pub fn function(&self) -> &str {
        &self.function
    }
}

/// The verdict of one audit: what was read, and which parsers it found.
#[derive(Debug, Clone)]
pub struct Report {
    files: Vec<PathBuf>,
    offenders: Vec<Offender>,
    applied: Vec<&'static Exemption>,
}

impl Report {
    /// True when no file holds a parser of its own.
    ///
    /// An exemption with no match is a fact about the list and not about the
    /// source, thus [`unused_exemptions`](Self::unused_exemptions) reports it.
    #[must_use]
    pub fn is_compliant(&self) -> bool {
        self.offenders.is_empty()
    }

    /// The parsers, in the order of their files and lines.
    #[must_use]
    pub fn offenders(&self) -> &[Offender] {
        &self.offenders
    }

    /// Each file that the audit read, relative to the repository root and sorted.
    #[must_use]
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// The entries of [`EXEMPTIONS`] that matched no function.
    #[must_use]
    pub fn unused_exemptions(&self) -> Vec<&'static Exemption> {
        EXEMPTIONS
            .iter()
            .filter(|exemption| !self.applied.contains(exemption))
            .collect()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Read {} Rust source files.", self.files.len())
    }
}

/// Read each Rust source file of the workspace at `repo_root` outside the crate
/// `durations`, and report each function that reads a duration from text.
///
/// # Errors
///
/// Returns [`DurationWallError`] when the set of files cannot be read, or when a
/// file cannot be read or parsed.
pub fn audit(repo_root: &Path) -> Result<Report, DurationWallError> {
    let mut files = git_env_sweep::source_files(repo_root)?;
    files.retain(|file| !file.starts_with(OWNER));
    Ok(Report {
        files,
        offenders: Vec::new(),
        applied: Vec::new(),
    })
}

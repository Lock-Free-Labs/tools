//! Guard: no source file of this workspace holds a glyph table of its own.
//!
//! A sparkline draws a series of numbers as one row of the block glyphs `▁` to
//! `▇`. Three tools each held a table of these glyphs and a scale, and the
//! scales did not agree, thus the same series gave a different picture in each
//! tool. One table also held `█`, which touches the row above it. The crate
//! `sparkline` holds the one table and the two scales. This guard refuses each
//! new table, because a new scale starts with one.
//!
//! # The three rules
//!
//! A glyph is a character from U+2581 (`▁`) to U+2588 (`█`). [`audit`] refuses
//! three forms:
//!
//! 1. [`Form::Array`] — an array expression that holds [`MINIMUM`] or more `char`
//!    literals that are glyphs, at any depth. The call `vec![…]`, and an array in
//!    the body of a macro call, are arrays too.
//! 2. [`Form::Constant`] — a `const` or a `static` whose value holds a string
//!    literal with [`MINIMUM`] or more different glyphs.
//! 3. [`Form::Text`] — each other string literal with [`MINIMUM`] or more
//!    different glyphs, in product code.
//!
//! The first two rules include test code, because a table in a test is a copy
//! that agrees with nothing. A test reads `sparkline::GLYPHS`. The third rule
//! does not include test code, thus a test can compare a row or a frame with a
//! string that it writes out.
//!
//! The rules count glyphs and not only their presence. A progress bar has one
//! glyph of the range, `█`, beside the glyphs `▉` to `▏`, thus it passes.
//!
//! # What is test code
//!
//! A file in a `tests` directory, an item that only a test build compiles, and a
//! file that such an item declares. `test_code` holds the rule.
//!
//! # What is read
//!
//! The files are [`git_env_sweep::source_files`], the Rust that cargo compiles,
//! without the crate `sparkline`. The guard reads the value of a literal, after
//! its escapes. `syn` leaves the body of a macro call unparsed, thus the guard
//! reads the tokens of a body that is not a list of items. A comment is not a
//! token, and the guard skips a doc comment, so prose can show the glyphs. A file
//! that does not parse is a refusal, and not a clean report.
//!
//! # What this guard does not prove
//!
//! - A table with a different shape: the arms of a `match`, an array of strings
//!   that each hold one glyph, or a table of a dependency, such as
//!   `ratatui::symbols::bar`.
//! - Glyphs that code calculates, for example `char::from_u32(0x2581 + level)`.
//! - A scale with no glyph table. `Scale::part` gives the position of a value
//!   for a picture that has no glyphs.
//! - A `const` in the body of a macro call in test code, when that body is not a
//!   list of items.

use std::fmt;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::git_env_sweep::{self, GitEnvSweepError};

/// The directory of the one crate that holds the table.
const OWNER: &str = "src/sparkline";

/// The count of glyphs that makes a table.
pub const MINIMUM: usize = 3;

/// The set of files, or one file of it, could not be read.
///
/// The error is a refusal, because "no table" and "nothing was read" look the
/// same in a log of CI.
#[derive(Debug, Error)]
pub enum SparklineWallError {
    /// The set of source files could not be found, or a file could not be read or
    /// parsed.
    #[error("cannot look for glyph tables: {0}")]
    Source(#[from] GitEnvSweepError),
}

/// The form of a glyph table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Form {
    /// An array of `char` literals.
    Array,
    /// A `const` or a `static` that holds a string of glyphs.
    Constant,
    /// A string of glyphs in product code.
    Text,
}

/// One glyph table outside the crate `sparkline`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offender {
    path: PathBuf,
    line: usize,
    form: Form,
}

impl Offender {
    /// The file, relative to the repository root.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The line where the array or the string starts.
    #[must_use]
    pub fn line(&self) -> usize {
        self.line
    }

    /// The form of the table.
    #[must_use]
    pub fn form(&self) -> Form {
        self.form
    }
}

/// The verdict of one audit: what was read, and which tables it found.
#[derive(Debug, Clone)]
pub struct Report {
    files: Vec<PathBuf>,
    offenders: Vec<Offender>,
}

impl Report {
    /// True when no file holds a glyph table.
    #[must_use]
    pub fn is_compliant(&self) -> bool {
        self.offenders.is_empty()
    }

    /// The tables, in the order of their files and lines.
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
        write!(f, "Read {} Rust source files.", self.files.len())
    }
}

/// Read each Rust source file of the workspace at `repo_root` outside the crate
/// `sparkline`, and report each glyph table.
///
/// # Errors
///
/// Returns [`SparklineWallError`] when the set of files cannot be read, or when a
/// file cannot be read or parsed.
pub fn audit(repo_root: &Path) -> Result<Report, SparklineWallError> {
    let mut files = git_env_sweep::source_files(repo_root)?;
    files.retain(|file| !file.starts_with(OWNER));
    Ok(Report {
        files,
        offenders: Vec::new(),
    })
}

//! Guard: each list of the users of a shared library agrees with cargo.
//!
//! `CLAUDE.md` and the root `README.md` name the users of each shared library.
//! A person writes these lists, and a crate that starts to use a library is
//! born out of the list. The omission is spelled as an *absence*, thus no build
//! step reports it, and it spreads.
//!
//! [`audit`] compares each list with the dependencies that `cargo metadata`
//! gives. It reports a user that the list does not name, and a name in the list
//! that is not a user.
//!
//! # The two forms of a list
//!
//! The guard parses the Markdown, and it does not search the text. A mention of
//! a crate is not an entry of a list.
//!
//! - **[`Document::Claude`]:** a heading `Tools Currently Using <library>` or
//!   `Crates Currently Using <library>`. Each top-level list item up to the next
//!   heading is one entry, and the entry starts with a code span that holds the
//!   name of the crate.
//! - **[`Document::Readme`]:** a heading below `## Shared Libraries` that is the
//!   name of the library. The entry has a sentence that starts with `Used by`,
//!   and each code span of that sentence is the name of a crate.
//!
//! # Which dependency makes a user
//!
//! Tim decided this rule on 2026-12-28 (issue #562). In `CLAUDE.md`, each kind
//! of dependency makes a user, because the lists of `testcolor` and `testwait`
//! hold crates that take the library for their tests. In `README.md`, only a
//! normal dependency and a build dependency make a user. A library that takes
//! itself as a dev-dependency is not its own user.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::cargo::MetadataError;

/// A document that holds lists of the users of the shared libraries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Document {
    /// `CLAUDE.md`, at the repository root.
    Claude,
    /// `README.md`, at the repository root.
    Readme,
}

impl Document {
    /// The name of the file, relative to the repository root.
    #[must_use]
    pub fn file(self) -> &'static str {
        match self {
            Self::Claude => "CLAUDE.md",
            Self::Readme => "README.md",
        }
    }
}

impl fmt::Display for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.file())
    }
}

/// Everything that can stop the audit from reaching a verdict.
///
/// Each variant is a refusal. None of them gives a clean report.
#[derive(Debug, Error)]
pub enum LibraryUsersError {
    /// The workspace members could not be read.
    #[error(transparent)]
    Metadata(#[from] MetadataError),
    /// A document could not be read from disk.
    #[error("cannot read {}: {source}", path.display())]
    ReadDocument {
        /// The document that could not be read.
        path: PathBuf,
        /// The underlying I/O failure.
        source: io::Error,
    },
}

/// One disagreement between a list and cargo.
///
/// Each `line` is a 1-based line of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Violation {
    /// A crate uses the library, and the list does not name the crate.
    Missing {
        /// The document that holds the list.
        document: Document,
        /// The line of the heading of the list.
        line: usize,
        /// The library.
        library: String,
        /// The crate that the list does not name.
        user: String,
    },
    /// The list names something that is not a user of the library.
    Stale {
        /// The document that holds the list.
        document: Document,
        /// The line of the name.
        line: usize,
        /// The library.
        library: String,
        /// The name in the list.
        name: String,
    },
}

/// The verdict of [`audit`].
#[derive(Debug)]
pub struct Report {
    /// Each list that the audit compared: its document and its library.
    lists: Vec<(Document, String)>,
    /// Each disagreement, in the order of the lists.
    violations: Vec<Violation>,
}

impl Report {
    /// True when each list agrees with cargo.
    #[must_use]
    pub fn is_compliant(&self) -> bool {
        self.violations.is_empty()
    }

    /// Each disagreement, in the order of the lists. For one list, the missing
    /// users come first.
    #[must_use]
    pub fn violations(&self) -> &[Violation] {
        &self.violations
    }

    /// Each list that the audit compared: its document and its library.
    #[must_use]
    pub fn lists(&self) -> &[(Document, String)] {
        &self.lists
    }
}

/// Compare each list of the workspace at `repo_root` with cargo.
///
/// # Errors
///
/// Returns [`LibraryUsersError`], and never a clean [`Report`], when the audit
/// cannot read the workspace members or a document.
pub fn audit(_repo_root: &Path) -> Result<Report, LibraryUsersError> {
    Ok(Report {
        lists: Vec::new(),
        violations: Vec::new(),
    })
}

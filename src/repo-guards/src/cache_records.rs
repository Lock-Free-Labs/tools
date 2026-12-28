//! The recorded exceptions of the build cache.
//!
//! `docs/build-cache.md` holds one record for each exception to the rule that no
//! input of a compilation names the checkout. An allow list of a guard names its
//! records by their headings. This module reads those headings for each guard,
//! thus all guards agree on what a record is.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use thiserror::Error;

/// The file that records each exception, relative to the repository root.
pub const RECORD_FILE: &str = "docs/build-cache.md";

/// The level-2 heading of the section of [`RECORD_FILE`] that holds the records.
pub const RECORD_SECTION: &str = "Recorded exceptions";

/// Everything that can stop a guard from reading the records.
///
/// Each variant is a refusal. None of them gives an empty list of records.
#[derive(Debug, Error)]
pub enum CacheRecordsError {
    /// [`RECORD_FILE`] could not be read.
    #[error("cannot read {}: {source}. Each exception of an allow list needs a record there", path.display())]
    ReadFile {
        /// The path of the file.
        path: PathBuf,
        /// The error of the operating system.
        source: io::Error,
    },
    /// [`RECORD_FILE`] has no section for the records.
    #[error("{RECORD_FILE} has no section `## {RECORD_SECTION}`: add it, with one entry for each exception of an allow list")]
    NoSection,
}

/// The heading of each record of the repository at `repo_root`, without its
/// Markdown marks.
///
/// # Errors
///
/// Returns an error when [`RECORD_FILE`] cannot be read, and when it has no
/// section [`RECORD_SECTION`].
pub fn headings(repo_root: &Path) -> Result<Vec<String>, CacheRecordsError> {
    let path = repo_root.join(RECORD_FILE);
    let markdown =
        fs::read_to_string(&path).map_err(|source| CacheRecordsError::ReadFile { path, source })?;
    record_headings(&markdown).ok_or(CacheRecordsError::NoSection)
}

/// The text of each level-3 heading in the section [`RECORD_SECTION`] of
/// `markdown`, without its Markdown marks. `None` when no such section exists.
fn record_headings(markdown: &str) -> Option<Vec<String>> {
    let mut records: Option<Vec<String>> = None;
    let mut in_section = false;
    let mut heading: Option<String> = None;
    for event in Parser::new(markdown) {
        match event {
            Event::Start(Tag::Heading { .. }) => heading = Some(String::new()),
            Event::Text(text) | Event::Code(text) => {
                if let Some(heading) = &mut heading {
                    heading.push_str(&text);
                }
            }
            Event::End(TagEnd::Heading(level)) => {
                let text = heading.take().unwrap_or_default();
                match level {
                    HeadingLevel::H1 | HeadingLevel::H2 => {
                        in_section = level == HeadingLevel::H2 && text == RECORD_SECTION;
                        if in_section {
                            records.get_or_insert_with(Vec::new);
                        }
                    }
                    HeadingLevel::H3 if in_section => {
                        records.get_or_insert_with(Vec::new).push(text);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    records
}

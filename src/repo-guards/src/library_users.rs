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
//!   and each code span from there to the end of the paragraph is the name of a
//!   crate.
//!
//! # Which dependency makes a user
//!
//! Tim decided this rule on 2026-12-28 (issue #562). In `CLAUDE.md`, each kind
//! of dependency makes a user, because the lists of `testcolor` and `testwait`
//! hold crates that take the library for their tests. In `README.md`, only a
//! normal dependency and a build dependency make a user. A library that takes
//! itself as a dev-dependency is not its own user.
//!
//! # Fail closed
//!
//! Everything that can decrease the audited set is a refusal and not a clean
//! report: a document with no list, a heading that names no workspace member, a
//! heading with no list that the guard can read, and a list item that does not
//! start with a code span. See [`LibraryUsersError`].
//!
//! # What this guard does not prove
//!
//! - The text after a name, for example what the crate uses the library for.
//! - That a library has a list. The guard reads the libraries from the headings.
//! - The lists in the README of a library.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use thiserror::Error;

use crate::cargo::{array_field, optional_str, str_field, workspace_members, MetadataError};
use crate::tool_index::{line_at, README};

/// The words of a heading of `CLAUDE.md` before the name of the library, in lower
/// case.
const CURRENTLY_USING: &str = "currently using";

/// The level-2 heading of `README.md` that opens the entries of the libraries.
const SHARED_LIBRARIES: &str = "Shared Libraries";

/// The words that start the sentence of `README.md` that names the users.
const USED_BY: &str = "Used by";

/// The kind that cargo gives to a dev-dependency.
const DEV_KIND: &str = "dev";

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
            Self::Readme => README,
        }
    }

    /// The form of the heading of a list, for an error message.
    fn heading_form(self) -> &'static str {
        match self {
            Self::Claude => "a heading `### Tools Currently Using <library>`",
            Self::Readme => "a heading `### <library>` below `## Shared Libraries`",
        }
    }

    /// The form of a list, for an error message.
    fn list_form(self) -> &'static str {
        match self {
            Self::Claude => {
                "one top-level list item for each user: \"- `<crate>` - <what it uses>\""
            }
            Self::Readme => {
                "a paragraph with the sentence \"Used by `<crate>`, `<crate>`, and `<crate>`.\""
            }
        }
    }

    /// True when a dependency of `kind` makes a user for a list of this
    /// document. Cargo gives no kind to a normal dependency.
    fn counts(self, kind: Option<&str>) -> bool {
        match self {
            Self::Claude => true,
            Self::Readme => kind != Some(DEV_KIND),
        }
    }

    /// The text of this document in the workspace at `repo_root`.
    fn read(self, repo_root: &Path) -> Result<String, LibraryUsersError> {
        let path = repo_root.join(self.file());
        fs::read_to_string(&path).map_err(|source| LibraryUsersError::ReadDocument { path, source })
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
    /// A document holds no list at all.
    #[error(
        "{document} has no list of the users of a library, so the guard proves nothing. Write {}, with its list",
        document.heading_form()
    )]
    NoLists {
        /// The document with no list.
        document: Document,
    },
    /// The heading of a list does not name a member of the workspace.
    #[error(
        "{document}:{line}: the heading is for the library `{library}`, and the workspace has no member of that name. Write {}, or remove the heading",
        document.heading_form()
    )]
    UnknownLibrary {
        /// The document that holds the heading.
        document: Document,
        /// The line of the heading.
        line: usize,
        /// What the guard read as the name of the library.
        library: String,
    },
    /// The heading of a library has no list that the guard can read.
    #[error(
        "{document}:{line}: the entry of `{library}` has no list of its users that the guard can read. Write {}. If the library has no user, remove the heading",
        document.list_form()
    )]
    NoNames {
        /// The document that holds the heading.
        document: Document,
        /// The line of the heading.
        line: usize,
        /// The library.
        library: String,
    },
    /// An item of a list does not start with a code span.
    #[error(
        "{document}:{line}: an item of the list of the users of `{library}` does not start with a code span. Write {}",
        document.list_form()
    )]
    NamelessItem {
        /// The document that holds the list.
        document: Document,
        /// The line of the item.
        line: usize,
        /// The library.
        library: String,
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

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing {
                document,
                line,
                library,
                user,
            } => write!(
                f,
                "{document}:{line}: `{user}` depends on `{library}`, and the list of `{library}` does not name it. Add `{user}` to the list."
            ),
            Self::Stale {
                document,
                line,
                library,
                name,
            } => {
                write!(
                    f,
                    "{document}:{line}: the list of `{library}` names `{name}`, and `{name}` is not a crate of this workspace that depends on `{library}`. "
                )?;
                if !document.counts(Some(DEV_KIND)) {
                    write!(f, "Each code span from `{USED_BY}` to the end of the paragraph is the name of a user, and a dev-dependency makes no user here. ")?;
                }
                write!(f, "Remove `{name}` from the list.")
            }
        }
    }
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

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_compliant() {
            return write!(
                f,
                "each of the {} lists of the users of a shared library agrees with cargo",
                self.lists.len()
            );
        }
        write!(
            f,
            "disagreements between the lists of the users of the shared libraries and cargo: {}",
            self.violations.len()
        )?;
        for violation in &self.violations {
            write!(f, "\n- {violation}")?;
        }
        Ok(())
    }
}

/// Compare each list of the workspace at `repo_root` with cargo.
///
/// # Errors
///
/// Returns [`LibraryUsersError`], and never a clean [`Report`], when the audit
/// cannot read the workspace members or a document. It returns one too when a
/// document has no list, when the heading of a list names no workspace member,
/// and when the audit cannot read the names of a list.
pub fn audit(repo_root: &Path) -> Result<Report, LibraryUsersError> {
    let workspace = Workspace::read(repo_root)?;
    let mut report = Report {
        lists: Vec::new(),
        violations: Vec::new(),
    };
    for document in [Document::Claude, Document::Readme] {
        let entries = document.entries(&document.read(repo_root)?);
        if entries.is_empty() {
            return Err(LibraryUsersError::NoLists { document });
        }
        for (library, section) in entries {
            if !workspace.members.contains(&library) {
                return Err(LibraryUsersError::UnknownLibrary {
                    document,
                    line: section.line,
                    library,
                });
            }
            let list = UserList {
                document,
                line: section.line,
                names: document.names(&library, section)?,
                library,
            };
            list.compare(&workspace, &mut report.violations);
            report.lists.push((document, list.library));
        }
    }
    Ok(report)
}

/// The members of the workspace, and the users of each one.
#[derive(Default)]
struct Workspace {
    /// The name of each member.
    members: BTreeSet<String>,
    /// The users of a member, for the lists of a document. A member with no user
    /// has no entry.
    users: BTreeMap<(Document, String), BTreeSet<String>>,
}

impl Workspace {
    /// Read the members of the workspace at `repo_root`, and the direct
    /// dependencies between them.
    ///
    /// Cargo reports the package of a renamed dependency as its `name`, and it
    /// reports each target table. A dependency with no `path` is a package of a
    /// registry, which can have the name of a member.
    fn read(repo_root: &Path) -> Result<Self, MetadataError> {
        const DEPENDENCY: &str = "packages[].dependencies[]";
        let mut workspace = Self::default();
        for package in workspace_members(repo_root)? {
            let user = str_field(&package, "name", "packages[]")?;
            workspace.members.insert(user.to_owned());
            for dependency in array_field(&package, "dependencies", "packages[]")? {
                let library = str_field(dependency, "name", DEPENDENCY)?;
                let kind = optional_str(dependency, "kind", DEPENDENCY)?;
                if library == user || optional_str(dependency, "path", DEPENDENCY)?.is_none() {
                    continue;
                }
                for document in [Document::Claude, Document::Readme] {
                    if document.counts(kind.as_deref()) {
                        workspace
                            .users
                            .entry((document, library.to_owned()))
                            .or_default()
                            .insert(user.to_owned());
                    }
                }
            }
        }
        Ok(workspace)
    }
}

/// One list of the users of a library.
struct UserList {
    /// The document that holds the list.
    document: Document,
    /// The line of the heading of the list.
    line: usize,
    /// The library.
    library: String,
    /// Each name in the list.
    names: Vec<Name>,
}

/// One name in a list.
struct Name {
    /// The line of the name.
    line: usize,
    /// The text of the code span.
    text: String,
}

impl UserList {
    /// Push each disagreement between this list and `workspace` onto `found`.
    fn compare(&self, workspace: &Workspace, found: &mut Vec<Violation>) {
        let none = BTreeSet::new();
        let users = workspace
            .users
            .get(&(self.document, self.library.clone()))
            .unwrap_or(&none);
        let listed: BTreeSet<&str> = self.names.iter().map(|name| name.text.as_str()).collect();
        for user in users {
            if !listed.contains(user.as_str()) {
                found.push(Violation::Missing {
                    document: self.document,
                    line: self.line,
                    library: self.library.clone(),
                    user: user.clone(),
                });
            }
        }
        for name in &self.names {
            if !users.contains(&name.text) {
                found.push(Violation::Stale {
                    document: self.document,
                    line: name.line,
                    library: self.library.clone(),
                    name: name.text.clone(),
                });
            }
        }
    }
}

impl Document {
    /// The section of each library that `markdown`, the text of this document,
    /// gives a list for, with the name of the library.
    fn entries(self, markdown: &str) -> Vec<(String, Section)> {
        let sections = sections(markdown).into_iter();
        match self {
            Self::Claude => sections
                .filter_map(|section| Some((section.library_of_users()?, section)))
                .collect(),
            Self::Readme => sections
                .skip_while(|section| !section.opens_shared_libraries())
                .skip(1)
                .take_while(|section| section.level > HeadingLevel::H2)
                .map(|section| (section.heading.trim().to_owned(), section))
                .collect(),
        }
    }

    /// The names in the list of the users of `library`, which `section` holds.
    fn names(self, library: &str, section: Section) -> Result<Vec<Name>, LibraryUsersError> {
        let names: Vec<Name> = match self {
            Self::Claude => section
                .items
                .into_iter()
                .map(|item| {
                    item.name.ok_or_else(|| LibraryUsersError::NamelessItem {
                        document: self,
                        line: item.line,
                        library: library.to_owned(),
                    })
                })
                .collect::<Result<_, _>>()?,
            Self::Readme => section
                .sentences
                .into_iter()
                .filter(Sentence::is_used_by)
                .flat_map(|sentence| sentence.names)
                .collect(),
        };
        if names.is_empty() {
            return Err(LibraryUsersError::NoNames {
                document: self,
                line: section.line,
                library: library.to_owned(),
            });
        }
        Ok(names)
    }
}

/// A heading, with what the guard reads up to the next heading of any level.
struct Section {
    /// The level of the heading. A heading in a block quote or in a list item
    /// has the lowest level, thus it does not end the entries of the libraries.
    level: HeadingLevel,
    /// The line of the heading.
    line: usize,
    /// The text of the heading, without its markup.
    heading: String,
    /// Each item of each top-level list.
    items: Vec<Item>,
    /// Each sentence of each top-level paragraph.
    sentences: Vec<Sentence>,
}

impl Section {
    /// The library, when this is the heading of a list of `CLAUDE.md`. The case
    /// of the letters does not count, so that a heading in a different case is
    /// not a list that the guard does not see.
    fn library_of_users(&self) -> Option<String> {
        let start = self
            .heading
            .to_ascii_lowercase()
            .find(CURRENTLY_USING)?
            .checked_add(CURRENTLY_USING.len())?;
        Some(self.heading.get(start..)?.trim().to_owned())
    }

    /// True for the heading that opens the entries of the libraries.
    fn opens_shared_libraries(&self) -> bool {
        self.level == HeadingLevel::H2 && self.heading.trim() == SHARED_LIBRARIES
    }

    /// Add `text` to the last sentence. White space after a full stop, a
    /// question mark or an exclamation mark starts a new sentence. The `Used by`
    /// sentence is different: it goes on to the end of its paragraph. A full
    /// stop can also end an abbreviation, and the names after it must not leave
    /// the list.
    fn push_prose(&mut self, text: &str) {
        for character in text.chars() {
            let Some(sentence) = self.sentences.last_mut() else {
                return;
            };
            if !character.is_whitespace() {
                sentence.text.push(character);
            } else if sentence.text.ends_with(['.', '?', '!']) && !sentence.is_used_by() {
                self.sentences.push(Sentence::default());
            } else if !sentence.text.is_empty() {
                sentence.text.push(' ');
            }
        }
    }

    /// Add the code span `name` to the last sentence.
    fn push_name(&mut self, name: Name) {
        if let Some(sentence) = self.sentences.last_mut() {
            sentence.text.push(CODE_SPAN);
            sentence.names.push(name);
        }
    }
}

/// One item of a top-level list.
struct Item {
    /// The line of the item.
    line: usize,
    /// The code span that the item starts with, when it starts with one.
    name: Option<Name>,
}

/// The character that stands for a code span in the text of a [`Sentence`], so
/// that the content of a code span is neither the start nor the end of one.
const CODE_SPAN: char = '`';

/// One sentence of a paragraph. The `Used by` sentence holds the rest of its
/// paragraph.
#[derive(Default)]
struct Sentence {
    /// The text, with [`CODE_SPAN`] in place of each code span.
    text: String,
    /// Each code span.
    names: Vec<Name>,
}

impl Sentence {
    /// True when the text starts with [`USED_BY`], thus its code spans are the
    /// names of the users.
    fn is_used_by(&self) -> bool {
        self.text.starts_with(USED_BY)
    }
}

/// The part of a [`Section`] that the scan reads at this moment.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// Nothing that the guard reads.
    Nothing,
    /// The text of the heading.
    Heading,
    /// The start of an item of a top-level list, before its first text.
    ItemStart,
    /// The text of a top-level paragraph.
    Paragraph,
}

/// The sections of `markdown`. The text before the first heading has no section.
fn sections(markdown: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut reading = Reading::Nothing;
    // The number of tags that are open around the event.
    let mut depth = 0_usize;
    for (event, range) in Parser::new(markdown).into_offset_iter() {
        let line = || line_at(markdown, range.start);
        if matches!(event, Event::End(_)) {
            depth = depth.saturating_sub(1);
        }
        let around = depth;
        if matches!(event, Event::Start(_)) {
            depth += 1;
        }

        if let Event::Start(Tag::Heading { level, .. }) = &event {
            reading = Reading::Heading;
            sections.push(Section {
                level: if around == 0 {
                    *level
                } else {
                    HeadingLevel::H6
                },
                line: line(),
                heading: String::new(),
                items: Vec::new(),
                sentences: Vec::new(),
            });
            continue;
        }
        let Some(section) = sections.last_mut() else {
            continue;
        };
        match event {
            Event::Start(Tag::Paragraph) if around == 0 => {
                section.sentences.push(Sentence::default());
                reading = Reading::Paragraph;
            }
            Event::Start(Tag::Item) if around == 1 => {
                section.items.push(Item {
                    line: line(),
                    name: None,
                });
                reading = Reading::ItemStart;
            }
            // A nested item, or the end of what the guard reads.
            Event::Start(Tag::Item)
            | Event::End(TagEnd::Heading(_) | TagEnd::Item | TagEnd::Paragraph) => {
                reading = Reading::Nothing;
            }
            Event::Text(text) => match reading {
                Reading::Nothing => {}
                Reading::Heading => section.heading.push_str(&text),
                Reading::ItemStart => reading = Reading::Nothing,
                Reading::Paragraph => section.push_prose(&text),
            },
            Event::Code(text) => {
                let name = Name {
                    line: line(),
                    text: text.into_string(),
                };
                match reading {
                    Reading::Nothing => {}
                    Reading::Heading => section.heading.push_str(&name.text),
                    Reading::ItemStart => {
                        reading = Reading::Nothing;
                        if let Some(item) = section.items.last_mut() {
                            item.name = Some(name);
                        }
                    }
                    Reading::Paragraph => section.push_name(name),
                }
            }
            Event::SoftBreak | Event::HardBreak if reading == Reading::Paragraph => {
                section.push_prose(" ");
            }
            _ => {}
        }
    }
    sections
}

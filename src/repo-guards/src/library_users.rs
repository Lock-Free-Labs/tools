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

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use thiserror::Error;

use crate::cargo::{array_field, optional_str, str_field, workspace_members, MetadataError};
use crate::tool_index::{line_at, README};

/// The words of a heading of `CLAUDE.md` before the name of the library.
const CURRENTLY_USING: &str = "Currently Using";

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
        "{document} has no {}: the guard finds no list, so it proves nothing. Restore the heading",
        document.heading_form()
    )]
    NoLists {
        /// The document with no list.
        document: Document,
    },
    /// The heading of a list does not name a member of the workspace.
    #[error(
        "{document}:{line}: the heading `{heading}` names the library `{library}`, and the workspace has no member of that name. Write {}, or remove the heading",
        document.heading_form()
    )]
    UnknownLibrary {
        /// The document that holds the heading.
        document: Document,
        /// The line of the heading.
        line: usize,
        /// The text of the heading.
        heading: String,
        /// What the guard read as the name of the library.
        library: String,
    },
    /// The heading of a library has no list that the guard can read.
    #[error(
        "{document}:{line}: the entry of `{library}` has no list of its users that the guard can read. Write {}",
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
pub fn audit(repo_root: &Path) -> Result<Report, LibraryUsersError> {
    let users = Users::read(repo_root)?;
    let mut report = Report {
        lists: Vec::new(),
        violations: Vec::new(),
    };
    let mut lists = claude_lists(&Document::Claude.read(repo_root)?);
    lists.extend(readme_lists(&Document::Readme.read(repo_root)?));
    for list in lists {
        list.compare(&users, &mut report.violations);
        report.lists.push((list.document, list.library));
    }
    Ok(report)
}

/// The users of each workspace member, for the lists of each document.
#[derive(Default)]
struct Users(BTreeMap<(Document, String), BTreeSet<String>>);

impl Users {
    /// Read the direct dependencies between the members of the workspace at
    /// `repo_root`.
    ///
    /// Cargo reports the package of a renamed dependency as its `name`, and it
    /// reports each target table. A dependency with no `path` is a package of a
    /// registry, which can have the name of a member.
    fn read(repo_root: &Path) -> Result<Self, MetadataError> {
        const DEPENDENCY: &str = "packages[].dependencies[]";
        let mut users = Self::default();
        for package in workspace_members(repo_root)? {
            let user = str_field(&package, "name", "packages[]")?;
            for dependency in array_field(&package, "dependencies", "packages[]")? {
                let library = str_field(dependency, "name", DEPENDENCY)?;
                let kind = optional_str(dependency, "kind", DEPENDENCY)?;
                if library == user || optional_str(dependency, "path", DEPENDENCY)?.is_none() {
                    continue;
                }
                for document in [Document::Claude, Document::Readme] {
                    if document.counts(kind.as_deref()) {
                        users
                            .0
                            .entry((document, library.to_owned()))
                            .or_default()
                            .insert(user.to_owned());
                    }
                }
            }
        }
        Ok(users)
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
    /// Push each disagreement between this list and `users` onto `found`.
    fn compare(&self, users: &Users, found: &mut Vec<Violation>) {
        let none = BTreeSet::new();
        let actual = users
            .0
            .get(&(self.document, self.library.clone()))
            .unwrap_or(&none);
        let listed: BTreeSet<&str> = self.names.iter().map(|name| name.text.as_str()).collect();
        for user in actual {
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
            if !actual.contains(&name.text) {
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

/// Each list of `markdown`, the text of `CLAUDE.md`.
fn claude_lists(markdown: &str) -> Vec<UserList> {
    let mut lists = Vec::new();
    for section in sections(markdown) {
        let Some((_, library)) = section.heading.split_once(CURRENTLY_USING) else {
            continue;
        };
        lists.push(UserList {
            document: Document::Claude,
            line: section.line,
            library: library.trim().to_owned(),
            names: section.items.into_iter().flatten().collect(),
        });
    }
    lists
}

/// Each list of `markdown`, the text of `README.md`.
fn readme_lists(markdown: &str) -> Vec<UserList> {
    sections(markdown)
        .into_iter()
        .skip_while(|section| !section.opens_shared_libraries())
        .skip(1)
        .take_while(|section| section.level > HeadingLevel::H2)
        .map(|section| UserList {
            document: Document::Readme,
            line: section.line,
            library: section.heading.trim().to_owned(),
            names: section
                .sentences
                .into_iter()
                .filter(|sentence| sentence.text.starts_with(USED_BY))
                .flat_map(|sentence| sentence.names)
                .collect(),
        })
        .collect()
}

/// A heading, with what the guard reads up to the next heading of any level.
struct Section {
    /// The level of the heading.
    level: HeadingLevel,
    /// The line of the heading.
    line: usize,
    /// The text of the heading, without its markup.
    heading: String,
    /// Each item of a top-level list. The name is the code span that the item
    /// starts with, and `None` means that the item does not start with one.
    items: Vec<Option<Name>>,
    /// Each sentence of each top-level paragraph.
    sentences: Vec<Sentence>,
}

impl Section {
    /// True for the heading that opens the entries of the libraries.
    fn opens_shared_libraries(&self) -> bool {
        self.level == HeadingLevel::H2 && self.heading.trim() == SHARED_LIBRARIES
    }

    /// Add `text` to the last sentence. White space after a full stop, a
    /// question mark or an exclamation mark starts a new sentence.
    fn push_prose(&mut self, text: &str) {
        for character in text.chars() {
            let Some(sentence) = self.sentences.last_mut() else {
                return;
            };
            if !character.is_whitespace() {
                sentence.text.push(character);
            } else if sentence.text.ends_with(['.', '?', '!']) {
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

/// The character that stands for a code span in the text of a [`Sentence`], so
/// that the content of a code span is neither the start nor the end of one.
const CODE_SPAN: char = '`';

/// One sentence of a paragraph.
#[derive(Default)]
struct Sentence {
    /// The text, with [`CODE_SPAN`] in place of each code span.
    text: String,
    /// Each code span.
    names: Vec<Name>,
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

        if let (Event::Start(Tag::Heading { level, .. }), 0) = (&event, around) {
            reading = Reading::Heading;
            sections.push(Section {
                level: *level,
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
                section.items.push(None);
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
                            *item = Some(name);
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

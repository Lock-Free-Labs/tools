//! Guard: only the crate `meminfo` reads a value out of the text of
//! `/proc/meminfo`.
//!
//! `drun` and `glance` each had a private parser of this file, and `dca` needed a
//! third. The crate `meminfo` holds the one parser. This guard refuses each new
//! copy, because a copy must name the file, a line of it, or a different reader.
//!
//! # The three rules
//!
//! [`audit`] refuses three forms in product code:
//!
//! 1. [`Form::File`] — a string, byte string or C string literal that holds the
//!    word `meminfo`, for example `"/proc/meminfo"`, `"cat /proc/meminfo"`, or the
//!    `"meminfo"` of a `join`. The word ends at each character that is not a
//!    letter, a digit, or `_`. A tool writes `meminfo::PATH` in its place.
//! 2. [`Form::Key`] — such a literal that is the name of a [`meminfo::Key`]. Spaces
//!    around the name and one `:` after it do not count.
//! 3. [`Form::Reader`] — the identifier `Meminfo`, which is the reader of the crate
//!    `procfs`.
//!
//! A literal such as `"Dirty"` with a different meaning is a finding too. That
//! failure is loud, and a different text removes it.
//!
//! # What is read
//!
//! The files are [`git_env_sweep::source_files`], the Rust that cargo compiles,
//! without the crate `meminfo` and without this file, which must name what it
//! refuses. Test code passes, because a test writes the text of a file as sample
//! data. Test code is a file in a `tests` directory, an item that only a test build
//! compiles, and a file that such an item declares. `test_code` holds the rule.
//!
//! The guard reads the value of a literal, after its escapes. `syn` leaves the body
//! of a macro call unparsed, thus the guard reads the tokens of a body that is not
//! a list of items. A comment is not a token, and the guard skips a doc comment, so
//! prose can name the file. A file that does not parse is a refusal, and not a
//! clean report.
//!
//! # What this guard does not prove
//!
//! - A name that `concat!` or other code joins from parts.
//! - A parser that reads the file through `meminfo::PATH`, for a line that has no
//!   [`meminfo::Key`]. Add the key to the crate instead.
//! - A different source of the same values, for example the crate `sysinfo`, which
//!   reads the file on Linux.

use std::fmt;
use std::path::{Path, PathBuf};

use meminfo::Key;
use proc_macro2::{Ident, Span, TokenStream, TokenTree};
use syn::visit::{self, Visit};
use syn::{Attribute, Item, Lit, Meta};
use thiserror::Error;

use crate::git_env_sweep::{self, GitEnvSweepError};
use crate::sparkline_wall::is_doc;
use crate::{test_code, workspace_lints};

/// The files that the guard does not read, relative to the repository root: the
/// crate with the one parser, and this file.
const OWNERS: [&str; 2] = ["src/meminfo", "src/repo-guards/src/meminfo_wall.rs"];

/// The name of a directory whose files are test code.
const TESTS: &str = "tests";

/// The word that names the file.
const FILE_WORD: &str = "meminfo";

/// The type of the crate `procfs` that reads the file.
const READER: &str = "Meminfo";

/// The set of files, or one file of it, could not be read.
///
/// The error is a refusal, because "no copy" and "nothing was read" look the same
/// in a log of CI.
#[derive(Debug, Error)]
pub enum MeminfoWallError {
    /// The set of source files could not be found, or a file could not be read or
    /// parsed.
    #[error("cannot look for readers of /proc/meminfo: {0}")]
    Source(#[from] GitEnvSweepError),
}

/// What a finding names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Form {
    /// The file, in a literal.
    File,
    /// A line of the file, in a literal.
    Key,
    /// The reader of the crate `procfs`.
    Reader,
}

impl fmt::Display for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::File => "a literal that names the file `meminfo`",
            Self::Key => "a literal that names a line of the file",
            Self::Reader => "the reader `Meminfo` of the crate `procfs`",
        })
    }
}

/// One place outside the crate `meminfo` that reads the file by itself.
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

    /// The line where the literal or the identifier starts.
    #[must_use]
    pub fn line(&self) -> usize {
        self.line
    }

    /// What the finding names.
    #[must_use]
    pub fn form(&self) -> Form {
        self.form
    }
}

/// The verdict of one audit: what was read, and what it found.
#[derive(Debug, Clone)]
pub struct Report {
    files: Vec<PathBuf>,
    offenders: Vec<Offender>,
}

impl Report {
    /// True when no product code reads the file by itself.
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
        write!(f, "Read {} Rust source files; ", self.files.len())?;
        if self.offenders.is_empty() {
            return write!(f, "none reads `/proc/meminfo` outside the crate `meminfo`.");
        }
        writeln!(
            f,
            "{} places read `/proc/meminfo` outside the crate `meminfo`.",
            self.offenders.len()
        )?;
        writeln!(
            f,
            "Name the file with `meminfo::PATH`, and read a value with `meminfo::kib` and a \
             `meminfo::Key`. If the crate has no key for the line, add the key to it. If a \
             literal has a different meaning, write a different text."
        )?;
        for Offender { path, line, form } in &self.offenders {
            write!(f, "\n{}:{line}: {form}", path.display())?;
        }
        Ok(())
    }
}

/// Read each Rust source file of the workspace at `repo_root` outside the crate
/// `meminfo`, and report each place in product code that reads `/proc/meminfo` by
/// itself.
///
/// # Errors
///
/// Returns [`MeminfoWallError`] when the set of files cannot be read, or when a file
/// cannot be read or parsed.
pub fn audit(repo_root: &Path) -> Result<Report, MeminfoWallError> {
    let mut files = git_env_sweep::source_files(repo_root)?;
    files.retain(|file| !OWNERS.iter().any(|owner| file.starts_with(owner)));

    let mut offenders = Vec::new();
    for member in workspace_lints::members(repo_root).map_err(GitEnvSweepError::from)? {
        let member = member.strip_prefix(repo_root).unwrap_or(&member);
        let trees = files
            .iter()
            .filter(|file| file.starts_with(member))
            .map(|file| Ok((file.clone(), git_env_sweep::tree_of(&repo_root.join(file))?)))
            .collect::<Result<Vec<_>, GitEnvSweepError>>()?;
        let test_only = test_code::test_only_files(repo_root, &trees)?;
        for (path, tree) in &trees {
            if test_only.contains(path) || path.iter().any(|part| part == TESTS) {
                continue;
            }
            let mut walk = Walk::default();
            walk.visit_file(tree);
            offenders.extend(walk.found.into_iter().map(|(line, form)| Offender {
                path: path.clone(),
                line,
                form,
            }));
        }
    }
    offenders.sort_by(|a, b| (&a.path, a.line, a.form).cmp(&(&b.path, b.line, b.form)));
    Ok(Report { files, offenders })
}

/// The walk of the product code of one file.
#[derive(Default)]
struct Walk {
    /// The line and the form of each finding.
    found: Vec<(usize, Form)>,
}

impl Walk {
    /// Adds a finding that starts at `span`.
    fn add(&mut self, span: Span, form: Form) {
        self.found.push((span.start().line, form));
    }

    /// Reads one literal.
    fn literal(&mut self, literal: &Lit) {
        let text = match literal {
            Lit::Str(text) => text.value(),
            Lit::ByteStr(bytes) => String::from_utf8_lossy(&bytes.value()).into_owned(),
            Lit::CStr(text) => text.value().to_string_lossy().into_owned(),
            _ => return,
        };
        if names_the_file(&text) {
            self.add(literal.span(), Form::File);
        } else if is_a_key(&text) {
            self.add(literal.span(), Form::Key);
        }
    }

    /// Reads one identifier.
    fn identifier(&mut self, identifier: &Ident) {
        if identifier == READER {
            self.add(identifier.span(), Form::Reader);
        }
    }

    /// Reads the tokens of a macro call or of an attribute, which `syn` leaves
    /// unparsed.
    fn tokens(&mut self, tokens: TokenStream) {
        // True after the `#` or the `#!` of an attribute.
        let mut attribute = false;
        for tree in tokens {
            let after_hash = std::mem::take(&mut attribute);
            match tree {
                TokenTree::Punct(punct) => {
                    attribute = punct.as_char() == '#' || (after_hash && punct.as_char() == '!');
                }
                TokenTree::Group(group) if after_hash && is_doc(&group) => {}
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Literal(literal) => self.literal(&Lit::new(literal)),
                TokenTree::Ident(identifier) => self.identifier(&identifier),
            }
        }
    }
}

impl<'ast> Visit<'ast> for Walk {
    fn visit_item(&mut self, node: &'ast Item) {
        if !test_code::is_test_only(test_code::attributes_of(node)) {
            visit::visit_item(self, node);
        }
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        if !test_code::is_test_only(&node.attrs) {
            visit::visit_impl_item_fn(self, node);
        }
    }

    fn visit_ident(&mut self, node: &'ast Ident) {
        self.identifier(node);
    }

    fn visit_lit(&mut self, node: &'ast Lit) {
        self.literal(node);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        // The body of `thread_local!` is a list of items.
        if let Ok(items) = syn::parse2::<syn::File>(node.tokens.clone()) {
            self.visit_file(&items);
        } else {
            self.tokens(node.tokens.clone());
        }
    }

    fn visit_attribute(&mut self, node: &'ast Attribute) {
        // A doc comment is prose.
        if node.path().is_ident("doc") {
            return;
        }
        match &node.meta {
            Meta::List(list) => self.tokens(list.tokens.clone()),
            meta => visit::visit_meta(self, meta),
        }
    }
}

/// Tells if `text` holds the word that names the file.
fn names_the_file(text: &str) -> bool {
    text.split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .any(|word| word == FILE_WORD)
}

/// Tells if `text` is the name of a [`Key`]. Spaces around the name and one `:`
/// after it do not count.
fn is_a_key(text: &str) -> bool {
    let text = text.trim();
    let name = text.strip_suffix(':').unwrap_or(text);
    Key::ALL.into_iter().any(|key| key.name() == name)
}

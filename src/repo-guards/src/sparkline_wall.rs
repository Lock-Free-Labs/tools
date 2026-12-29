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

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};
use syn::visit::{self, Visit};
use syn::{Attribute, Item, Lit, MacroDelimiter, Meta};
use thiserror::Error;

use crate::git_env_sweep::{self, GitEnvSweepError};
use crate::test_code;
use crate::workspace_lints;

/// The directory of the one crate that holds the table.
const OWNER: &str = "src/sparkline";

/// The name of a directory whose files are test code.
const TESTS: &str = "tests";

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

impl fmt::Display for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Array => "an array of glyphs",
            Self::Constant => "a constant with a string of glyphs",
            Self::Text => "a string of glyphs in product code",
        })
    }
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
        write!(f, "Read {} Rust source files; ", self.files.len())?;
        if self.offenders.is_empty() {
            return write!(f, "no glyph table is outside the crate `sparkline`.");
        }
        writeln!(
            f,
            "{} glyph tables are outside the crate `sparkline`.",
            self.offenders.len()
        )?;
        writeln!(
            f,
            "A second table and its scale draw the same series differently in two tools."
        )?;
        writeln!(
            f,
            "Take the glyphs from `sparkline::GLYPHS` and the scale from `sparkline::Scale`. In \
             a test, write an expected row in a function or a `let`, and not in a constant."
        )?;
        for Offender { path, line, form } in &self.offenders {
            write!(f, "\n{}:{line}: {form}", path.display())?;
        }
        Ok(())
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
            let in_tests = path.iter().any(|part| part == TESTS);
            let mut walk = Walk {
                in_test: in_tests || test_only.contains(path),
                ..Walk::default()
            };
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

/// The walk of one file.
#[derive(Default)]
struct Walk {
    /// True inside code that only a test build compiles.
    in_test: bool,
    /// True inside a `const` or a `static`.
    in_constant: bool,
    /// The count of the `char` literals that are glyphs, up to this point. An
    /// array reads how much its elements add.
    glyphs: usize,
    /// The line and the form of each table.
    found: Vec<(usize, Form)>,
}

impl Walk {
    /// Runs `walk` for an item with `attributes`.
    fn item(&mut self, attributes: &[Attribute], walk: impl FnOnce(&mut Self)) {
        let outside = self.in_test;
        self.in_test |= test_code::is_test_only(attributes);
        walk(self);
        self.in_test = outside;
    }

    /// Runs `walk` for the value of a constant.
    fn constant(&mut self, walk: impl FnOnce(&mut Self)) {
        let outside = std::mem::replace(&mut self.in_constant, true);
        walk(self);
        self.in_constant = outside;
    }

    /// Runs `walk` for the elements of an array that starts on `line`.
    fn array(&mut self, line: usize, walk: impl FnOnce(&mut Self)) {
        let before = self.glyphs;
        walk(self);
        if self.glyphs - before >= MINIMUM {
            self.found.push((line, Form::Array));
            // An array around this one does not report the same glyphs again.
            self.glyphs = before;
        }
    }

    /// Reads one literal.
    fn literal(&mut self, literal: &Lit) {
        let text = match literal {
            Lit::Char(glyph) => {
                self.glyphs += usize::from(is_glyph(glyph.value()));
                return;
            }
            Lit::Str(text) => text.value(),
            Lit::ByteStr(bytes) => String::from_utf8_lossy(&bytes.value()).into_owned(),
            Lit::CStr(text) => text.value().to_string_lossy().into_owned(),
            _ => return,
        };
        let different: BTreeSet<char> = text.chars().filter(|glyph| is_glyph(*glyph)).collect();
        if different.len() < MINIMUM {
            return;
        }
        let form = match (self.in_constant, self.in_test) {
            (true, _) => Form::Constant,
            (false, false) => Form::Text,
            (false, true) => return,
        };
        self.found.push((literal.span().start().line, form));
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
                TokenTree::Group(group) if group.delimiter() == Delimiter::Bracket => {
                    let line = group.span_open().start().line;
                    self.array(line, |walk| walk.tokens(group.stream()));
                }
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Literal(literal) => self.literal(&Lit::new(literal)),
                TokenTree::Ident(_) => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for Walk {
    fn visit_item(&mut self, node: &'ast Item) {
        self.item(attributes_of(node), |walk| visit::visit_item(walk, node));
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.item(&node.attrs, |walk| visit::visit_impl_item_fn(walk, node));
    }

    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        self.constant(|walk| visit::visit_item_const(walk, node));
    }

    fn visit_item_static(&mut self, node: &'ast syn::ItemStatic) {
        self.constant(|walk| visit::visit_item_static(walk, node));
    }

    fn visit_impl_item_const(&mut self, node: &'ast syn::ImplItemConst) {
        self.constant(|walk| visit::visit_impl_item_const(walk, node));
    }

    fn visit_trait_item_const(&mut self, node: &'ast syn::TraitItemConst) {
        self.constant(|walk| visit::visit_trait_item_const(walk, node));
    }

    fn visit_expr_array(&mut self, node: &'ast syn::ExprArray) {
        let line = node.bracket_token.span.open().start().line;
        self.array(line, |walk| visit::visit_expr_array(walk, node));
    }

    fn visit_lit(&mut self, node: &'ast Lit) {
        self.literal(node);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        // The body of `thread_local!` is a list of items.
        if let Ok(items) = syn::parse2::<syn::File>(node.tokens.clone()) {
            self.visit_file(&items);
        } else if matches!(node.delimiter, MacroDelimiter::Bracket(_)) || node.path.is_ident("vec")
        {
            let line = node.bang_token.span.start().line;
            self.array(line, |walk| walk.tokens(node.tokens.clone()));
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

/// Tells if `character` is a block glyph that a sparkline draws with, `█`
/// included.
fn is_glyph(character: char) -> bool {
    ('\u{2581}'..='\u{2588}').contains(&character)
}

/// Tells if the group after a `#` is the group of a doc comment.
fn is_doc(group: &Group) -> bool {
    matches!(
        group.stream().into_iter().next(),
        Some(TokenTree::Ident(name)) if name == "doc"
    )
}

/// The attributes of `item`.
fn attributes_of(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        // No other item holds a literal.
        _ => &[],
    }
}

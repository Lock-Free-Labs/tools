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
//! [`Report::unused_exemptions`]. The list is empty now.

use std::fmt;
use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};
use syn::parse::{ParseStream, Parser as _};
use syn::visit::{self, Visit};
use syn::{FnArg, GenericArgument, Macro, PathArguments, PathSegment, ReturnType, Signature, Type};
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
pub const EXEMPTIONS: &[Exemption] = &[];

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
    exemptions: &'static [Exemption],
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

    /// The entries of the exemption list that matched no function.
    #[must_use]
    pub fn unused_exemptions(&self) -> Vec<&'static Exemption> {
        self.exemptions
            .iter()
            .filter(|exemption| !self.applied.contains(exemption))
            .collect()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Read {} Rust source files; ", self.files.len())?;
        if self.offenders.is_empty() {
            return write!(f, "none reads a duration from text by itself.");
        }
        writeln!(
            f,
            "functions that read a duration from text by themselves: {}.",
            self.offenders.len()
        )?;
        writeln!(
            f,
            "A second parser accepts different units and gives different messages."
        )?;
        writeln!(
            f,
            "Call `durations::parse` for a whole number and a unit, or \
             `durations::parse_seconds` for a decimal number of seconds. If the function reads a \
             different grammar, add an entry with its reason to \
             `repo_guards::duration_wall::EXEMPTIONS`."
        )?;
        for Offender {
            path,
            line,
            function,
        } in &self.offenders
        {
            write!(f, "\n{}:{line}: {function}", path.display())?;
        }
        Ok(())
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
    audit_with(repo_root, EXEMPTIONS)
}

/// Do [`audit`] with `exemptions` in the place of [`EXEMPTIONS`].
///
/// The tests of the guard use it, thus they can do a test of an exemption while
/// the list of the workspace is empty.
///
/// # Errors
///
/// Returns [`DurationWallError`] for the same causes as [`audit`].
pub fn audit_with(
    repo_root: &Path,
    exemptions: &'static [Exemption],
) -> Result<Report, DurationWallError> {
    let mut files = git_env_sweep::source_files(repo_root)?;
    files.retain(|file| !file.starts_with(OWNER));

    let mut offenders = Vec::new();
    let mut applied = Vec::new();
    for file in &files {
        let key = file.to_string_lossy().replace('\\', "/");
        let mut walk = Walk::default();
        walk.visit_file(&git_env_sweep::tree_of(&repo_root.join(file))?);
        for (line, function) in walk.found {
            match exemptions.iter().find(|exemption| {
                exemption.file == key
                    && exemption.function == function
                    && !applied.contains(exemption)
            }) {
                Some(exemption) => applied.push(exemption),
                None => offenders.push(Offender {
                    path: file.clone(),
                    line,
                    function,
                }),
            }
        }
    }
    Ok(Report {
        files,
        offenders,
        applied,
        exemptions,
    })
}

/// The walk of one file, in the order of the source.
#[derive(Default)]
struct Walk {
    /// The line and the name of each parser.
    found: Vec<(usize, String)>,
}

impl Walk {
    /// Looks for functions in the tokens of a macro call, which `syn` leaves
    /// unparsed.
    ///
    /// A text after a `fn` that is not a signature is a function pointer or a part
    /// of the syntax of the macro, thus the walk goes past it.
    fn tokens(&mut self, tokens: TokenStream) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        for (index, tree) in trees.iter().enumerate() {
            match tree {
                TokenTree::Ident(keyword) if keyword == "fn" => {
                    let rest = trees.iter().skip(index).cloned().collect();
                    if let Ok(signature) = signature_at_the_start.parse2(rest) {
                        self.visit_signature(&signature);
                    }
                }
                TokenTree::Group(group) => self.tokens(group.stream()),
                _ => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for Walk {
    fn visit_signature(&mut self, node: &'ast Signature) {
        if reads_a_duration(node) {
            let name = &node.ident;
            self.found
                .push((name.span().start().line, name.to_string()));
        }
        visit::visit_signature(self, node);
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        self.tokens(node.tokens.clone());
    }
}

/// Parses the signature at the start of `input`, and drops the tokens after it.
fn signature_at_the_start(input: ParseStream<'_>) -> syn::Result<Signature> {
    let signature = input.parse()?;
    input.parse::<TokenStream>()?;
    Ok(signature)
}

/// Tells if a function with `signature` has one parameter of the type `&str` and
/// returns `Result<Duration, _>` or `Option<Duration>`. A `self` does not count.
fn reads_a_duration(signature: &Signature) -> bool {
    let mut parameters = signature.inputs.iter().filter_map(|input| match input {
        FnArg::Typed(parameter) => Some(&*parameter.ty),
        FnArg::Receiver(_) => None,
    });
    let (Some(text), None) = (parameters.next(), parameters.next()) else {
        return false;
    };
    let ReturnType::Type(_, output) = &signature.output else {
        return false;
    };
    is_text(text) && is_fallible_duration(output)
}

/// Tells if `kind` is `&str`.
fn is_text(kind: &Type) -> bool {
    match bare(kind) {
        Type::Reference(reference) if reference.mutability.is_none() => {
            last_segment(&reference.elem).is_some_and(|segment| segment.ident == "str")
        }
        _ => false,
    }
}

/// Tells if `kind` is a `Result` or an `Option` whose first type is a `Duration`.
fn is_fallible_duration(kind: &Type) -> bool {
    let Some(segment) = last_segment(kind) else {
        return false;
    };
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return false;
    };
    let first = arguments.args.iter().find_map(|argument| match argument {
        GenericArgument::Type(kind) => Some(kind),
        _ => None,
    });
    (segment.ident == "Result" || segment.ident == "Option")
        && first
            .and_then(last_segment)
            .is_some_and(|segment| segment.ident == "Duration")
}

/// The last part of the path that names `kind`, or `None` for a type that is not a
/// path.
fn last_segment(kind: &Type) -> Option<&PathSegment> {
    match bare(kind) {
        Type::Path(named) => named.path.segments.last(),
        _ => None,
    }
}

/// The type inside the parentheses of `kind`.
fn bare(kind: &Type) -> &Type {
    match kind {
        Type::Paren(inner) => bare(&inner.elem),
        Type::Group(inner) => bare(&inner.elem),
        _ => kind,
    }
}

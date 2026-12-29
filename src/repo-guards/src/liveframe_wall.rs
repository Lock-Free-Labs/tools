//! Guard: only `liveframe` paints a text frame over a screen that a tool owns.
//!
//! `gsw` and `seescc` each held a copy of the same paint: go home, clear the whole
//! screen, and write the frame. The crate `liveframe` holds the one paint, and it
//! also skips a frame that did not change. This guard refuses each new copy.
//!
//! # The rule
//!
//! No function outside `liveframe` and `altscreen` holds both of these calls, in
//! any order:
//!
//! - `MoveTo(0, 0)`, which moves the cursor home.
//! - `Clear(ClearType::All)`, which clears the whole screen.
//!
//! The guard reads the name of the call and its arguments. Thus a short path and a
//! full path are the same call, and so are an argument of `execute!` or `queue!`,
//! an argument of the method `queue`, and the receiver of `write_ansi`. One of the
//! two calls alone is clean. Code outside each function counts as one function,
//! thus the guard also sees the body of a `macro_rules!`.
//!
//! `altscreen` clears the screen when a tool enters it. That is a different job,
//! thus the guard does not read the files of that crate.
//!
//! # Parse to fail closed, then match over tokens
//!
//! [`git_env_sweep`] gives the set of files, which is the Rust that cargo
//! compiles, and it gives the tokens of each file after a parse. A file that does
//! not parse is a refusal. The verdict comes from the tokens, because [`syn`] does
//! not parse the body of a macro, and most of these calls are arguments of a macro.
//! A comment is no token, and a string is one token, thus prose is not a finding.
//!
//! # The limits
//!
//! The guard does not see these forms:
//!
//! - The two calls in two functions, where a third function calls both.
//! - An escape sequence in a string, for example `"\x1b[H\x1b[2J"`.
//! - A `use … as` rename of `MoveTo` or `Clear`, and a coordinate in a constant.
//! - A different command with the same effect, for example `MoveToRow(0)`.

use std::fmt;
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use thiserror::Error;

use crate::git_env_sweep::{self, GitEnvSweepError};

/// The crates whose files the guard does not read, relative to the repository
/// root: the one paint, and the entrance to the alternate screen.
const OWNERS: [&str; 2] = ["src/liveframe", "src/altscreen"];

/// The name that a finding outside each function gets.
const NO_FUNCTION: &str = "(no function)";

/// One function that clears the screen and goes home for a different job.
///
/// The key has the function too, thus a new paint in an exempt file is a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exemption {
    /// The file, relative to the repository root, with `/` separators.
    pub file: &'static str,
    /// The name of the function.
    pub function: &'static str,
    /// Why the function does not use `liveframe`.
    pub reason: &'static str,
}

/// Each function that clears the screen and goes home for a different job.
///
/// An entry excuses one function. An entry that matches nothing is reported by
/// [`Report::unused_exemptions`].
pub const EXEMPTIONS: [Exemption; 2] = [
    Exemption {
        file: "src/krt/src/live.rs",
        function: "paint",
        reason: "the live view of krt writes the images of `--graphics` in the same write as its \
                 text, and it removes the old images first",
    },
    Exemption {
        file: "src/beta/src/player.rs",
        function: "draw",
        reason: "beta play goes back in a recording: it clears the screen, and then it writes the \
                 bytes of the recording again, which are not a text frame",
    },
];

/// The set of files, or one file of it, could not be read.
///
/// The error is a refusal, because "no such paint" and "nothing was read" look the
/// same in a log of CI.
#[derive(Debug, Error)]
pub enum LiveframeWallError {
    /// The set of source files could not be found, or a file could not be read or
    /// parsed.
    #[error("cannot look for the paint of a live frame: {0}")]
    Source(#[from] GitEnvSweepError),
}

/// One function that paints a live frame by itself.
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

    /// The line of the call that completes the pair.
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

impl fmt::Display for Offender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: {}",
            self.path.display(),
            self.line,
            self.function
        )
    }
}

/// The verdict of one audit.
#[derive(Debug, Clone)]
pub struct Report {
    /// Each file that the audit read, relative to the repository root, sorted.
    files: Vec<PathBuf>,
    /// The findings, in the order of their files and lines.
    offenders: Vec<Offender>,
    /// The exemptions that matched a function.
    applied: Vec<&'static Exemption>,
}

impl Report {
    /// True when no function paints a live frame by itself.
    ///
    /// An exemption with no match is a fact about the list and not about the
    /// source, thus [`unused_exemptions`](Self::unused_exemptions) reports it.
    #[must_use]
    pub fn is_compliant(&self) -> bool {
        self.offenders.is_empty()
    }

    /// The findings, in the order of their files and lines.
    #[must_use]
    pub fn offenders(&self) -> &[Offender] {
        &self.offenders
    }

    /// Each file that the audit read, relative to the repository root, sorted. The
    /// files of `liveframe` and `altscreen` are not in it.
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
        write!(f, "Read {} Rust source files; ", self.files.len())?;
        if self.offenders.is_empty() {
            return write!(f, "none paints a live frame outside the crate `liveframe`.");
        }
        writeln!(
            f,
            "{} functions paint a live frame outside the crate `liveframe`.",
            self.offenders.len()
        )?;
        writeln!(
            f,
            "Each one holds `MoveTo(0, 0)` and `Clear(ClearType::All)`, which is a copy of the \
             paint of `gsw` and `seescc`."
        )?;
        writeln!(
            f,
            "Paint with `liveframe::Painter::paint`, which also skips a frame that did not \
             change. If the function does a different job, add an entry with its reason to \
             `repo_guards::liveframe_wall::EXEMPTIONS`, and a line to `## Live Frames` of \
             CLAUDE.md."
        )?;
        for offender in &self.offenders {
            write!(f, "\n{offender}")?;
        }
        Ok(())
    }
}

/// Read each Rust source file of the workspace at `repo_root`, but not those of
/// `liveframe` and `altscreen`, and report each function that paints a live frame.
///
/// # Errors
///
/// Returns [`LiveframeWallError`] when the set of files cannot be read, or when a
/// file cannot be read or parsed.
pub fn audit(repo_root: &Path) -> Result<Report, LiveframeWallError> {
    let mut files = git_env_sweep::source_files(repo_root)?;
    files.retain(|file| !OWNERS.iter().any(|owner| file.starts_with(owner)));

    let mut offenders = Vec::new();
    let mut applied = Vec::new();
    for file in &files {
        let key = file.to_string_lossy().replace('\\', "/");
        for (line, function) in paints_in(git_env_sweep::tokens_of(&repo_root.join(file))?) {
            match EXEMPTIONS.iter().find(|exemption| {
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
    })
}

/// The functions of `tokens` that hold the two calls, sorted by line. Each one has
/// the line of the call that completes the pair, and its name.
fn paints_in(tokens: TokenStream) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut outside = Calls::default();
    collect(tokens, &mut outside, &mut found);
    found.extend(outside.pair(NO_FUNCTION));
    found.sort();
    found
}

/// The lines of the two calls that one function holds.
#[derive(Default)]
struct Calls {
    /// The line of the first `MoveTo(0, 0)`.
    home: Option<usize>,
    /// The line of the first `Clear(ClearType::All)`.
    clear: Option<usize>,
}

impl Calls {
    /// The finding for `function`, when it holds both calls.
    fn pair(&self, function: &str) -> Option<(usize, String)> {
        Some((self.home?.max(self.clear?), function.to_owned()))
    }
}

/// Walk `tokens`, and put the calls that are outside each inner function into
/// `calls`. Add each inner function that holds both calls to `found`.
///
/// A block, a closure, and the body of a macro belong to the function around them.
fn collect(tokens: TokenStream, calls: &mut Calls, found: &mut Vec<(usize, String)>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut next_function: Option<String> = None;

    for (index, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Ident(keyword) if keyword == "fn" => {
                if let Some(TokenTree::Ident(name)) = trees.get(index.saturating_add(1)) {
                    next_function = Some(name.to_string());
                }
            }
            TokenTree::Group(group) => {
                if group.delimiter() == Delimiter::Brace {
                    if let Some(name) = next_function.take() {
                        let mut inner = Calls::default();
                        collect(group.stream(), &mut inner, found);
                        found.extend(inner.pair(&name));
                        continue;
                    }
                }
                let callee = index.checked_sub(1).and_then(|before| trees.get(before));
                if let (Some(TokenTree::Ident(callee)), Delimiter::Parenthesis) =
                    (callee, group.delimiter())
                {
                    let line = callee.span().start().line;
                    if callee == "MoveTo" && is_origin(group.stream()) {
                        calls.home.get_or_insert(line);
                    } else if callee == "Clear" && is_all(group.stream()) {
                        calls.clear.get_or_insert(line);
                    }
                }
                collect(group.stream(), calls, found);
            }
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// The tokens of the arguments of a call, without the commas.
fn arguments(tokens: TokenStream) -> Vec<TokenTree> {
    tokens
        .into_iter()
        .filter(|tree| !matches!(tree, TokenTree::Punct(mark) if mark.as_char() == ','))
        .collect()
}

/// Tells if the arguments of a `MoveTo` are two literals with the value 0.
fn is_origin(tokens: TokenStream) -> bool {
    let is_zero = |tree: &TokenTree| {
        matches!(
            tree,
            TokenTree::Literal(literal) if matches!(
                syn::Lit::new(literal.clone()),
                syn::Lit::Int(number) if number.base10_digits() == "0"
            )
        )
    };
    matches!(arguments(tokens).as_slice(), [column, row] if is_zero(column) && is_zero(row))
}

/// Tells if the argument of a `Clear` is the variant `All`, with each path or with
/// no path.
fn is_all(tokens: TokenStream) -> bool {
    matches!(arguments(tokens).last(), Some(TokenTree::Ident(variant)) if variant == "All")
}

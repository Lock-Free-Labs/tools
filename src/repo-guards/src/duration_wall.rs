//! Guard: no source file of this workspace reads or writes a duration by itself.
//!
//! Eight tools each had a function that read a duration from text. The units that
//! they accepted did not agree: `2d` was an error for `seescc` and `krt`, and
//! `500ms` was an error for `ha`. Four tools each had a function that wrote an
//! elapsed time, and the texts did not agree: `2h 05m` in `ha`, and `2h 5m` in
//! `spv`. The crate `durations` holds the two grammars and the two writers. This
//! guard refuses each new parser and each new writer.
//!
//! # The rules
//!
//! [`audit`] refuses a function or a method that obeys one of these rules:
//!
//! 1. **A parser**: it has one parameter of the type `&str`, and it returns
//!    `Result<Duration, _>` or `Option<Duration>`.
//! 2. **A writer by its types**: it has one parameter of the type `Duration` or
//!    `&Duration`, and it returns `String` or `Option<String>`.
//! 3. **A writer by its name**: its name starts with `format_`, and it has one of
//!    the words of [`WRITER_WORDS`] between its underscores. The types do not
//!    matter, because a copy can take a number of seconds. A function with no
//!    parameter and no `self` passes, because it has no duration to write. The
//!    tests of a writer have that form.
//!
//! These facts apply to each rule:
//!
//! - The rule reads the last part of each path. Thus `std::time::Duration`,
//!   `chrono::Duration`, and `anyhow::Result<Duration>` are the same as the short
//!   names.
//! - In the rules 1 and 2, a `self` is not a parameter. Thus a method is a parser
//!   or a writer too.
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
//! - A writer that takes a number and has a different name, for example `left_cell`
//!   of `lg`, and a writer that takes a `Duration` and a second parameter.
//! - A writer that gives a different type, for example a `Cow<str>`, or that writes
//!   into a buffer or a formatter.
//! - A closure, and code that reads or writes with no function of its own.
//! - A `Duration` with a different name, through `use … as` or a type alias, and a
//!   `Duration` that is deeper in a type, for example `Option<Duration>` as a
//!   parameter, or `Result<Option<Duration>, _>` as a result.
//!   `jiff::SignedDuration` is such a different name.
//! - A function in a macro whose signature does not parse, for example with a
//!   `$name` of `macro_rules!`.
//!
//! # Exemptions
//!
//! [`EXEMPTIONS`] is keyed on the file and the function, and one entry excuses one
//! function. An entry that matches nothing is reported by
//! [`Report::unused_exemptions`]. Each entry of today is a writer of a different
//! form.

use std::fmt;
use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};
use syn::parse::{ParseStream, Parser as _};
use syn::visit::{self, Visit};
use syn::{FnArg, GenericArgument, Macro, PathArguments, PathSegment, ReturnType, Signature, Type};
use thiserror::Error;

use crate::git_env_sweep::{self, GitEnvSweepError};

/// The directory of the one crate that reads and writes a duration.
const OWNER: &str = "src/durations";

/// The start of the name of a function that writes a text.
const WRITER_PREFIX: &str = "format_";

/// The words that say that a function with the prefix `format_` writes a duration.
/// Each one is a whole word between underscores, thus `format_percentage` passes.
pub const WRITER_WORDS: [&str; 4] = ["elapsed", "duration", "age", "uptime"];

/// One function that reads or writes a duration in a form that `durations` does not
/// hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exemption {
    /// The file, relative to the repository root, with `/` separators.
    pub file: &'static str,
    /// The name of the function.
    pub function: &'static str,
    /// Why the function does not call `durations`.
    pub reason: &'static str,
}

/// Each function that reads or writes a duration in a form of its own.
///
/// An entry that matches nothing is reported by [`Report::unused_exemptions`].
pub const EXEMPTIONS: &[Exemption] = &[
    Exemption {
        file: "src/faulte/src/render.rs",
        function: "seconds",
        reason: "seconds with one decimal, for the measured window of a sample (`4.0 s`)",
    },
    Exemption {
        file: "src/gitrdun/src/ollama.rs",
        function: "format_duration",
        reason: "the largest unit only, as a word for the prompt of a model (`3 days`)",
    },
    Exemption {
        file: "src/gitscratch/src/console/progress.rs",
        function: "clock",
        reason: "a clock with colons that counts each second (`1:02:05`)",
    },
    Exemption {
        file: "src/gr8/src/main.rs",
        function: "format_duration_seconds",
        reason: "three units (`1h 23m 45s`)",
    },
    Exemption {
        file: "src/gsw/src/age.rs",
        function: "format_age_detailed",
        reason: "years and months, no space, and a column of its own width (`5y6mo`)",
    },
    Exemption {
        file: "src/nle/src/format.rs",
        function: "format_duration",
        reason: "tenths of a second (`1m 0.0s`)",
    },
    Exemption {
        file: "src/nle/src/format.rs",
        function: "format_positive_duration",
        reason: "tenths of a second, and words for less than one tenth (`less than 0.1s`)",
    },
    Exemption {
        file: "src/popstop/src/message.rs",
        function: "did_not_close_within",
        reason: "a full message that holds the time as a count of seconds",
    },
    Exemption {
        file: "src/popstop/src/message.rs",
        function: "seconds_text",
        reason: "a count of seconds as words, in a sentence (`1 second`)",
    },
    Exemption {
        file: "src/prcp/src/main.rs",
        function: "format_duration",
        reason: "parts of a second (`1.23s`, `45.6ms`)",
    },
    Exemption {
        file: "src/prgz/src/lib.rs",
        function: "format_duration",
        reason: "parts of a second, in the form of a locale",
    },
    Exemption {
        file: "src/ufa/src/commands/devices.rs",
        function: "format_uptime",
        reason: "three units with no seconds, and a mark for no data (`3d 4h 5m`)",
    },
    Exemption {
        file: "src/wn/src/envelope.rs",
        function: "elapsed",
        reason: "tenths of a second below one minute, and three units (`1h 2m 3s`)",
    },
    Exemption {
        file: "src/wn/src/progress.rs",
        function: "spelled",
        reason: "three units and no space, for a line that changes each second (`1h2m3s`)",
    },
];

/// The set of files, or one file of it, could not be read.
///
/// The error is a refusal, because "no finding" and "nothing was read" look the
/// same in a log of CI.
#[derive(Debug, Error)]
pub enum DurationWallError {
    /// The set of source files could not be found, or a file could not be read or
    /// parsed.
    #[error("cannot look for functions that read or write a duration: {0}")]
    Source(#[from] GitEnvSweepError),
}

/// What a function does with a duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    /// It reads a duration from text.
    Read,
    /// It writes a duration as text.
    Write,
}

impl Job {
    /// Each job, in the order of the parts of a report.
    const ALL: [Self; 2] = [Self::Read, Self::Write];

    /// What the functions of a report do, why that is a defect, and what to do.
    fn explanation(self) -> [&'static str; 3] {
        match self {
            Self::Read => [
                "Functions that read a duration from text by themselves",
                "A second parser accepts different units and gives different messages.",
                "Call `durations::parse` for a whole number and a unit, or \
                 `durations::parse_seconds` for a decimal number of seconds. If the function \
                 reads a different grammar, add an entry with its reason to \
                 `repo_guards::duration_wall::EXEMPTIONS`.",
            ],
            Self::Write => [
                "Functions that write a duration for a person by themselves",
                "A second writer gives a different text for the same time.",
                "Call `durations::elapsed` for the two largest units, or `durations::write` for \
                 the text of a flag or of a setting. If the function writes a different form, \
                 add an entry with its reason to `repo_guards::duration_wall::EXEMPTIONS`.",
            ],
        }
    }
}

/// One function outside the crate `durations` that reads or writes a duration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offender {
    path: PathBuf,
    line: usize,
    function: String,
    job: Job,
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

/// The verdict of one audit: what was read, and which functions it found.
#[derive(Debug, Clone)]
pub struct Report {
    files: Vec<PathBuf>,
    offenders: Vec<Offender>,
    applied: Vec<&'static Exemption>,
    exemptions: &'static [Exemption],
}

impl Report {
    /// True when no file holds a parser or a writer of its own.
    ///
    /// An exemption with no match is a fact about the list and not about the
    /// source, thus [`unused_exemptions`](Self::unused_exemptions) reports it.
    #[must_use]
    pub fn is_compliant(&self) -> bool {
        self.offenders.is_empty()
    }

    /// The functions, in the order of their files and lines.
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
        write!(f, "Read {} Rust source files", self.files.len())?;
        if self.offenders.is_empty() {
            return write!(f, "; none reads or writes a duration by itself.");
        }
        write!(f, ".")?;
        for job in Job::ALL {
            let found: Vec<&Offender> = self
                .offenders
                .iter()
                .filter(|offender| offender.job == job)
                .collect();
            if found.is_empty() {
                continue;
            }
            let [functions, defect, next_step] = job.explanation();
            write!(
                f,
                "\n\n{functions}: {}.\n{defect}\n{next_step}\n",
                found.len()
            )?;
            for Offender {
                path,
                line,
                function,
                ..
            } in found
            {
                write!(f, "\n{}:{line}: {function}", path.display())?;
            }
        }
        Ok(())
    }
}

/// Read each Rust source file of the workspace at `repo_root` outside the crate
/// `durations`, and report each function that reads or writes a duration.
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
/// The tests of the guard use it, thus a change of the list of the workspace changes
/// no result of theirs.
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
        for Finding {
            line,
            function,
            job,
        } in walk.found
        {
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
                    job,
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

/// One function of a file that reads or writes a duration.
struct Finding {
    /// The line of the name of the function.
    line: usize,
    /// The name of the function.
    function: String,
    /// What the function does.
    job: Job,
}

/// The walk of one file, in the order of the source.
#[derive(Default)]
struct Walk {
    /// Each parser and each writer.
    found: Vec<Finding>,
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
        if let Some(job) = job_of(node) {
            self.found.push(Finding {
                line: node.ident.span().start().line,
                function: node.ident.to_string(),
                job,
            });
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

/// What a function with `signature` does with a duration, or `None` when no rule
/// finds it.
fn job_of(signature: &Signature) -> Option<Job> {
    let by_types = single_parameter(signature)
        .zip(result_type(signature))
        .and_then(|(parameter, result)| job_of_types(parameter, result));
    by_types.or_else(|| formats_a_duration_by_its_name(signature).then_some(Job::Write))
}

/// The type of the one parameter of a function with `signature`, or `None` when it
/// has no parameter or more than one. A `self` does not count.
fn single_parameter(signature: &Signature) -> Option<&Type> {
    let mut parameters = signature.inputs.iter().filter_map(|input| match input {
        FnArg::Typed(parameter) => Some(&*parameter.ty),
        FnArg::Receiver(_) => None,
    });
    match (parameters.next(), parameters.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

/// The type that a function with `signature` returns, or `None` for no type.
fn result_type(signature: &Signature) -> Option<&Type> {
    match &signature.output {
        ReturnType::Type(_, kind) => Some(kind),
        ReturnType::Default => None,
    }
}

/// What a function does that makes a `result` from one `parameter`.
fn job_of_types(parameter: &Type, result: &Type) -> Option<Job> {
    let reads = is_text(parameter)
        && first_argument(result, &["Result", "Option"])
            .is_some_and(|kind| is_named(kind, "Duration"));
    if reads {
        return Some(Job::Read);
    }
    let writes = is_duration(parameter)
        && is_named(
            first_argument(result, &["Option"]).unwrap_or(result),
            "String",
        );
    writes.then_some(Job::Write)
}

/// Tells if the name of a function with `signature` says that it writes a duration.
/// A function with no input has no duration to write.
fn formats_a_duration_by_its_name(signature: &Signature) -> bool {
    let name = signature.ident.to_string();
    !signature.inputs.is_empty()
        && name
            .strip_prefix(WRITER_PREFIX)
            .is_some_and(|rest| rest.split('_').any(|word| WRITER_WORDS.contains(&word)))
}

/// Tells if `kind` is `&str`.
fn is_text(kind: &Type) -> bool {
    match bare(kind) {
        Type::Reference(reference) if reference.mutability.is_none() => {
            is_named(&reference.elem, "str")
        }
        _ => false,
    }
}

/// Tells if `kind` is a `Duration` or a reference to one.
fn is_duration(kind: &Type) -> bool {
    match bare(kind) {
        Type::Reference(reference) => is_named(&reference.elem, "Duration"),
        kind => is_named(kind, "Duration"),
    }
}

/// Tells if the last part of the path of `kind` is `name`.
fn is_named(kind: &Type, name: &str) -> bool {
    last_segment(kind).is_some_and(|segment| segment.ident == name)
}

/// The first type between the angle brackets of `kind`, when the name of `kind` is
/// one of `names`.
fn first_argument<'a>(kind: &'a Type, names: &[&str]) -> Option<&'a Type> {
    let segment = last_segment(kind)?;
    if !names.iter().any(|name| segment.ident == name) {
        return None;
    }
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    arguments.args.iter().find_map(|argument| match argument {
        GenericArgument::Type(kind) => Some(kind),
        _ => None,
    })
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

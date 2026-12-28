//! Guard: only `ttydetach` starts an interactive shell for a script.
//!
//! An interactive shell takes the terminal. If a tool or a test starts one in a
//! background process group, the kernel stops the shell with SIGTTIN or SIGTTOU,
//! and it stops each process of that group with it. The person then sees a
//! suspended `git commit`. The tests of `wdid` and of `chf` did that (issue
//! #1059). `ttydetach::interactive_shell` starts the shell in a session of its
//! own, thus the shell has no terminal to take.
//!
//! # The rule
//!
//! No spawn outside `ttydetach` gives a program the interactive flag together
//! with the flag of a script. The guard reads the arguments of the methods `arg`
//! and `args`, in the order of the source:
//!
//! - **The interactive flag** is the letter `i` in a cluster, or
//!   `--interactive`. A cluster is one `-` and then letters only, thus `-i`,
//!   `-ic` and `-lic` have the flag.
//! - **The flag of a script** is the letter `c` in a cluster, or `--command`.
//! - **The two flags are together** when only flags are between them, in any
//!   order. A value of `-o`, `-O`, `--rcfile` or `--init-file` does not divide
//!   them. The two flags can be in one string, in one `args`, in two calls, or in
//!   two statements of one function.
//! - **Each other argument divides them**, and so does an argument with no string
//!   literal. A shell reads no flag after its first operand. Thus
//!   `docker exec -i -t job sh -c …` and `ffmpeg -i <file> -c copy` are clean.
//! - **A new command starts again.** `childenv::command` and
//!   `childenv::fixture_command` are the constructors that `clippy.toml` lets a
//!   spawn take.
//!
//! Clippy cannot state this rule. `disallowed-methods` matches the path of a
//! method and ignores the arguments, and this predicate is about the arguments.
//! `clippy.toml` bans the other half, `libc::setsid`.
//!
//! # Parse to fail closed, then match over tokens
//!
//! [`git_env_sweep`] gives the set of files, which is the Rust that cargo
//! compiles, and it gives the tokens of each file after a parse. A file that does
//! not parse is a refusal. The verdict comes from the tokens, because [`syn`]
//! does not parse the body of a macro. A comment is no token, and a string is one
//! token, thus prose about `.arg("-ic")` is not a finding.
//!
//! # The limits
//!
//! The guard reads only what the call site writes. It does not see these forms:
//!
//! - A flag in a constant or in a variable: `.arg(FLAGS)`, `.args(&arguments)`.
//! - A flag that code builds: `concat!("-", "ic")`, `format!("-{letters}")`.
//! - A function that gives its own parameters to a command:
//!   `run("zsh", &["-ic", script])`.
//! - A command line in a string: `.arg("-c").arg("zsh -ic ls")`.
//!
//! The guard does not read the name of the program. Thus it also reports a
//! different program with the same letters, for example `grep -ic`. That failure
//! is loud, and a person sees it. A missed shell is silent.

use std::fmt;
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use thiserror::Error;

use crate::git_env_sweep::{self, GitEnvSweepError};

/// The crate that starts such a shell for each other crate, relative to the
/// repository root.
const TTYDETACH: &str = "src/ttydetach";

/// The methods of a command that take arguments.
const ARGUMENT_METHODS: [&str; 2] = ["arg", "args"];

/// The functions that make a new command: the two constructors of `childenv`.
const CONSTRUCTORS: [&str; 2] = ["command", "fixture_command"];

/// The letter of the interactive flag in a cluster, and its long form.
const INTERACTIVE: (char, &str) = ('i', "--interactive");

/// The letter of the flag of a script in a cluster, and its long form.
const SCRIPT: (char, &str) = ('c', "--command");

/// The letters of a cluster that take the next argument as a value.
const VALUE_LETTERS: [char; 2] = ['o', 'O'];

/// The long flags that take the next argument as a value.
const VALUE_FLAGS: [&str; 2] = ["--rcfile", "--init-file"];

/// The name that a finding outside each function gets.
const NO_FUNCTION: &str = "(no function)";

/// One deliberate start of an interactive shell with a script.
///
/// The key has the function and the flags too, and an entry excuses one spawn.
/// Thus a new spawn in an exempt file is a finding, also a copy of the exempt line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exemption {
    /// The file, relative to the repository root, with `/` separators.
    pub file: &'static str,
    /// The function that starts the shell.
    pub function: &'static str,
    /// The flags of the spawn, as [`Spawn::flags`] gives them.
    pub flags: &'static str,
    /// Why the shell must keep the terminal.
    pub reason: &'static str,
}

/// Each deliberate start of an interactive shell with a script.
///
/// An entry that matches nothing is reported by [`Report::unused_exemptions`].
pub const EXEMPTIONS: [Exemption; 1] = [Exemption {
    file: "src/chf/src/launch.rs",
    function: "exec_on_platform",
    flags: "-ic",
    reason: "chf replaces its own process with the shell of the person, and the session of claude \
             that the shell starts needs the terminal",
}];

/// The set of files, or one file of it, could not be read.
///
/// The error is a refusal, because "no such shell" and "nothing was read" look
/// the same in a log of CI.
#[derive(Debug, Error)]
pub enum InteractiveShellError {
    /// The set of source files could not be found, or a file could not be read or
    /// parsed.
    #[error("cannot look for interactive shells: {0}")]
    Source(#[from] GitEnvSweepError),
}

/// One spawn that gives a program the two flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spawn {
    /// The function that holds the spawn.
    function: String,
    /// The flags, from the first one to the one that completes the pair.
    flags: String,
}

impl Spawn {
    /// The function that holds the spawn.
    #[must_use]
    pub fn function(&self) -> &str {
        &self.function
    }

    /// The flags, from the first one to the one that completes the pair, with one
    /// space between them.
    #[must_use]
    pub fn flags(&self) -> &str {
        &self.flags
    }
}

impl fmt::Display for Spawn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.function, self.flags)
    }
}

/// One file that starts an interactive shell for a script by itself.
#[derive(Debug, Clone)]
pub struct Offender {
    /// The file, relative to the repository root.
    path: PathBuf,
    /// The spawns of the file, in the order of the source.
    spawns: Vec<Spawn>,
}

impl Offender {
    /// The file, relative to the repository root.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The spawns of the file, in the order of the source.
    #[must_use]
    pub fn spawns(&self) -> &[Spawn] {
        &self.spawns
    }
}

/// The verdict of one audit.
#[derive(Debug, Clone)]
pub struct Report {
    /// Each file that the audit read, relative to the repository root, sorted.
    files: Vec<PathBuf>,
    /// The files with a finding, sorted by path.
    offenders: Vec<Offender>,
    /// The exemptions that matched a spawn.
    applied: Vec<&'static Exemption>,
}

impl Report {
    /// True when no file starts such a shell by itself.
    ///
    /// An exemption with no match is a fact about the list and not about the
    /// source, thus [`unused_exemptions`](Self::unused_exemptions) reports it.
    #[must_use]
    pub fn is_compliant(&self) -> bool {
        self.offenders.is_empty()
    }

    /// The files with a finding, sorted by path.
    #[must_use]
    pub fn offenders(&self) -> &[Offender] {
        &self.offenders
    }

    /// Each file that the audit read, relative to the repository root, sorted. The
    /// files of `ttydetach` are not in it.
    #[must_use]
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// The entries of [`EXEMPTIONS`] that matched no spawn.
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
        if self.offenders.is_empty() {
            return write!(
                f,
                "Read {} Rust source files; none starts an interactive shell for a script by \
                 itself.",
                self.files.len()
            );
        }

        writeln!(
            f,
            "{} of {} Rust source files start an interactive shell for a script by themselves.",
            self.offenders.len(),
            self.files.len()
        )?;
        writeln!(
            f,
            "Such a shell takes the terminal of the person, and the kernel can then suspend the \
             `git commit` that runs the test or the tool."
        )?;
        writeln!(
            f,
            "Build the command with `ttydetach::interactive_shell(childenv::command(shell), \
             script)`, which starts the shell with no terminal. If the program is not a shell, or \
             if the shell must keep the terminal, add an entry with its reason to \
             `repo_guards::interactive_shell::EXEMPTIONS`."
        )?;
        for offender in &self.offenders {
            writeln!(f)?;
            writeln!(f, "{}", offender.path.display())?;
            for spawn in &offender.spawns {
                writeln!(f, "  {spawn}")?;
            }
        }
        Ok(())
    }
}

/// Read each Rust source file of the workspace at `repo_root`, but not those of
/// `ttydetach`, and report each spawn that gives a program the two flags.
///
/// `ttydetach` is known by its directory. If the crate moves, the guard reads its
/// tests, which hold such a spawn, and the audit fails.
///
/// # Errors
///
/// Returns [`InteractiveShellError`] when the set of files cannot be read, or
/// when a file cannot be read or parsed.
pub fn audit(repo_root: &Path) -> Result<Report, InteractiveShellError> {
    let mut files = git_env_sweep::source_files(repo_root)?;
    files.retain(|file| !file.starts_with(TTYDETACH));

    let mut offenders = Vec::new();
    let mut applied = Vec::new();
    for file in &files {
        let key = file.to_string_lossy().replace('\\', "/");
        let mut spawns = Vec::new();
        for spawn in spawns_in(git_env_sweep::tokens_of(&repo_root.join(file))?) {
            match EXEMPTIONS.iter().find(|exemption| {
                exemption.file == key
                    && exemption.function == spawn.function
                    && exemption.flags == spawn.flags
                    && !applied.contains(exemption)
            }) {
                Some(exemption) => applied.push(exemption),
                None => spawns.push(spawn),
            }
        }
        if !spawns.is_empty() {
            offenders.push(Offender {
                path: file.clone(),
                spawns,
            });
        }
    }

    Ok(Report {
        files,
        offenders,
        applied,
    })
}

/// The spawns in `tokens` that give a program the two flags, in the order of the
/// source.
fn spawns_in(tokens: TokenStream) -> Vec<Spawn> {
    let mut found = Vec::new();
    collect(tokens, NO_FUNCTION, &mut FlagRun::default(), &mut found);
    found
}

/// Walk `tokens` in the order of the source, and add each spawn to `found`.
///
/// A block, a closure and the body of a macro continue the `run` of the code
/// around them, because one command can get its arguments in more than one block.
/// The body of a function starts a new run. The function does not walk into the
/// parentheses of `arg` and `args`, because [`arguments`] reads each literal there
/// at any depth.
fn collect(tokens: TokenStream, function: &str, run: &mut FlagRun, found: &mut Vec<Spawn>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut next_function: Option<String> = None;

    for (index, tree) in trees.iter().enumerate() {
        let before = |distance: usize| index.checked_sub(distance).and_then(|at| trees.get(at));
        match tree {
            TokenTree::Ident(keyword) if keyword == "fn" => {
                if let Some(TokenTree::Ident(name)) = trees.get(index.saturating_add(1)) {
                    next_function = Some(name.to_string());
                }
            }
            TokenTree::Group(group) => {
                let is_call = group.delimiter() == Delimiter::Parenthesis;
                let is_body = group.delimiter() == Delimiter::Brace;
                let callee = match before(1) {
                    Some(TokenTree::Ident(name)) if is_call => name.to_string(),
                    _ => String::new(),
                };
                let is_method = matches!(
                    before(2),
                    Some(TokenTree::Punct(mark)) if mark.as_char() == '.'
                );

                if CONSTRUCTORS.contains(&callee.as_str()) {
                    *run = FlagRun::default();
                }
                if is_method && ARGUMENT_METHODS.contains(&callee.as_str()) {
                    for argument in arguments(group.stream()) {
                        if let Some(flags) = run.take(&argument) {
                            found.push(Spawn {
                                function: function.to_owned(),
                                flags,
                            });
                        }
                    }
                } else if let Some(name) = next_function.take_if(|_| is_body) {
                    collect(group.stream(), &name, &mut FlagRun::default(), found);
                } else {
                    collect(group.stream(), function, run, found);
                }
            }
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// One argument of a command, as the call site writes it.
enum Argument {
    /// The value of a string literal.
    Text(String),
    /// An expression with no string literal.
    Unknown,
}

/// The arguments in the parentheses of `arg` or `args`.
///
/// An array, a `vec!`, a reference and a conversion such as `OsStr::new("-i")`
/// each hold their literals in a group, thus the function reads each group in the
/// same way.
fn arguments(tokens: TokenStream) -> Vec<Argument> {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut found = Vec::new();
    for item in trees.split(|tree| matches!(tree, TokenTree::Punct(p) if p.as_char() == ',')) {
        let before = found.len();
        for tree in item {
            match tree {
                TokenTree::Literal(literal) => {
                    if let syn::Lit::Str(text) = syn::Lit::new(literal.clone()) {
                        found.push(Argument::Text(text.value()));
                    }
                }
                TokenTree::Group(group) => found.extend(arguments(group.stream())),
                TokenTree::Ident(_) | TokenTree::Punct(_) => {}
            }
        }
        // A comma at the end makes an empty item, which is no argument.
        if found.len() == before && !item.is_empty() {
            found.push(Argument::Unknown);
        }
    }
    found
}

/// The flags of one command since its last operand.
#[derive(Default)]
struct FlagRun {
    /// The flags, in the order of the source.
    flags: Vec<String>,
    /// A flag of the run is the interactive flag.
    interactive: bool,
    /// A flag of the run is the flag of a script.
    script: bool,
    /// The last flag takes the next argument as its value.
    value_is_next: bool,
}

impl FlagRun {
    /// Take the next argument. Gives the flags of the run when this argument
    /// completes the pair, and starts a new run.
    fn take(&mut self, argument: &Argument) -> Option<String> {
        if std::mem::take(&mut self.value_is_next) {
            return None;
        }
        let text = match argument {
            Argument::Text(text) if text.starts_with(['-', '+']) => text,
            Argument::Text(_) | Argument::Unknown => {
                *self = Self::default();
                return None;
            }
        };

        let letters = cluster(text);
        // `+i` turns the option off, thus only `-` gives a flag of the pair.
        let has = |(letter, long): (char, &str)| {
            text == long || (text.starts_with('-') && letters.contains(letter))
        };
        self.interactive |= has(INTERACTIVE);
        self.script |= has(SCRIPT);
        self.value_is_next =
            letters.contains(VALUE_LETTERS) || VALUE_FLAGS.contains(&text.as_str());
        self.flags.push(text.clone());

        if self.interactive && self.script {
            return Some(std::mem::take(self).flags.join(" "));
        }
        None
    }
}

/// The letters of a cluster such as `-ic` or `+o`, or an empty string when `flag`
/// is not one sign and then letters only.
fn cluster(flag: &str) -> &str {
    flag.strip_prefix(['-', '+'])
        .filter(|letters| letters.chars().all(|letter| letter.is_ascii_alphabetic()))
        .unwrap_or_default()
}

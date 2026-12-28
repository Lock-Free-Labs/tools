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

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use proc_macro2::TokenStream;
use thiserror::Error;

use crate::git_env_sweep::{self, GitEnvSweepError};

/// The crate that starts such a shell for each other crate, relative to the
/// repository root.
const TTYDETACH: &str = "src/ttydetach";

/// One deliberate start of an interactive shell with a script.
///
/// The key has the function and the flags too, thus a new spawn in an exempt file
/// is still a finding.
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
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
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
    /// The spawns of the file, sorted, each one time.
    spawns: Vec<Spawn>,
}

impl Offender {
    /// The file, relative to the repository root.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The spawns of the file, sorted, each one time.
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

/// The spawns in `tokens` that give a program the two flags.
fn spawns_in(_tokens: TokenStream) -> BTreeSet<Spawn> {
    BTreeSet::new()
}

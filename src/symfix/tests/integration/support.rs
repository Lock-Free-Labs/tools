//! What the tests of the library share: the options they start from, one run of
//! the tool, and the entries they put into a tree.
//!
//! **This tool deletes and recreates symbolic links.** Each helper that makes an
//! entry takes the directory to make it in, and each test gives it a directory
//! inside a `TempDir` of its own. No helper names a path itself, and every new
//! helper must keep it that way.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use symfix::{Options, Summary};

/// The line the tool writes when a fix flag was given and nothing came of it.
pub const NOTHING_FIXED: &str = "No symlinks could be fixed with the provided options.\n";

/// The options every test starts from: this root, and nothing else asked for.
pub fn options(root: &Path) -> Options {
    Options {
        root: root.to_path_buf(),
        prepend: None,
        remove: None,
        dry_run: false,
        verbose: false,
        skip: Vec::new(),
    }
}

/// Everything one run of the tool produced.
pub struct Run {
    /// The report, which the tool wrote to the output writer.
    pub out: String,
    /// The diagnostics, which the tool wrote to the error writer.
    pub err: String,
    /// The counts the tool gave back.
    pub summary: Summary,
}

/// Runs the tool over `options` and collects both streams and the summary.
///
/// The tool renders a path with `Path::display`, which is lossy, so both
/// streams are text even when a tree holds a name that is not UTF-8.
pub fn run_with(options: &Options) -> Run {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let summary = symfix::run(options, &mut out, &mut err);
    Run {
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
        summary,
    }
}

/// Runs the tool over `root` with every other option left empty.
pub fn run_in(root: &Path) -> Run {
    run_with(&options(root))
}

/// Makes a symbolic link at `dir/name` that points at `target`, and gives back
/// the path of the link.
pub fn link_at(dir: &Path, name: &str, target: impl AsRef<Path>) -> PathBuf {
    let link = dir.join(name);
    symlink(target.as_ref(), &link).unwrap();
    link
}

/// Makes the directory at `dir` and every directory above it, and gives it back.
pub fn dir_at(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// The line the tool writes for one broken link.
pub fn broken_line(link: &Path, target: &str) -> String {
    format!("Broken symlink: {} -> {target}\n", link.display())
}

//! Tests of the anchored mode: a tree moved from one root to another, and the
//! run puts each broken target below the new root.
//!
//! Every test builds its own tree inside its own [`TempDir`] and calls
//! [`symfix::run`] with two `Vec<u8>` writers, so no test starts a process and
//! no test names a path it did not just make.
//!
//! **This tool deletes and recreates symbolic links.** No test in this file
//! names a path outside its own temporary directory, and every new test must
//! keep it that way.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};

use symfix::remap::Roots;
use symfix::{Fix, Options, Summary};
use tempfile::TempDir;

use crate::support::{broken_line, dir_at, link_at, options, run_with, NOTHING_FIXED};

/// The name of the directory that held the tree. The fixtures do not make it,
/// because a tree that moved leaves no old root behind.
const OLD: &str = "old";

/// The name of the directory that holds the tree now.
const NEW: &str = "new";

/// A tree that moved from `old` to `new`, and a directory of links beside it.
struct Moved {
    /// The directory that holds everything below, which goes away with it.
    base: TempDir,
    /// The directory that held the tree. It is not there.
    old: PathBuf,
    /// The directory that holds the tree now.
    new: PathBuf,
    /// The directory that the tests put their links into.
    links: PathBuf,
}

impl Moved {
    /// A moved tree that holds `files`, each with its path below the root.
    fn with_files(files: &[&str]) -> Self {
        let base = TempDir::new().unwrap();
        let new = dir_at(base.path(), NEW);
        for file in files {
            let path = new.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"contents").unwrap();
        }
        Self {
            old: base.path().join(OLD),
            links: dir_at(base.path(), "links"),
            new,
            base,
        }
    }

    /// The options of a run that scans everything and remaps `old` to `new`.
    fn options(&self) -> Options {
        Options {
            fix: Fix::Remap(Roots::new(&self.old, &self.new)),
            ..options(self.base.path())
        }
    }
}

/// The line the tool writes for one repair the remapping made.
fn remapped_line(link: &Path, target: &Path) -> String {
    format!(
        "Fixed symlink by remapping: {} -> {}\n",
        link.display(),
        target.display()
    )
}

#[test]
fn a_target_under_the_old_root_moves_to_the_same_path_under_the_new_root() {
    let tree = Moved::with_files(&["sub/foo.txt"]);
    let link = link_at(&tree.links, "link", tree.old.join("sub/foo.txt"));

    let run = run_with(&tree.options());

    let expected = tree.new.join("sub/foo.txt");
    assert_eq!(run.summary.fixed, 1, "{}", run.out);
    assert_eq!(fs::read_link(&link).unwrap(), expected);
    assert!(fs::metadata(&link).is_ok(), "the repaired link resolves");
    assert!(
        run.out.contains(&remapped_line(&link, &expected)),
        "the repair is reported: {:?}",
        run.out
    );
}

/// The line the tool writes for a link whose new target is not there.
fn missing_line(link: &Path, target: &Path) -> String {
    format!(
        "Cannot fix, the new target does not exist: {} -> {}\n",
        link.display(),
        target.display()
    )
}

/// The line the tool writes for a link whose target is not under the old root.
fn outside_line(link: &Path, target: &Path) -> String {
    format!(
        "Left alone, the target is not under --from: {} -> {}\n",
        link.display(),
        target.display()
    )
}

#[test]
fn a_new_target_that_does_not_exist_leaves_the_link_alone() {
    let tree = Moved::with_files(&["other.txt"]);
    let target = tree.old.join("foo.txt");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&tree.options());

    assert_eq!(
        run.summary,
        Summary {
            broken: 1,
            unfixable: 1,
            ..Summary::default()
        }
    );
    assert_eq!(fs::read_link(&link).unwrap(), target);
    assert_eq!(
        run.out,
        format!(
            "{}{}Found 1 broken symlink(s).\n{NOTHING_FIXED}",
            broken_line(&link, &target.display().to_string()),
            missing_line(&link, &tree.new.join("foo.txt"))
        )
    );
}

#[test]
fn a_target_outside_the_old_root_is_reported_and_left_alone() {
    // `older/foo.txt` starts with the text of the old root and does not sit
    // under it, and `new/er/foo.txt` is there. A remapping of text writes a
    // wrong target here, so the root must match by whole components.
    let tree = Moved::with_files(&["er/foo.txt"]);
    let target = tree.base.path().join("older/foo.txt");
    let link = link_at(&tree.links, "link", &target);

    let run = run_with(&tree.options());

    assert_eq!(
        run.summary,
        Summary {
            broken: 1,
            outside: 1,
            ..Summary::default()
        }
    );
    assert_eq!(fs::read_link(&link).unwrap(), target);
    assert_eq!(
        run.out,
        format!(
            "{}{}Found 1 broken symlink(s).\n{NOTHING_FIXED}\
             Left alone 1 symlink(s) whose target is not under --from.\n",
            broken_line(&link, &target.display().to_string()),
            outside_line(&link, &target)
        )
    );
}

#[test]
fn the_closing_lines_account_for_every_broken_link() {
    let tree = Moved::with_files(&["foo.txt"]);
    link_at(&tree.links, "repairable", tree.old.join("foo.txt"));
    link_at(&tree.links, "missing", tree.old.join("missing.txt"));
    link_at(&tree.links, "outside", tree.base.path().join("elsewhere"));

    let run = run_with(&tree.options());

    assert_eq!(
        run.summary,
        Summary {
            broken: 3,
            fixed: 1,
            unfixable: 1,
            outside: 1,
            errors: 0
        }
    );
    assert!(
        run.out.ends_with(
            "Found 3 broken symlink(s).\n\
             Fixed 1 symlink(s).\n\
             Could not fix 1 symlink(s).\n\
             Left alone 1 symlink(s) whose target is not under --from.\n"
        ),
        "{}",
        run.out
    );
}

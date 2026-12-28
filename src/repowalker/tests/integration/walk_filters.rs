//! `walk_with_ignore` applies `skip_node_modules` and `skip_worktrees` together,
//! and each of the two flags works without the other.
//!
//! `ignore::WalkBuilder` keeps only the last filter that it gets. Two calls of
//! `filter_entry` thus drop the first filter with no error, and only a walk with
//! both flags on shows it. There is one test for each combination of the flags.
//!
//! The fixture starts no `git` process, because the walker reads only the `.git`
//! file of a linked worktree.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use repowalker::RepoWalker;

/// The entries that each walk gives, because no flag skips them.
const ALWAYS: [&str; 3] = ["", "app", "app/marker"];

/// The entries that a walk gives only when it goes into `node_modules`.
const IN_NODE_MODULES: [&str; 3] = [
    "node_modules",
    "node_modules/pkg",
    "node_modules/pkg/marker",
];

/// The entries that a walk gives only when it goes into the linked worktree.
const IN_WORKTREE: [&str; 3] = ["linked", "linked/.git", "linked/marker"];

/// The files of the fixture that hold no data. The walk reads only their names.
const MARKERS: [&str; 3] = ["app/marker", "node_modules/pkg/marker", "linked/marker"];

/// The file that makes `linked` a linked worktree.
const WORKTREE_GIT_FILE: &str = "linked/.git";

/// Writes `contents` to `file`, a path relative to `root`.
fn write(root: &Path, file: &str, contents: &str) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().expect("each file has a parent"))
        .unwrap_or_else(|e| panic!("create the parent of {file}: {e}"));
    fs::write(&path, contents).unwrap_or_else(|e| panic!("write {file}: {e}"));
}

/// Walks a new fixture with the two flags, and gives each path of the walk
/// relative to the root. The root is the empty path.
fn walk(skip_node_modules: bool, skip_worktrees: bool) -> BTreeSet<PathBuf> {
    let dir = tempfile::Builder::new()
        .prefix("repowalker-filters-")
        .tempdir()
        .expect("create a temporary directory");
    let root = dir.path();
    for marker in MARKERS {
        write(root, marker, "");
    }
    write(root, WORKTREE_GIT_FILE, "gitdir: /nowhere\n");

    RepoWalker::new(root.to_path_buf())
        .respect_gitignore(false)
        .include_hidden(true)
        .skip_node_modules(skip_node_modules)
        .skip_worktrees(skip_worktrees)
        .walk_with_ignore()
        .map(|entry| {
            entry
                .path()
                .strip_prefix(root)
                .expect("each path of the walk is below the root")
                .to_path_buf()
        })
        .collect()
}

/// The set of all of the paths in `groups`.
fn paths(groups: &[[&str; 3]]) -> BTreeSet<PathBuf> {
    groups.iter().flatten().map(PathBuf::from).collect()
}

#[test]
fn both_flags_skip_node_modules_and_the_linked_worktree() {
    assert_eq!(walk(true, true), paths(&[ALWAYS]));
}

#[test]
fn skip_node_modules_alone_goes_into_the_linked_worktree() {
    assert_eq!(walk(true, false), paths(&[ALWAYS, IN_WORKTREE]));
}

#[test]
fn skip_worktrees_alone_goes_into_node_modules() {
    assert_eq!(walk(false, true), paths(&[ALWAYS, IN_NODE_MODULES]));
}

#[test]
fn no_flag_goes_into_node_modules_and_the_linked_worktree() {
    assert_eq!(
        walk(false, false),
        paths(&[ALWAYS, IN_NODE_MODULES, IN_WORKTREE])
    );
}

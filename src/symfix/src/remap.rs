//! The anchored remapping: a tree moved from one root to another, and each link
//! into the old root is now broken.
//!
//! The caller names two directories and not two strings. This module takes the
//! part of a target that comes after the old root, and puts it below the new
//! root. It only proposes, and [`Planner::plan`](crate::repair::Planner::plan)
//! finds out whether a proposal resolves.
//!
//! All of the arithmetic is on path components and never on bytes, so a name of
//! any script stays whole and `/older` is not under `/old`.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{is_separator, Component, Path, PathBuf};

use crate::planned::Planned;
use crate::repair::{Proposal, Strategy};
use crate::scan::proves_absence;

/// Why the two directories that the caller names are not the roots of a tree
/// that moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootError(String);

impl fmt::Display for RootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RootError {}

/// One of the two flags that name a root, for the message of a [`RootError`].
struct RootFlag {
    /// The flag as the caller writes it.
    name: &'static str,
    /// What the caller has to give.
    advice: &'static str,
}

/// The flag that names the directory that held the tree.
const OLD_ROOT: RootFlag = RootFlag {
    name: "--from",
    advice: "Give the directory that held the tree before it moved. It can be gone.",
};

/// The flag that names the directory that holds the tree now.
const NEW_ROOT: RootFlag = RootFlag {
    name: "--to",
    advice: "Give the directory that holds the tree now.",
};

impl RootFlag {
    /// The value of the flag as an absolute path.
    fn absolute(&self, path: &Path) -> Result<PathBuf, RootError> {
        std::path::absolute(path).map_err(|error| self.unreadable(path, &error))
    }

    /// Refuses a path that is not a directory. `found` is what the operating
    /// system said about it.
    fn expect_directory(
        &self,
        path: &Path,
        found: io::Result<fs::Metadata>,
    ) -> Result<(), RootError> {
        match found {
            Ok(metadata) if metadata.is_dir() => Ok(()),
            Ok(_) => Err(RootError(format!(
                "{} is not a directory: {}. {}",
                self.name,
                path.display(),
                self.advice
            ))),
            Err(error) => Err(self.unreadable(path, &error)),
        }
    }

    /// The refusal of a path that the operating system gave no answer about.
    fn unreadable(&self, path: &Path, error: &io::Error) -> RootError {
        RootError(format!(
            "Cannot read {}: {}: {error}. {}",
            self.name,
            path.display(),
            self.advice
        ))
    }
}

/// The two roots of a tree that moved.
#[derive(Debug, Clone)]
pub struct Roots {
    /// The place of the directory that held the tree, as [`place_of`] spells it.
    from: PathBuf,
    /// The directory that holds the tree now, as the caller spells it. An
    /// absolute target gets this spelling.
    to: PathBuf,
    /// The same directory with each link on the way to it resolved. A relative
    /// target climbs from a real directory, so it must arrive at a real one.
    real_to: PathBuf,
}

impl Roots {
    /// Makes the pair out of the two directories that the caller names.
    ///
    /// # Errors
    ///
    /// Refuses a pair that no remapping can use, and says which flag to change.
    /// The new root must be a directory. The old root can be missing, because a
    /// tree that moved leaves none behind, and a path below a file is missing
    /// too. A file at the old root says that the caller named the wrong path.
    pub fn check(from: &Path, to: &Path) -> Result<Self, RootError> {
        // With a separator at the end, a file gives the same error as a path
        // below a file. A collect of the components drops that separator.
        let from: PathBuf = OLD_ROOT.absolute(from)?.components().collect();
        match fs::metadata(&from) {
            Err(error) if proves_absence(&error) => {}
            found => OLD_ROOT.expect_directory(&from, found)?,
        }

        let to = NEW_ROOT.absolute(to)?;
        NEW_ROOT.expect_directory(&to, fs::metadata(&to))?;
        let real_to = fs::canonicalize(&to).map_err(|error| NEW_ROOT.unreadable(&to, &error))?;

        // A `..` in the value belongs to the working directory of the run, and
        // each new link would hold it. A collect of the components drops the
        // separator at the end, which each new link would hold too.
        let climbs = to.components().any(|part| part == Component::ParentDir);
        let to = if climbs {
            real_to.clone()
        } else {
            to.components().collect()
        };

        Ok(Self {
            from: place_of(&from),
            to,
            real_to,
        })
    }

    /// The directory that holds the tree now, as the caller spells it.
    pub(crate) fn new_root(&self) -> &Path {
        &self.to
    }

    /// Reads `target`, which the broken link at `link` holds, or gives `None`
    /// when `target` does not sit under the old root. A dry run answers with
    /// the repairs in `planned` made.
    pub(crate) fn stale<'a>(
        &'a self,
        link: &Path,
        target: &'a OsStr,
        planned: &Planned,
    ) -> Option<Stale<'a>> {
        // The operating system resolves `..` from the real directory of the
        // link, and not from the name that the walk has for it. The walk never
        // goes through a broken link, thus no planned repair changes this
        // directory.
        let link_dir = place_of(link.parent()?);
        let target = Path::new(target);
        let rest = self.rest_of(&link_dir.join(target), planned)?;
        Some(Stale {
            roots: self,
            link_dir,
            target,
            rest,
        })
    }

    /// The part of `path` that comes after the old root, or `None` when `path`
    /// does not sit under that root.
    ///
    /// This compares places and not text, because one directory has many
    /// spellings: `/tmp/old` and `/private/tmp/old` on macOS, or `links/../old`.
    /// The rest keeps its own spelling, `..` included, so the operating system
    /// resolves it in the new tree as it did in the old one.
    ///
    /// The places are the places after the repairs in `planned`, because a
    /// repaired link on the way along `path` can lead to the old root.
    fn rest_of(&self, path: &Path, planned: &Planned) -> Option<PathBuf> {
        starts_of(path).find_map(|start| {
            let rest = path.strip_prefix(start).ok()?;
            (stays_below(rest) && planned.place_of(start) == self.from).then(|| rest.to_path_buf())
        })
    }
}

/// A broken target that sits under the old root.
#[derive(Debug)]
pub(crate) struct Stale<'a> {
    /// The roots of the tree that moved.
    roots: &'a Roots,
    /// The real directory of the link.
    link_dir: PathBuf,
    /// What the link holds.
    target: &'a Path,
    /// The part of the target that comes after the old root.
    rest: PathBuf,
}

impl Stale<'_> {
    /// The name of the file that the target names, or `None` when the target
    /// ends in `..`.
    pub(crate) fn name(&self) -> Option<&OsStr> {
        self.target.file_name()
    }

    /// Proposes the same path below the new root.
    pub(crate) fn moved(&self) -> Proposal {
        self.below_new_root(&self.rest, Strategy::Remap)
    }

    /// Proposes `file`, a path below the new root that has the name of the
    /// target.
    pub(crate) fn matched(&self, file: &Path) -> Proposal {
        self.below_new_root(file, Strategy::Basename)
    }

    /// The target that leads to `rest` below the new root. A relative target
    /// gives a relative one, and an absolute target gives an absolute one.
    fn below_new_root(&self, rest: &Path, strategy: Strategy) -> Proposal {
        let mut target = if self.target.is_absolute() {
            self.roots.to.clone()
        } else {
            relative_path(&self.link_dir, &self.roots.real_to)
        };
        // A push of an empty path adds a separator and nothing else, so a
        // target that is the old root itself takes no push here.
        if rest != Path::new("") {
            target.push(rest);
        }
        if target == Path::new("") {
            target.push(Component::CurDir);
        }
        // A separator at the end says that the target is a directory, and the
        // components of a path do not hold it.
        if ends_with_separator(self.target) {
            target.push("");
        }
        Proposal {
            target: target.into_os_string(),
            strategy,
        }
    }
}

/// The one spelling of the place that `path` names, which need not exist.
///
/// The part of the path that exists has each of its links resolved, as the
/// operating system resolves them. The rest follows as it is, with each `..`
/// taken away together with the name before it. That name leads nowhere, so
/// there is no other place for the `..` to climb from. A broken link thus gives
/// the place of the link.
///
/// This is the answer of the tree as it is now. [`Planned::place_of`] gives the
/// answer after the planned repairs of a dry run.
pub(crate) fn place_of(path: &Path) -> PathBuf {
    place_with(path, &|path: &Path| fs::canonicalize(path))
}

/// [`place_of`], with `real` to resolve the part of the path that exists.
///
/// It asks `real` about the whole path first, and then about each shorter
/// start of it, until `real` gives an answer.
pub(crate) fn place_with(path: &Path, real: &dyn Fn(&Path) -> io::Result<PathBuf>) -> PathBuf {
    if let Ok(real) = real(path) {
        return real;
    }
    match (path.parent(), path.components().next_back()) {
        (Some(parent), Some(Component::ParentDir)) => {
            let mut place = place_with(parent, real);
            place.pop();
            place
        }
        (Some(parent), Some(name)) => place_with(parent, real).join(name),
        _ => path.to_path_buf(),
    }
}

/// Each start of `path`, the shortest first. The last one is `path` itself.
pub(crate) fn starts_of(path: &Path) -> impl Iterator<Item = &Path> {
    let mut starts: Vec<&Path> = path.ancestors().collect();
    starts.reverse();
    starts.into_iter()
}

/// Whether a path that starts in a directory never climbs out of it.
fn stays_below(rest: &Path) -> bool {
    rest.components()
        .try_fold(0_usize, |depth, component| match component {
            Component::ParentDir => depth.checked_sub(1),
            Component::CurDir => Some(depth),
            _ => depth.checked_add(1),
        })
        .is_some()
}

/// The path that leads from the directory `start` to `end`, when both are real
/// and absolute. It is empty when the two are the same directory.
fn relative_path(start: &Path, end: &Path) -> PathBuf {
    let shared = start
        .components()
        .zip(end.components())
        .take_while(|(a, b)| a == b)
        .count();
    let climb = start
        .components()
        .skip(shared)
        .map(|_| Component::ParentDir);
    climb.chain(end.components().skip(shared)).collect()
}

/// Whether the text of `path` ends with a separator.
pub(crate) fn ends_with_separator(path: &Path) -> bool {
    path.as_os_str()
        .as_encoded_bytes()
        .last()
        .is_some_and(|byte| is_separator(char::from(*byte)))
}

#[cfg(test)]
mod tests {
    use super::{relative_path, stays_below};
    use std::path::Path;

    #[test]
    fn a_relative_path_climbs_to_the_shared_directory_and_no_further() {
        for (start, end, expected) in [
            ("/t/links", "/t/new", "../new"),
            ("/t/new/a/b", "/t/new", "../.."),
            ("/t", "/t/new", "new"),
            ("/t/new", "/t/new", ""),
            ("/a", "/b/c", "../b/c"),
            ("/", "/b", "b"),
        ] {
            assert_eq!(
                relative_path(Path::new(start), Path::new(end)),
                Path::new(expected),
                "{start} to {end}"
            );
        }
    }

    #[test]
    fn a_path_that_climbs_above_its_start_does_not_stay_below() {
        for (rest, expected) in [
            ("", true),
            ("a/b", true),
            ("a/../b", true),
            ("a/..", true),
            ("..", false),
            ("./..", false),
            ("a/../../b", false),
            // It comes back to a name, and it left on the way.
            ("../old/b", false),
        ] {
            assert_eq!(stays_below(Path::new(rest)), expected, "{rest}");
        }
    }
}

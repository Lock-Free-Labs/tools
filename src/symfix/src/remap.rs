//! The anchored remapping: a tree moved from one root to another, and each link
//! into the old root is now broken.
//!
//! The caller names two directories and not two strings. This module takes the
//! part of a target that comes after the old root, and puts it below the new
//! root. It only proposes, and [`repair::plan`](crate::repair::plan) finds out
//! whether a proposal resolves.
//!
//! All of the arithmetic is on path components and never on bytes, so a name of
//! any script stays whole and `/older` is not under `/old`.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{is_separator, Component, Path, PathBuf};

use crate::repair::{Proposal, Strategy};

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
    /// tree that moved leaves none behind, but a file there says that the caller
    /// named the wrong path.
    pub fn check(from: &Path, to: &Path) -> Result<Self, RootError> {
        let from = OLD_ROOT.absolute(from)?;
        match fs::metadata(&from) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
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

    /// The target below the new root that matches `target` below the old root,
    /// or `None` when `target` does not sit under the old root.
    ///
    /// `target` is what the link at `link` holds. A relative target gives a
    /// relative proposal, and an absolute one gives an absolute proposal.
    pub(crate) fn proposal(&self, link: &Path, target: &OsStr) -> Option<Proposal> {
        // The operating system resolves `..` from the real directory of the
        // link, and not from the name that the walk has for it.
        let link_dir = place_of(link.parent()?);
        let target = Path::new(target);
        let rest = self.rest_of(&link_dir.join(target))?;

        let mut moved = if target.is_absolute() {
            self.to.clone()
        } else {
            relative_path(&link_dir, &self.real_to)
        };
        // A push of an empty path adds a separator and nothing else, so a
        // target that is the old root itself takes no push here.
        if rest != Path::new("") {
            moved.push(rest);
        }
        if moved == Path::new("") {
            moved.push(Component::CurDir);
        }
        // A separator at the end says that the target is a directory, and the
        // components of a path do not hold it.
        if ends_with_separator(target) {
            moved.push("");
        }

        Some(Proposal {
            target: moved.into_os_string(),
            strategy: Strategy::Remap,
        })
    }

    /// The part of `path` that comes after the old root, or `None` when `path`
    /// does not sit under that root.
    ///
    /// This compares places and not text, because one directory has many
    /// spellings: `/tmp/old` and `/private/tmp/old` on macOS, or `links/../old`.
    /// The rest keeps its own spelling, `..` included, so the operating system
    /// resolves it in the new tree as it did in the old one.
    fn rest_of(&self, path: &Path) -> Option<PathBuf> {
        let mut starts: Vec<&Path> = path.ancestors().collect();
        starts.reverse();
        starts.into_iter().find_map(|start| {
            let rest = path.strip_prefix(start).ok()?;
            (stays_below(rest) && place_of(start) == self.from).then(|| rest.to_path_buf())
        })
    }
}

/// The one spelling of the place that `path` names, which need not exist.
///
/// The part of the path that exists has each of its links resolved, as the
/// operating system resolves them. The rest follows as it is, with each `..`
/// taken away together with the name before it. That name leads nowhere, so
/// there is no other place for the `..` to climb from.
fn place_of(path: &Path) -> PathBuf {
    if let Ok(real) = fs::canonicalize(path) {
        return real;
    }
    match (path.parent(), path.components().next_back()) {
        (Some(parent), Some(Component::ParentDir)) => {
            let mut place = place_of(parent);
            place.pop();
            place
        }
        (Some(parent), Some(name)) => place_of(parent).join(name),
        _ => path.to_path_buf(),
    }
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
fn ends_with_separator(path: &Path) -> bool {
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

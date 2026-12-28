//! The anchored remapping: a tree moved from one root to another, and each link
//! into the old root is now broken.
//!
//! The caller names two directories and not two strings. This module takes the
//! part of a target that comes after the old root, and puts it below the new
//! root. It only proposes, and [`repair::plan`](crate::repair::plan) finds out
//! whether a proposal resolves.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::repair::{Proposal, Strategy};

/// The two roots of a tree that moved.
#[derive(Debug, Clone)]
pub struct Roots {
    /// The directory that held the tree.
    from: PathBuf,
    /// The directory that holds the tree now.
    to: PathBuf,
}

impl Roots {
    /// Makes the pair out of the two directories that the caller names.
    #[must_use]
    pub fn new(from: &Path, to: &Path) -> Self {
        Self {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
        }
    }

    /// The target below the new root that matches `target` below the old root,
    /// or `None` when `target` does not sit under the old root.
    pub(crate) fn proposal(&self, target: &OsStr) -> Option<Proposal> {
        let rest = Path::new(target).strip_prefix(&self.from).ok()?;
        Some(Proposal {
            target: self.to.join(rest).into_os_string(),
            strategy: Strategy::Remap,
        })
    }
}

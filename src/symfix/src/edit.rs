//! The text edits: a string in front of a broken target, or a prefix off the
//! front of it.
//!
//! An edit knows the text of the target and nothing about the tree. It only
//! proposes, and [`Planner::plan`](crate::repair::Planner::plan) finds out
//! whether a proposal resolves.

use std::ffi::{OsStr, OsString};

use crate::pathbytes;
use crate::repair::{Proposal, Strategy};

/// The text edits that one run makes to a broken target.
#[derive(Debug, Clone, Default)]
pub struct Edit {
    /// The string to put in front of a broken target.
    pub prepend: Option<OsString>,
    /// The prefix to take off the front of a broken target.
    pub remove: Option<OsString>,
}

impl Edit {
    /// The targets that the edits build out of `target`, the prepend first.
    ///
    /// A target that does not start with the prefix of the remove gives no
    /// proposal, so a run with `--remove-to-fix` costs nothing on a link that
    /// the prefix does not describe.
    pub(crate) fn proposals(&self, target: &OsStr) -> impl Iterator<Item = Proposal> {
        let prepended = self.prepend.as_ref().map(|prefix| {
            // `OsString::push` takes any `OsStr` on every platform, so this
            // needs no platform code and no indexing of a string.
            let mut target_with_prefix = prefix.clone();
            target_with_prefix.push(target);
            Proposal {
                target: target_with_prefix,
                strategy: Strategy::Prepend,
            }
        });

        // A raw byte prefix, as the tool this port replaces has. `pathbytes`
        // says why `Path::strip_prefix` answers a different question.
        let removed = self
            .remove
            .as_ref()
            .and_then(|prefix| pathbytes::strip_prefix(target, prefix))
            .map(|rest| Proposal {
                target: rest,
                strategy: Strategy::Remove,
            });

        prepended.into_iter().chain(removed)
    }
}

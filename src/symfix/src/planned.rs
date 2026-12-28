//! What a dry run knows about the tree that its planned repairs make.
//!
//! A real run writes each repair before the walk comes to the next link, so a
//! later link can resolve through an earlier repair. A dry run writes nothing.
//! It thus keeps each planned target here, and answers each question about a
//! path as the tree answers it after those repairs. A real run plans nothing
//! here, so each answer is then the answer of the operating system.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::remap::{ends_with_separator, place_of, place_with, starts_of};
use crate::repair::Repair;
use crate::scan::{classify, LinkState};

/// How many planned or broken links one path can go through. It is the limit of
/// Linux, and it ends a loop that a planned repair closes.
const MAX_LINKS: usize = 40;

/// The repairs that a dry run planned.
#[derive(Debug, Default)]
pub(crate) struct Planned {
    /// What each link holds after its repair, by the place of the link.
    targets: HashMap<PathBuf, OsString>,
}

impl Planned {
    /// Records the target that `repair` puts into its link.
    pub(crate) fn add(&mut self, repair: &Repair) {
        self.targets
            .insert(place_of(repair.link()), repair.target().to_os_string());
    }

    /// What [`classify`] says about `path` after the planned repairs.
    pub(crate) fn classify(&self, path: &Path) -> LinkState {
        match self.today(path) {
            Ok(today) => classify(&today),
            Err(error) => LinkState::Unresolvable(error),
        }
    }

    /// The place of the first broken link on the way along `path`, after the
    /// planned repairs. The link can be the last entry of `path`.
    ///
    /// A broken link is an entry that is there and does not work. The question
    /// is about the entry, and not about its place, because the place of a path
    /// such as `gone/..` is a directory that works. The answer is the place,
    /// because a dry run and a real run spell the entry in different ways.
    pub(crate) fn first_broken_link(&self, path: &Path) -> Option<PathBuf> {
        starts_of(path)
            .find(|start| {
                let entry = self.entry(start);
                fs::symlink_metadata(&entry).is_ok()
                    && !matches!(self.classify(&entry), LinkState::Intact)
            })
            .map(|start| self.place_of(start))
    }

    /// The path of the entry at `path` after the planned repairs. The entry can
    /// be a link itself, so only the directory that holds it is resolved.
    fn entry(&self, path: &Path) -> PathBuf {
        match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => self
                .today(parent)
                .unwrap_or_else(|_| parent.to_path_buf())
                .join(name),
            _ => path.to_path_buf(),
        }
    }

    /// What [`place_of`] says about `path` after the planned repairs.
    ///
    /// It applies the plan at each step, and not only to the whole path,
    /// because a planned link can be on the way to a name that does not exist.
    pub(crate) fn place_of(&self, path: &Path) -> PathBuf {
        place_with(path, &|path: &Path| fs::canonicalize(self.today(path)?))
    }

    /// A path that leads today to the place that `path` leads to after the
    /// planned repairs.
    fn today(&self, path: &Path) -> io::Result<PathBuf> {
        let mut today = path.to_path_buf();
        for _ in 0..MAX_LINKS {
            if self.targets.is_empty() || !matches!(classify(&today), LinkState::Broken) {
                return Ok(today);
            }
            match self.past_broken_link(&today) {
                Some(next) => today = next,
                None => return Ok(today),
            }
        }
        Err(io::Error::other("Too many levels of symbolic links"))
    }

    /// Replaces the first broken link on the way along `path` with what that
    /// link holds, or with what it holds after its planned repair.
    ///
    /// A broken link that no plan names can lead to a link that a plan does
    /// name, so this goes through it too.
    fn past_broken_link(&self, path: &Path) -> Option<PathBuf> {
        let broken = starts_of(path).find(|start| matches!(classify(start), LinkState::Broken))?;
        let link = place_of(broken);
        let target = match self.targets.get(&link) {
            Some(target) => PathBuf::from(target),
            None => fs::read_link(&link).ok()?,
        };
        let mut next = link.parent()?.join(target);
        let rest = path.strip_prefix(broken).ok()?;
        // A push of an empty path adds a separator, which says "directory".
        if rest != Path::new("") {
            next.push(rest);
        }
        // `Path` drops a separator at the end, and the operating system does
        // not.
        if ends_with_separator(path) {
            next.push("");
        }
        Some(next)
    }
}

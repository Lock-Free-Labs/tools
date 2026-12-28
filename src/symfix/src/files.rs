//! The regular files below a directory, by name.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::{scan, Options};

/// Where each regular file below one directory is, by its name.
///
/// A directory and a symbolic link are not in here. A link often has the name
/// of its own target, so an index that held links finds two candidates where
/// there is one file. An index of files alone also stays correct for the whole
/// run, because this tool changes links and nothing else.
#[derive(Debug)]
pub(crate) struct Files {
    /// The path of each file relative to the directory, sorted for each name.
    by_name: HashMap<OsString, Vec<PathBuf>>,
    /// Whether the walk read each directory that it had to enter.
    complete: bool,
}

/// What the index knows about one name.
#[derive(Debug)]
pub(crate) enum Named<'a> {
    /// No file has the name, and the walk read the whole tree.
    Nothing,
    /// No file that the walk read has the name, and a directory that it did not
    /// read can hold one.
    Unread,
    /// One file has the name, and the walk read the whole tree.
    One(&'a Path),
    /// One file has the name, and a directory that the walk did not read can
    /// hold a second one.
    Unproven(&'a Path),
    /// More than one file has the name.
    Many(&'a [PathBuf]),
}

impl Files {
    /// Reads the names of the files below `root`.
    ///
    /// The walk does not enter a directory that [`Options::skip`] names.
    pub(crate) fn below(root: &Path, options: &Options, err: &mut dyn Write) -> Self {
        let mut by_name: HashMap<OsString, Vec<PathBuf>> = HashMap::new();
        let mut complete = true;
        for entry in scan::walk(root, options) {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    scan::report_walk_error(err, &error);
                    complete = false;
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            if let Ok(path) = entry.path().strip_prefix(root) {
                by_name
                    .entry(entry.file_name().to_os_string())
                    .or_default()
                    .push(path.to_path_buf());
            }
        }
        by_name.values_mut().for_each(|paths| paths.sort());
        Self { by_name, complete }
    }

    /// What the index knows about `name`. Each path is relative to the directory.
    pub(crate) fn named(&self, name: &OsStr) -> Named<'_> {
        match self.by_name.get(name).map(Vec::as_slice) {
            None | Some([]) if self.complete => Named::Nothing,
            None | Some([]) => Named::Unread,
            Some([file]) if self.complete => Named::One(file),
            Some([file]) => Named::Unproven(file),
            Some(files) => Named::Many(files),
        }
    }
}

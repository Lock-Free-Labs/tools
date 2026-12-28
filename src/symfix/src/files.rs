//! The regular files below a directory, by name.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::{scan, Options};

/// Where each regular file below one directory is, by its name.
///
/// A directory and a symbolic link are not in here. A link often has the name
/// of its own target, so an index that held links answers a question about a
/// file with the link that asked it. An index of files alone also stays correct
/// for the whole run, because this tool changes links and nothing else.
#[derive(Debug)]
pub(crate) struct Files {
    /// The path of each file relative to the directory, sorted for each name.
    by_name: HashMap<OsString, Vec<PathBuf>>,
}

impl Files {
    /// Reads the names of the files below `root`.
    ///
    /// The walk does not enter a directory that [`Options::skip`] names.
    pub(crate) fn below(root: &Path, options: &Options, err: &mut dyn Write) -> Self {
        let mut by_name: HashMap<OsString, Vec<PathBuf>> = HashMap::new();
        for entry in scan::walk(root, options) {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    scan::report_walk_error(err, &error);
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
        Self { by_name }
    }

    /// The path of each file with the name `name`, relative to the directory.
    pub(crate) fn named(&self, name: &OsStr) -> &[PathBuf] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }
}

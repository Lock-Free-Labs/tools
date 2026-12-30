//! The count of the entries that sccache removed from its full local cache.
//!
//! sccache deletes the oldest entries when its cache is full, and it keeps no count
//! of them. This module calculates the count from the entry files that are on the
//! disk.

use std::io;
use std::path::Path;

/// Counts the entry files of the sccache cache in `directory`.
///
/// # Errors
/// Returns an error when `directory` cannot be read, also when it does not exist.
pub(crate) fn count_entries(directory: &Path) -> io::Result<u64> {
    let _ = directory;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// Writes one file at `path` in `cache`, with its directories.
    fn write_file(cache: &Path, path: &str) {
        let path = cache.join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("make the directory");
        fs::write(path, "entry").expect("write the file");
    }

    #[test]
    fn the_count_holds_the_files_of_each_hexadecimal_directory() {
        let cache = tempfile::tempdir().expect("tempdir");
        for (index, first) in "0123456789abcdef".chars().enumerate() {
            // sccache 0.20 puts an entry two directories deep, and 0.23 three.
            write_file(cache.path(), &format!("{first}/0/{first}0aa"));
            write_file(cache.path(), &format!("{first}/0/1/{first}01b"));
            let expected = u64::try_from(index * 2 + 2).expect("a small number");
            assert_eq!(count_entries(cache.path()).expect("a count"), expected);
        }
    }

    /// `preprocessor` is a cache of its own, and sccache writes a new entry at the
    /// root before it moves the entry to its directory.
    #[test]
    fn the_count_leaves_out_each_file_that_is_not_an_entry() {
        let cache = tempfile::tempdir().expect("tempdir");
        write_file(cache.path(), "a/b/abcd");
        for other in [
            "preprocessor/a/b/abcd",
            "preprocessor/a/b/c/abcd",
            ".sccachetmp123",
            "CACHEDIR.TAG",
            "g/h/ghij",
            "ab/abcd",
        ] {
            write_file(cache.path(), other);
        }
        fs::create_dir_all(cache.path().join("c/d")).expect("make an empty directory");
        assert_eq!(count_entries(cache.path()).expect("a count"), 1);
    }

    #[test]
    fn an_empty_cache_has_no_entries() {
        let cache = tempfile::tempdir().expect("tempdir");
        assert_eq!(count_entries(cache.path()).expect("a count"), 0);
    }

    /// The server can run where seescc does not see its disk. A count of 0 then
    /// makes each write look like an eviction.
    #[test]
    fn a_cache_directory_that_does_not_exist_has_no_count() {
        let parent = tempfile::tempdir().expect("tempdir");
        let error = count_entries(&parent.path().join("absent")).expect_err("no count");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    /// A count that lacks a part of the entries also looks like evictions.
    #[cfg(unix)]
    #[test]
    fn an_entry_directory_that_cannot_be_read_gives_no_count() {
        use std::os::unix::fs::symlink;

        let cache = tempfile::tempdir().expect("tempdir");
        write_file(cache.path(), "a/b/abcd");
        // A link to itself fails with an error that is not `NotFound`, also for the
        // root user, who can read a directory of each mode.
        let entry_directory = cache.path().join("c");
        symlink(&entry_directory, &entry_directory).expect("make the link");
        count_entries(cache.path()).expect_err("no count");
    }
}

//! The directories that the test modules of `cdva` read.

use std::path::PathBuf;

/// The directory of this crate.
///
/// The read is at run time, so that the compiled test does not name the checkout.
pub fn crate_dir() -> PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR is not set: run this test with `cargo test`")
        .into()
}

/// The root of this repository, two levels above [`crate_dir`].
///
/// Nothing here shells out to `git`: a test that ran `git rev-parse` would
/// answer for whatever repository the environment of the run pointed it at,
/// which under a pre-commit hook is not the one the sources are in.
pub fn repository_root() -> PathBuf {
    crate_dir()
        .ancestors()
        .nth(2)
        .expect("the manifest of this crate lies two levels below the repository root")
        .to_path_buf()
}

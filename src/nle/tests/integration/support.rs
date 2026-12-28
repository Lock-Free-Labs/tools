//! The directory that the test modules of `nle` read.

use std::path::PathBuf;

/// The directory of the nle crate, which holds `Dioxus.toml`.
///
/// The read is at run time, so that the compiled test does not name the checkout.
pub fn crate_dir() -> PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR is not set: run this test with `cargo test`")
        .into()
}

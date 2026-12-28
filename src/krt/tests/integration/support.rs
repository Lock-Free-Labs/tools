//! The recorded file that the test modules of `krt` read.

use std::path::PathBuf;

/// The path of the recorded file that the repository holds, which carries two
/// runs. The read of the variable is at run time, so that the compiled test does
/// not name the checkout.
pub fn fixture() -> String {
    let package: PathBuf = std::env::var_os("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR is not set: run this test with `cargo test`")
        .into();
    package
        .join("fixtures/two-runs.jsonl")
        .into_os_string()
        .into_string()
        .expect("the path of the checkout is UTF-8")
}

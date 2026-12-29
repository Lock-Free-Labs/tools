//! The crates that `cargo verus verify` proves.
//!
//! `cargo verus` proves a package only when its manifest has
//! `[package.metadata.verus]` with `verify = true`. It builds each other package
//! with no proof, and it exits 0. A crate that loses this setting thus keeps its
//! kernels, the check passes, and nothing says that no proof ran.
//!
//! `scripts/rust-checks.sh` gives `cargo verus` the names of the crates. A test of
//! `tests/integration/pre_commit_hook.rs` compares those names with [`crates`],
//! thus each difference between the two sets fails.
//!
//! # The limits
//!
//! - The guard does not read the kernels. A function outside `verus!`, and one with
//!   `#[verifier::external]`, has no proof.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use crate::cargo::{str_field, workspace_members, MetadataError};

/// The place of the setting in the entry of a package in `cargo metadata`.
const VERIFY: &str = "/metadata/verus/verify";

/// The names of the workspace members that `cargo verus verify` proves.
///
/// # Errors
///
/// Returns an error when cargo cannot start or fails, and when its output is not
/// the expected JSON.
pub fn crates(repo_root: &Path) -> Result<BTreeSet<String>, MetadataError> {
    let mut crates = BTreeSet::new();
    for package in workspace_members(repo_root)? {
        if package.pointer(VERIFY) == Some(&Value::Bool(true)) {
            crates.insert(str_field(&package, "name", "packages[]")?.to_owned());
        }
    }
    Ok(crates)
}

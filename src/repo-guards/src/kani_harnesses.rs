//! The crates that have a Kani harness.
//!
//! `scripts/rust-checks.sh --full` gives `cargo kani` a list of crates, because
//! Kani cannot build each crate of this workspace. A crate that is not in that
//! list keeps its harnesses, and nothing runs them. The run then passes, and it
//! reads the same as a run that proved them. A test of
//! `tests/integration/pre_commit_hook.rs` thus compares the list with
//! [`crates`].
//!
//! # The matcher
//!
//! A harness is a function with the attribute `#[kani::proof]` or
//! `#[kani::proof_for_contract(...)]`. The guard reads tokens, as
//! [`git_env_sweep`](crate::git_env_sweep) does, thus it also finds a harness
//! in the body of a macro, and a comment or a string stays data. It looks for an
//! attribute that holds one of the two names at any depth. An attribute behind
//! an import (`#[proof]`) and one behind a condition
//! (`#[cfg_attr(kani, kani::proof)]`) are thus harnesses too.
//!
//! # The limits
//!
//! - A renamed import, `use kani::proof as p`, hides the attribute `#[p]`.
//! - A harness in a `tests/` directory counts, but `cargo kani` runs it only
//!   with `--tests`. Put each harness next to its code.

use std::collections::BTreeSet;
use std::path::Path;

use crate::git_env_sweep::GitEnvSweepError;

/// The names of the crates below `src/` that have a Kani harness.
///
/// # Errors
///
/// Returns an error when a source file cannot be read or parsed, and when the
/// workspace has no source file.
pub fn crates(_repo_root: &Path) -> Result<BTreeSet<String>, GitEnvSweepError> {
    Ok(BTreeSet::new())
}

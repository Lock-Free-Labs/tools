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

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use crate::git_env_sweep::{self, GitEnvSweepError};

/// The attributes that make a function a harness.
const HARNESS_ATTRIBUTES: [&str; 2] = ["proof", "proof_for_contract"];

/// The names of the crates below `src/` that have a Kani harness.
///
/// Each member of this workspace is at `src/<crate>`, so the name comes from the
/// path of the file. If a member moves, `cargo kani` refuses the name, or the
/// comparison with the list fails.
///
/// # Errors
///
/// Returns an error when a source file cannot be read or parsed, and when the
/// workspace has no source file.
pub fn crates(repo_root: &Path) -> Result<BTreeSet<String>, GitEnvSweepError> {
    let mut crates = BTreeSet::new();
    for file in git_env_sweep::source_files(repo_root)? {
        if has_harness(git_env_sweep::tokens_of(&repo_root.join(&file))?) {
            let name = file.components().nth(1).unwrap_or_else(|| {
                unreachable!("a source file of a member is below src/<crate>/: {file:?}")
            });
            crates.insert(name.as_os_str().to_string_lossy().into_owned());
        }
    }
    Ok(crates)
}

/// True when `tokens` hold an attribute that names a harness, at any depth.
fn has_harness(tokens: TokenStream) -> bool {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let has_attribute = trees.windows(2).any(|pair| {
        matches!(
            pair,
            [TokenTree::Punct(mark), TokenTree::Group(attribute)]
                if mark.as_char() == '#'
                    && attribute.delimiter() == Delimiter::Bracket
                    && names_harness(attribute.stream())
        )
    });
    has_attribute
        || trees.into_iter().any(|tree| match tree {
            TokenTree::Group(group) => has_harness(group.stream()),
            _ => false,
        })
}

/// True when one of [`HARNESS_ATTRIBUTES`] is an identifier of `attribute`, at
/// any depth.
fn names_harness(attribute: TokenStream) -> bool {
    attribute.into_iter().any(|tree| match tree {
        TokenTree::Ident(name) => HARNESS_ATTRIBUTES.iter().any(|wanted| name == *wanted),
        TokenTree::Group(group) => names_harness(group.stream()),
        TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}

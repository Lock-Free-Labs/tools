//! Which Rust of a crate only a test build compiles.
//!
//! Three guards ask this question: [`crate::wait_bounds`],
//! [`crate::sparkline_wall`] and [`crate::meminfo_wall`]. An item is test code when
//! its `cfg` needs `test`. A file is test code when such an item declares it, for
//! example `#[cfg(test)] mod tests;`, or when a file of that kind declares it.
//!
//! A module that a feature also compiles, as `any(test, feature = "testing")`
//! does, is product code.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use syn::punctuated::Punctuated;
use syn::{Attribute, Item, Meta, Token};

use crate::git_env_sweep::{self, Declarations, GitEnvSweepError};

/// The attributes of `item`, for [`is_test_only`].
pub(crate) fn attributes_of(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        // No other item holds a literal or names a type of a different crate.
        _ => &[],
    }
}

/// Tells if only a test build compiles an item that has `attributes`.
pub(crate) fn is_test_only(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .parse_args()
                .is_ok_and(|predicate| needs_test(&predicate))
    })
}

/// Tells if the `cfg` predicate is false in each build that is not a test build:
/// it is `test`, or an `all` with a part that needs `test`.
fn needs_test(predicate: &Meta) -> bool {
    match predicate {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) if list.path.is_ident("all") => list
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .is_ok_and(|parts| parts.iter().any(needs_test)),
        _ => false,
    }
}

/// The files of `files` that only a test build compiles, because a test-only
/// `mod` declares them. Each path is relative to `repo_root`.
///
/// A `#[path]` can name a file that is not in `files`. The result does not hold
/// such a file.
///
/// # Errors
///
/// Returns [`GitEnvSweepError`] when the `#[path]` of a module does not parse.
pub(crate) fn test_only_files(
    repo_root: &Path,
    files: &[(PathBuf, syn::File)],
) -> Result<BTreeSet<PathBuf>, GitEnvSweepError> {
    let modules_of = |path: &Path, tree: &syn::File, declarations| {
        git_env_sweep::modules_of(&repo_root.join(path), &tree.items, declarations)
    };
    let trees: BTreeMap<&Path, &syn::File> = files
        .iter()
        .map(|(path, tree)| (path.as_path(), tree))
        .collect();

    let mut declared = Vec::new();
    for (path, tree) in files {
        declared.extend(modules_of(path, tree, Declarations::TestOnly)?);
    }

    let mut found = BTreeSet::new();
    while let Some(file) = declared.pop() {
        let path = file.strip_prefix(repo_root).unwrap_or(&file);
        let Some(tree) = trees.get(path) else {
            continue;
        };
        if found.insert(path.to_path_buf()) {
            declared.extend(modules_of(path, tree, Declarations::All)?);
        }
    }
    Ok(found)
}

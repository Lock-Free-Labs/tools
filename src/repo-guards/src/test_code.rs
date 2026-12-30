//! Which Rust of a crate only a test build compiles.
//!
//! Three guards ask this question: [`crate::wait_bounds`],
//! [`crate::sparkline_wall`] and [`crate::meminfo_wall`]. Test code has three
//! kinds:
//!
//! 1. An item whose `cfg` needs `test`.
//! 2. A file that such an item declares, for example `#[cfg(test)] mod tests;`,
//!    and each file that a file of this kind declares.
//! 3. A file in a `tests` directory. The files that it declares are not test code
//!    for that reason alone.
//!
//! A module that a feature also compiles, as `any(test, feature = "testing")`
//! does, is product code.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use syn::punctuated::Punctuated;
use syn::{Attribute, Item, Meta, Token};

use crate::git_env_sweep::{self, Declarations, GitEnvSweepError};

/// The name of a directory whose files are test code.
const TESTS: &str = "tests";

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
/// `mod` declares them, or because they are in a `tests` directory. Each path is
/// relative to `repo_root`.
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
    // This step is after the loop. The loop skips the declarations of a file that
    // the result holds already, and a `tests` directory alone passes nothing on.
    found.extend(
        files
            .iter()
            .map(|(path, _)| path)
            .filter(|path| in_tests_directory(path))
            .cloned(),
    );
    Ok(found)
}

/// Tells if `path` is in a directory with the name [`TESTS`], at any depth.
fn in_tests_directory(path: &Path) -> bool {
    path.iter().any(|part| part == TESTS)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The root of the sources. No test reads a file below it.
    const ROOT: &str = "/repo";

    /// The result of [`test_only_files`] for `sources`, which are pairs of a path
    /// relative to [`ROOT`] and the text of the file.
    fn found(sources: &[(&str, &str)]) -> BTreeSet<PathBuf> {
        let files: Vec<_> = sources
            .iter()
            .map(|(path, text)| {
                let tree = syn::parse_file(text).expect("the fixture is Rust");
                (PathBuf::from(path), tree)
            })
            .collect();
        test_only_files(Path::new(ROOT), &files).expect("each path attribute parses")
    }

    /// The set of `paths`.
    fn set(paths: &[&str]) -> BTreeSet<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_file_in_a_tests_directory_is_test_code() {
        let result = found(&[
            ("src/one/tests/cli.rs", ""),
            ("src/one/src/ui/tests/zoom.rs", ""),
            ("src/one/src/lib.rs", ""),
            ("src/one/src/tests.rs", ""),
        ]);

        assert_eq!(
            result,
            set(&["src/one/tests/cli.rs", "src/one/src/ui/tests/zoom.rs"])
        );
    }

    #[test]
    fn a_tests_directory_alone_does_not_make_a_declared_file_test_code() {
        // An absolute path leaves the directory with no `..` in it.
        let declaration = format!(r#"#[path = "{ROOT}/src/one/src/lib.rs"] mod lib;"#);

        let result = found(&[
            ("src/one/tests/cli.rs", &declaration),
            ("src/one/src/lib.rs", ""),
        ]);

        assert_eq!(result, set(&["src/one/tests/cli.rs"]));
    }

    #[test]
    fn a_declared_file_in_a_tests_directory_passes_on_to_its_modules() {
        let root = r#"#[cfg(test)] #[path = "ui/tests/zoom.rs"] mod zoom;"#;
        let declaration = format!(r#"#[path = "{ROOT}/src/one/src/more.rs"] mod more;"#);

        let result = found(&[
            ("src/one/src/lib.rs", root),
            ("src/one/src/ui/tests/zoom.rs", &declaration),
            ("src/one/src/more.rs", ""),
        ]);

        assert_eq!(
            result,
            set(&["src/one/src/ui/tests/zoom.rs", "src/one/src/more.rs"])
        );
    }
}

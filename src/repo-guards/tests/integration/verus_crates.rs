//! Tests of `repo_guards::verus_crates`.
//!
//! Each fixture is a cargo workspace on disk, and the real `crates` reads it
//! through `cargo metadata`. The test that compares the crates of this workspace
//! with the call of `scripts/rust-checks.sh` is in `pre_commit_hook.rs`, next to
//! the other tests of that script.
//!
//! Parallel safety: each fixture is in a temporary directory of its own.

use crate::support::write;
use repo_guards::verus_crates::crates;
use std::collections::BTreeSet;
use tempfile::TempDir;

/// The crates that the guard finds in a workspace of `one`, whose manifest ends
/// with `settings`, and of `two`, which has no setting.
fn found(settings: &str) -> BTreeSet<String> {
    let temp = TempDir::new().expect("create the temporary directory");
    let root = temp.path();
    write(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"src/*\"]\n",
    );
    for (name, more) in [("one", settings), ("two", "")] {
        write(
            root,
            &format!("src/{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{more}"
            ),
        );
        write(root, &format!("src/{name}/src/lib.rs"), "");
    }
    crates(root).expect("the guard reads the fixture")
}

#[test]
fn each_form_of_the_setting_is_found() {
    for settings in [
        "[package.metadata.verus]\nverify = true\n",
        "metadata.verus.verify = true\n",
        "metadata = { verus = { verify = true, is-builtin = false } }\n",
    ] {
        assert_eq!(
            found(settings),
            BTreeSet::from(["one".to_owned()]),
            "{settings}"
        );
    }
}

#[test]
fn a_crate_that_verus_does_not_prove_is_not_found() {
    for settings in [
        "",
        "[package.metadata.verus]\n",
        "[package.metadata.verus]\nverify = false\n",
        "[package.metadata.verus]\nverify = \"true\"\n",
        "[package.metadata.other]\nverify = true\n",
        "# [package.metadata.verus]\n# verify = true\n",
    ] {
        assert_eq!(found(settings), BTreeSet::new(), "{settings}");
    }
}

#[test]
fn a_workspace_that_cargo_cannot_read_is_a_refusal() {
    let temp = TempDir::new().expect("create the temporary directory");
    write(temp.path(), "Cargo.toml", "[workspace\n");
    assert!(crates(temp.path()).is_err());
}

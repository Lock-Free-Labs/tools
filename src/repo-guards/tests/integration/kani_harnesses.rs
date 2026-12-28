//! Tests of `repo_guards::kani_harnesses`.
//!
//! Each fixture is a workspace on disk with one source, and the real `crates`
//! reads it. A positive fixture holds one syntactic form of a harness. The test
//! that compares the crates of this workspace with the list of
//! `scripts/rust-checks.sh` is in `pre_commit_hook.rs`, next to the other tests
//! of that script.
//!
//! The guard reads this file too, thus each fixture source is a string.
//!
//! Parallel safety: each fixture is in a temporary directory of its own.

use crate::support::write;
use repo_guards::git_env_sweep::GitEnvSweepError;
use repo_guards::kani_harnesses::crates;
use std::collections::BTreeSet;
use tempfile::TempDir;

/// The crates that the guard finds in a workspace of `one`, whose library is
/// `source`, and of `two`, which has no harness.
fn found(source: &str) -> Result<BTreeSet<String>, GitEnvSweepError> {
    found_with(source, &[])
}

/// As [`found`], with the files of `more`. Each entry is a path below the root
/// and a source.
fn found_with(source: &str, more: &[(&str, &str)]) -> Result<BTreeSet<String>, GitEnvSweepError> {
    let temp = TempDir::new().expect("create the temporary directory");
    let root = temp.path();
    write(root, "Cargo.toml", "[workspace]\nmembers = [\"src/*\"]\n");
    for (name, library) in [("one", source), ("two", "pub fn f() {}\n")] {
        write(
            root,
            &format!("src/{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nedition = \"2021\"\n"),
        );
        write(root, &format!("src/{name}/src/lib.rs"), library);
    }
    for (path, text) in more {
        write(root, path, text);
    }
    crates(root)
}

/// A source with one harness.
const HARNESS: &str = "#[kani::proof]\nfn h() {}\n";

#[test]
fn each_form_of_a_harness_is_found() {
    for source in [
        "#[cfg(kani)]\nmod proofs {\n    #[kani::proof]\n    #[kani::unwind(3)]\n    fn h() {}\n}\n",
        "#[::kani::proof]\nfn h() {}\n",
        "use kani::proof;\n#[proof]\nfn h() {}\n",
        "#[kani::proof_for_contract(f)]\nfn h() {}\n",
        "#[cfg_attr(kani, kani::proof)]\nfn h() {}\n",
        "macro_rules! m { () => { #[kani::proof] fn h() {} } }\nm!();\n",
    ] {
        let crates = found(source).expect("the guard reads the fixture");
        assert_eq!(crates, BTreeSet::from(["one".to_owned()]), "{source}");
    }
}

#[test]
fn a_source_with_no_harness_is_not_found() {
    for source in [
        "",
        "// #[kani::proof]\nfn h() {}\n",
        "/// A harness has `#[kani::proof]`.\nfn proof() {}\n",
        "const TEXT: &str = \"#[kani::proof]\";\n",
        "#[cfg(kani)]\nmod proofs {}\n",
    ] {
        let crates = found(source).expect("the guard reads the fixture");
        assert_eq!(crates, BTreeSet::new(), "{source}");
    }
}

#[test]
fn a_source_that_does_not_parse_is_a_refusal() {
    assert!(found("#[kani::proof]\nfn h( {}\n").is_err());
}

#[test]
fn a_harness_in_a_binary_is_found() {
    let crates = found_with("", &[("src/one/src/bin/tool.rs", HARNESS)])
        .expect("the guard reads the fixture");
    assert_eq!(crates, BTreeSet::from(["one".to_owned()]));
}

#[test]
fn a_harness_that_kani_does_not_run_is_a_refusal() {
    for path in [
        "src/one/tests/it.rs",
        "src/one/benches/b.rs",
        "src/one/examples/e.rs",
        "src/one/build.rs",
    ] {
        match found_with("", &[(path, HARNESS)]) {
            Ok(crates) => panic!("the guard accepts the harness of {path}: {crates:?}"),
            Err(error) => {
                let text = error.to_string();
                assert!(text.contains(path), "{text}");
            }
        }
    }
}

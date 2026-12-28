//! The tests of `zellij-install` pass.
//!
//! The tool does `git reset --hard`, and its tests are TypeScript. No other
//! check of the git hooks or of CI runs them. This test runs them in
//! `cargo test`, thus the pre-push hook and CI run them. The pre-commit hook
//! also runs this test for a commit that stages a file of `zellij-install`.

use crate::support::repository_root;

#[test]
fn the_tests_of_zellij_install_pass() {
    let directory = repository_root().join("zellij-install");

    // The test names each file, and gives no glob to node. `node --test
    // '<glob>'` exits 0 when the glob matches no file, thus a glob can report
    // clean after a rename.
    let mut tests: Vec<_> = std::fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()))
        .map(|entry| entry.expect("cannot read a directory entry").path())
        .filter(|path| path.to_string_lossy().ends_with(".test.ts"))
        .collect();
    tests.sort();
    assert!(
        !tests.is_empty(),
        "no file in {} has a name that ends with .test.ts: if the tests moved, \
         give this test their new place",
        directory.display()
    );

    let output = childenv::fixture_command("node")
        .arg("--test")
        .args(&tests)
        .output()
        .unwrap_or_else(|error| {
            panic!(
                "cannot start node: {error}. Install Node.js 22.18 or later, which runs \
                 TypeScript without a build step"
            )
        });
    assert!(
        output.status.success(),
        "the tests of zellij-install failed ({}):\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

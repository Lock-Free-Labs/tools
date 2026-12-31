//! The crates that moved from `chrono` to `jiff` do not go back.
//!
//! `chrono` is unmaintained (RUSTSEC-2026-0543), and `jiff` replaces it. The crates
//! move in five issues, and issue #1116 is the fourth one. [`MOVED`] names the crates
//! of that issue.
//!
//! The test reads `cargo metadata`, thus it sees a normal, a dev and a build
//! dependency, one of a target table, and a renamed one. It reads direct dependencies
//! only, because `clocktext` keeps `chrono` until the last issue.
//!
//! Issue #1117 removes `chrono` from the workspace. Its guard refuses the dependency
//! in each member, and it takes the place of this file.

use serde_json::Value;

use crate::support::repository_root;

/// The packages that no crate of [`MOVED`] depends on.
const REPLACED: [&str; 2] = ["chrono", "chrono-tz"];

/// The crates that moved.
const MOVED: &[&str] = &[
    "beta", "cctop", "chf", "crap", "dca", "faulte", "lg", "nle", "op-cache", "popstop", "seescc",
    "spv", "subito", "ufa", "wn",
];

/// The `packages` list of `cargo metadata` for this workspace.
fn members() -> Vec<Value> {
    let output = childenv::fixture_command(env!("CARGO"))
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
        ])
        .current_dir(repository_root())
        .output()
        .expect("start `cargo metadata`");
    assert!(
        output.status.success(),
        "`cargo metadata` failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut metadata: Value = serde_json::from_slice(&output.stdout).expect("the output is JSON");
    match metadata["packages"].take() {
        Value::Array(packages) => packages,
        other => panic!("`packages` is not a list: {other}"),
    }
}

#[test]
fn no_crate_that_moved_to_jiff_depends_on_chrono() {
    let members = members();
    let mut offenders = Vec::new();
    for name in MOVED {
        let member = members
            .iter()
            .find(|member| member["name"] == *name)
            .unwrap_or_else(|| panic!("no workspace member is named `{name}`"));
        for dependency in member["dependencies"].as_array().expect("a list") {
            let package = dependency["name"].as_str().expect("a name");
            if REPLACED.contains(&package) {
                offenders.push(format!("{name} depends on {package}"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "{}\nFix: use `jiff`, as \"Two Time Crates\" in CLAUDE.md tells",
        offenders.join("\n")
    );
}

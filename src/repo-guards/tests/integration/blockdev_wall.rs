//! Guard tests for `repo_guards::blockdev_wall::audit`.
//!
//! Each test builds a real workspace on disk and gives it to the real `audit()`:
//! the list of the members, the walk of the source, and the rule together. One
//! fixture holds one place for the text.
//!
//! The guard reads this file too, thus the fixtures take the text from the crate
//! `blockdev`.
//!
//! Parallel safety: each fixture lives in its own `tempfile::TempDir`.

use std::path::Path;

use crate::support::{repository_root, write};
use blockdev::PATH;
use repo_guards::blockdev_wall::{self, BlockdevWallError};
use tempfile::TempDir;

/// The library root of the one member of a fixture.
const LIBRARY: &str = "src/one/src/lib.rs";

/// Build a workspace on disk with `files`, which are paths below `src/<crate>/` and
/// their text.
fn workspace(files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().expect("a temp dir");
    write(
        dir.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"src/*\"]\n",
    );
    for (file, source) in [(LIBRARY, "")].iter().chain(files) {
        let name = file.split('/').nth(1).expect("the name of the crate");
        write(
            dir.path(),
            &format!("src/{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nedition = \"2021\"\n"),
        );
        write(dir.path(), file, source);
    }
    dir
}

/// The file and the line of each finding for a workspace with `files`.
fn reported(files: &[(&str, &str)]) -> Vec<(String, usize)> {
    let dir = workspace(files);
    let report = blockdev_wall::audit(dir.path()).expect("the audit reaches a verdict");
    assert!(!report.files().is_empty(), "the audit read nothing");
    assert_eq!(report.is_compliant(), report.offenders().is_empty());
    report
        .offenders()
        .iter()
        .map(|offender| {
            let path = offender.path().to_string_lossy().replace('\\', "/");
            (path, offender.line())
        })
        .collect()
}

/// The path as a reader with a root directory writes it.
fn relative() -> &'static str {
    PATH.trim_start_matches('/')
}

#[test]
fn a_source_file_that_names_the_directory_is_refused() {
    for (name, source, lines) in [
        (
            "a constant",
            format!("\nconst BLOCK: &str = \"{PATH}\";\n"),
            &[2][..],
        ),
        (
            "a path below a root",
            format!(
                "fn block(root: &Path) -> PathBuf {{ root.join(\"{}\") }}",
                relative()
            ),
            &[1],
        ),
        (
            "a file of a device in the body of a macro",
            format!("fn stat(name: &str) -> String {{\n    format!(\"{PATH}/{{name}}/stat\")\n}}"),
            &[2],
        ),
        (
            "a byte string",
            format!("const BLOCK: &[u8] = b\"{PATH}\";"),
            &[1],
        ),
        (
            "a doc comment",
            format!("/// Reads `{PATH}`.\nfn read() {{}}"),
            &[1],
        ),
        (
            "two lines",
            format!("// {PATH}/sda/stat {PATH}/sda/inflight\n\nconst BLOCK: &str = \"{PATH}\";"),
            &[1, 3],
        ),
    ] {
        let expected: Vec<_> = lines
            .iter()
            .map(|line| (LIBRARY.to_owned(), *line))
            .collect();
        assert_eq!(reported(&[(LIBRARY, &source)]), expected, "{name}");
    }
}

/// A test that names the directory by itself drifts from the crate too.
#[test]
fn test_code_is_refused() {
    let source = format!("#[cfg(test)]\nmod tests {{\n    const BLOCK: &str = \"{PATH}\";\n}}\n");
    assert_eq!(reported(&[(LIBRARY, &source)]), [(LIBRARY.to_owned(), 3)]);
    let target = "src/one/tests/integration/main.rs";
    let source = format!("const BLOCK: &str = \"{PATH}\";\n");
    assert_eq!(reported(&[(target, &source)]), [(target.to_owned(), 1)]);
}

#[test]
fn the_shared_crate_and_a_different_directory_are_clean() {
    let source = "/// Reads `blockdev::PATH`.\n\
                  const BLOCK: &str = blockdev::PATH;\n\
                  const CLASS: &str = \"/sys/class/block\";\n\
                  const NVME: &str = \"/sys/class/nvme\";\n";
    assert_eq!(reported(&[(LIBRARY, source)]), []);
}

#[test]
fn only_the_crate_blockdev_is_not_read() {
    let source = format!("const BLOCK: &str = \"{PATH}\";\n");
    let dir = workspace(&[
        ("src/blockdev/src/lib.rs", &source),
        // The name of this crate only starts with the name of the owner.
        ("src/blockdevs/src/lib.rs", &source),
    ]);
    let report = blockdev_wall::audit(dir.path()).expect("a verdict");
    assert_eq!(
        report.files(),
        ["src/blockdevs/src/lib.rs", LIBRARY].map(Path::new)
    );
    let found: Vec<&Path> = report
        .offenders()
        .iter()
        .map(blockdev_wall::Offender::path)
        .collect();
    assert_eq!(found, [Path::new("src/blockdevs/src/lib.rs")], "{report}");
}

#[test]
fn a_workspace_with_no_member_is_refused() {
    let dir = TempDir::new().expect("a temp dir");
    write(
        dir.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"src/*\"]\n",
    );
    let error = blockdev_wall::audit(dir.path()).expect_err("a refusal");
    assert!(matches!(error, BlockdevWallError::Files(_)), "{error}");
}

#[test]
fn the_report_names_the_place_and_the_remedy() {
    let source = format!("\nconst BLOCK: &str = \"{PATH}\";\n");
    let dir = workspace(&[(LIBRARY, &source)]);
    let text = blockdev_wall::audit(dir.path())
        .expect("a verdict")
        .to_string();
    for part in [
        format!("\n{LIBRARY}:2"),
        "`blockdev::Reader`".to_owned(),
        "`blockdev::PATH`".to_owned(),
    ] {
        assert!(text.contains(&part), "{part:?} is not in: {text}");
    }
}

/// Only the crate `blockdev` reads the directory in this workspace.
#[test]
fn this_workspace_reads_the_block_devices_only_through_blockdev() {
    let report = blockdev_wall::audit(&repository_root()).expect("the audit reaches a verdict");

    assert!(report.is_compliant(), "{report}");
    for file in [
        "src/dca/src/reader.rs",
        "src/dca/tests/integration/linux.rs",
        "src/repo-guards/src/blockdev_wall.rs",
    ] {
        assert!(
            report.files().iter().any(|read| read == Path::new(file)),
            "the guard did not read {file}"
        );
    }
}

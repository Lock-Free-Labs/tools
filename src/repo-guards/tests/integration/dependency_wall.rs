//! Guard tests for `repo_guards::dependency_wall`.
//!
//! Each fixture is a real cargo workspace in its own `tempfile::TempDir`, and
//! the real `audit` reads it through `cargo metadata`. Nothing here names a
//! fixed path or sets an environment variable, so two copies of a test can run
//! at the same moment.
//!
//! Each test runs for each guarded package of each wall. [`GUARDED`] writes the
//! names again, thus a wrong name in a wall fails the tests.

use std::fs;
use std::path::Path;

use crate::support::repository_root;
use repo_guards::dependency_wall::{
    DependencyWallError, Offender, Wall, CHRONO, CLIPBOARD, VERUS, VIDEO_FRAME,
};
use tempfile::TempDir;

/// A guarded package, with its wall and its owner. A wall with no owner refuses the
/// package in each member.
struct Guarded {
    wall: &'static Wall,
    owner: Option<&'static str>,
    package: &'static str,
}

static GUARDED: [Guarded; 6] = [
    Guarded {
        wall: &CLIPBOARD,
        owner: Some("sysclip"),
        package: "arboard",
    },
    Guarded {
        wall: &VIDEO_FRAME,
        owner: Some("termvideo"),
        package: "ab_glyph",
    },
    Guarded {
        wall: &VIDEO_FRAME,
        owner: Some("termvideo"),
        package: "imageproc",
    },
    Guarded {
        wall: &VERUS,
        owner: Some("proven"),
        package: "vstd",
    },
    Guarded {
        wall: &CHRONO,
        owner: None,
        package: "chrono",
    },
    Guarded {
        wall: &CHRONO,
        owner: None,
        package: "chrono-tz",
    },
];

/// The member of a fixture that depends on no guarded package.
const CLEAN_MEMBER: &str = "clean";

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("path has a parent")).expect("create dirs");
    fs::write(path, text).expect("write file");
}

impl Guarded {
    /// A workspace with no member.
    fn empty_workspace(&self) -> TempDir {
        let dir = TempDir::new().expect("temp dir");
        let manifest = format!(
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n\n\
             [workspace.dependencies]\n{} = \"3\"\n",
            self.package
        );
        write(&dir.path().join("Cargo.toml"), &manifest);
        dir
    }

    /// A workspace with one correct member: the owner, or [`CLEAN_MEMBER`] when the
    /// wall has no owner.
    fn base(&self) -> TempDir {
        let dir = self.empty_workspace();
        match self.owner {
            Some(owner) => add_member(
                &dir,
                owner,
                &format!("[dependencies]\n{} = \"3\"", self.package),
            ),
            None => add_member(&dir, CLEAN_MEMBER, ""),
        }
        dir
    }

    /// The offenders in the workspace of [`Guarded::base`] with the member `other`.
    /// The manifest of `other` holds `body`, with the guarded package in place of
    /// each `PACKAGE`.
    fn offenders_with(&self, body: &str) -> Vec<Offender> {
        let dir = self.base();
        add_member(&dir, "other", &body.replace("PACKAGE", self.package));
        // Cargo permits a `build.rs` that no build dependency needs.
        write(&dir.path().join("crates/other/build.rs"), "fn main() {}\n");
        let report = self
            .wall
            .audit(dir.path())
            .expect("the audit reaches a verdict");
        assert_eq!(report.is_compliant(), report.offenders().is_empty());
        report.offenders().to_vec()
    }
}

/// Adds the member `name`, whose manifest holds `body` after its `[package]`
/// table.
fn add_member(dir: &TempDir, name: &str, body: &str) {
    let member = dir.path().join("crates").join(name);
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n{body}\n"
    );
    write(&member.join("Cargo.toml"), &manifest);
    write(&member.join("src/lib.rs"), "");
}

/// Asserts, for each guarded package, that `body` in the manifest of a member
/// gives one offender with these values.
fn assert_one(body: &str, kind: &str, rename: Option<&str>, target: Option<&str>) {
    for guarded in &GUARDED {
        let offenders = guarded.offenders_with(body);
        assert_eq!(
            offenders.len(),
            1,
            "{}: offenders: {offenders:?}",
            guarded.package
        );
        let offender = &offenders[0];
        assert_eq!(offender.member, "other");
        assert_eq!(offender.package, guarded.package);
        assert_eq!(offender.kind, kind);
        assert_eq!(offender.rename.as_deref(), rename);
        assert_eq!(offender.target.as_deref(), target);
    }
}

#[test]
fn a_normal_dependency_is_found() {
    assert_one("[dependencies]\nPACKAGE = \"3\"", "normal", None, None);
}

#[test]
fn a_dev_dependency_is_found() {
    assert_one("[dev-dependencies]\nPACKAGE = \"3\"", "dev", None, None);
}

#[test]
fn a_build_dependency_is_found() {
    assert_one("[build-dependencies]\nPACKAGE = \"3\"", "build", None, None);
}

#[test]
fn a_renamed_dependency_is_found() {
    assert_one(
        "[dependencies]\nlocal = { package = \"PACKAGE\", version = \"3\" }",
        "normal",
        Some("local"),
        None,
    );
}

#[test]
fn a_target_table_dependency_is_found() {
    assert_one(
        "[target.'cfg(unix)'.dependencies]\nPACKAGE = \"3\"",
        "normal",
        None,
        Some("cfg(unix)"),
    );
}

#[test]
fn an_inherited_dependency_is_found() {
    assert_one(
        "[dependencies]\nPACKAGE.workspace = true",
        "normal",
        None,
        None,
    );
}

#[test]
fn another_package_under_the_name_of_a_guarded_one_is_not_an_offender() {
    for guarded in &GUARDED {
        let offenders = guarded.offenders_with(
            "[dependencies]\nPACKAGE = { package = \"copypasta\", version = \"0.10\" }",
        );
        assert!(offenders.is_empty(), "{}: {offenders:?}", guarded.package);
    }
}

#[test]
fn a_workspace_with_only_a_correct_member_is_compliant() {
    for guarded in &GUARDED {
        let dir = guarded.base();
        let report = guarded
            .wall
            .audit(dir.path())
            .expect("the audit reaches a verdict");
        assert!(report.is_compliant(), "{report}");
        assert_eq!(report.members_examined(), 1);
    }
}

#[test]
fn a_workspace_without_the_owner_is_an_error() {
    for guarded in &GUARDED {
        let Some(expected) = guarded.owner else {
            continue;
        };
        let dir = guarded.empty_workspace();
        add_member(&dir, "other", "");
        let error = guarded
            .wall
            .audit(dir.path())
            .expect_err("no owner is a refusal");
        assert!(
            matches!(&error, DependencyWallError::OwnerMissing { owner } if *owner == expected),
            "{error}"
        );
    }
}

/// A wall with no owner has no member that must be there. Thus an audit that reads no
/// manifest must not give a clean report.
#[test]
fn a_workspace_with_no_member_is_an_error_for_a_wall_with_no_owner() {
    for guarded in GUARDED.iter().filter(|guarded| guarded.owner.is_none()) {
        // Cargo refuses a glob in `members` that finds nothing, but not an empty list.
        let dir = TempDir::new().expect("temp dir");
        write(
            &dir.path().join("Cargo.toml"),
            "[workspace]\nresolver = \"2\"\nmembers = []\n",
        );
        let error = guarded
            .wall
            .audit(dir.path())
            .expect_err("no member is a refusal");
        assert!(matches!(error, DependencyWallError::NoMembers), "{error}");
    }
}

#[test]
fn a_broken_member_manifest_is_an_error() {
    let dir = GUARDED[0].base();
    let member = dir.path().join("crates/other");
    write(&member.join("Cargo.toml"), "[package\nname = ");
    write(&member.join("src/lib.rs"), "");
    let result = GUARDED[0].wall.audit(dir.path());
    assert!(result.is_err(), "a manifest cargo cannot read is a refusal");
}

/// The text of the report for a workspace where the member `other` has a normal
/// dependency on the guarded package.
fn report_text(guarded: &Guarded) -> String {
    let dir = guarded.base();
    let body = format!("[dependencies]\n{} = \"3\"", guarded.package);
    add_member(&dir, "other", &body);
    let report = guarded
        .wall
        .audit(dir.path())
        .expect("the audit reaches a verdict");
    report.to_string()
}

#[test]
fn the_report_names_the_member_the_package_and_the_fix() {
    for guarded in &GUARDED {
        let text = report_text(guarded);
        let fix = guarded.owner.map_or_else(
            || "Fix: remove each dependency above from its manifest, and use `jiff`".to_owned(),
            |owner| format!("Depend on `{owner}` and "),
        );
        for part in [
            "other (",
            &format!("normal dependency on `{}`", guarded.package),
            &fix,
        ] {
            assert!(text.contains(part), "{part:?} is not in:\n{text}");
        }
    }
}

/// The two verdicts of a wall with no owner name no owner.
#[test]
fn a_report_of_a_wall_with_no_owner_names_no_owner() {
    let guarded = GUARDED
        .iter()
        .find(|guarded| guarded.owner.is_none())
        .expect("a wall has no owner");
    let text = report_text(guarded);
    assert!(
        text.starts_with("dependencies on `chrono` and `chrono-tz` (1):\n"),
        "{text}"
    );
    let clean = guarded
        .wall
        .audit(guarded.base().path())
        .expect("the audit reaches a verdict");
    assert_eq!(
        clean.to_string(),
        "no member depends on `chrono` and `chrono-tz` (1 members read)"
    );
}

#[test]
fn no_member_of_this_workspace_breaks_a_wall() {
    for guarded in &GUARDED {
        let report = guarded
            .wall
            .audit(&repository_root())
            .expect("the audit reaches a verdict");
        assert!(report.is_compliant(), "{report}");
        assert!(
            report.members_examined() > 50,
            "the audit read only {} members",
            report.members_examined()
        );
    }
}

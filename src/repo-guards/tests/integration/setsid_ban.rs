//! Mutation test of the clippy ban on `libc::setsid`.
//!
//! `ttydetach` holds the one `setsid` that takes the terminal away from a child.
//! A tool that detaches its own process, or that gives a child a different
//! terminal, states its exemption. This test builds a small workspace on disk,
//! runs the real clippy on it, and checks which files the ban reports. The module
//! [`support`](crate::support) holds the code that does this.
//!
//! The fixture holds a stand-in crate that is named `libc`. Clippy matches a
//! banned path by the name of the crate and the path of the item, so the stand-in
//! is enough. Each `#[expect]` in the workspace proves that the path is also the
//! path of the real crate, because clippy refuses an expectation that nothing
//! fulfills.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use crate::support::{expected_bans, Form, Package, METHODS_LINT};

/// The stand-in crate, with the banned function and one that stays open.
const PACKAGES: &[Package] = &[Package {
    directory: "libc",
    name: "libc",
    dependency: "libc",
    source: r"
pub unsafe fn setsid() -> i32 { 0 }
pub unsafe fn setpgid(_pid: i32, _group: i32) -> i32 { 0 }
",
}];

/// Each module file of the fixture, the lint that the ban must raise on it, and
/// its source. A `None` lint means that the file must raise nothing.
const FORMS: &[Form] = &[
    (
        "full_path.rs",
        Some(METHODS_LINT),
        "pub fn a() -> i32 {\n    unsafe { libc::setsid() }\n}\n",
    ),
    (
        "imported.rs",
        Some(METHODS_LINT),
        "use libc::setsid;\n\npub fn b() -> i32 {\n    unsafe { setsid() }\n}\n",
    ),
    (
        "aliased.rs",
        Some(METHODS_LINT),
        "use libc::setsid as start_a_session;\n\npub fn c() -> i32 {\n    unsafe { start_a_session() }\n}\n",
    ),
    (
        "as_a_value.rs",
        Some(METHODS_LINT),
        "pub fn d() -> unsafe fn() -> i32 {\n    libc::setsid\n}\n",
    ),
    (
        "exempt.rs",
        None,
        "#[expect(clippy::disallowed_methods, reason = \"the fixture of an exemption\")]\npub fn e() -> i32 {\n    unsafe { libc::setsid() }\n}\n",
    ),
    (
        "process_group.rs",
        None,
        "pub fn f() -> i32 {\n    unsafe { libc::setpgid(0, 0) }\n}\n",
    ),
];

/// Runs clippy on the fixture one time for all of the tests.
fn ban_diagnostics() -> &'static BTreeSet<(String, String)> {
    static RESULT: OnceLock<BTreeSet<(String, String)>> = OnceLock::new();
    RESULT.get_or_init(|| crate::support::run_clippy(PACKAGES, FORMS))
}

#[test]
fn clippy_bans_setsid_in_each_syntactic_form() {
    let expected = expected_bans(FORMS);
    let missed: BTreeSet<_> = expected.difference(ban_diagnostics()).collect();
    assert!(missed.is_empty(), "the ban missed {missed:#?}");
}

/// The exempt file and the file with a different function raise nothing.
#[test]
fn clippy_raises_no_ban_diagnostic_on_a_different_file() {
    let expected = expected_bans(FORMS);
    let stray: BTreeSet<_> = ban_diagnostics().difference(&expected).collect();
    assert!(stray.is_empty(), "the ban flagged {stray:#?}");
}

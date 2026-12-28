//! Mutation test of the clippy ban on `gix::open` and `gix::discover`.
//!
//! The two functions obey the variables that git exports into a hook, for
//! example `GIT_INDEX_FILE`. `gsw` opens each repository through
//! `open_work_tree` and `discover_repository` of its module `repo`, which do
//! not. A call that needs a banned function states its exemption. This test
//! builds a small workspace on disk, runs the real clippy on it, and checks
//! which files the ban reports. The module [`support`](crate::support) holds the
//! code that does this.
//!
//! The fixture holds a stand-in crate that is named `gix`. As in the real crate,
//! each banned function has a module with its name beside it, and the functions
//! that take options stay open. Clippy matches a banned path by the name of the
//! crate and the path of the item, so the stand-in is enough.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use crate::support::{expected_bans, Form, Package, METHODS_LINT};

/// The stand-in crate, with each banned function at its real path.
const PACKAGES: &[Package] = &[Package {
    directory: "gix",
    name: "gix",
    dependency: "gix",
    source: r"
pub mod open {
    pub struct Options;
}
pub mod discover {
    pub struct Options;
}
pub fn open(_directory: &str) {}
pub fn discover(_directory: &str) {}
pub fn open_opts(_directory: &str, _options: open::Options) {}
",
}];

/// Each module file of the fixture, the lint that the ban must raise on it, and
/// its source. A `None` lint means that the file must raise nothing.
const FORMS: &[Form] = &[
    (
        "opened.rs",
        Some(METHODS_LINT),
        "pub fn a() {\n    gix::open(\".\");\n}\n",
    ),
    (
        "discovered.rs",
        Some(METHODS_LINT),
        "pub fn b() {\n    gix::discover(\".\");\n}\n",
    ),
    (
        "imported.rs",
        Some(METHODS_LINT),
        "use gix::discover;\n\npub fn c() {\n    discover(\".\");\n}\n",
    ),
    (
        "aliased.rs",
        Some(METHODS_LINT),
        "use gix::open as open_repository;\n\npub fn d() {\n    open_repository(\".\");\n}\n",
    ),
    (
        "as_a_value.rs",
        Some(METHODS_LINT),
        "pub fn e() {\n    [\".\"].into_iter().for_each(gix::open);\n}\n",
    ),
    (
        "exempt.rs",
        None,
        "#[expect(clippy::disallowed_methods, reason = \"the fixture of an exemption\")]\npub fn f() {\n    gix::discover(\".\");\n}\n",
    ),
    (
        "with_options.rs",
        None,
        "pub fn g() {\n    gix::open_opts(\".\", gix::open::Options);\n}\n",
    ),
];

/// Runs clippy on the fixture one time for all of the tests.
fn ban_diagnostics() -> &'static BTreeSet<(String, String)> {
    static RESULT: OnceLock<BTreeSet<(String, String)>> = OnceLock::new();
    RESULT.get_or_init(|| crate::support::run_clippy(PACKAGES, FORMS))
}

#[test]
fn clippy_bans_each_function_that_obeys_a_hook_in_each_syntactic_form() {
    let expected = expected_bans(FORMS);
    let missed: BTreeSet<_> = expected.difference(ban_diagnostics()).collect();
    assert!(missed.is_empty(), "the ban missed {missed:#?}");
}

/// The exempt file and the file that states its options raise nothing.
#[test]
fn clippy_raises_no_ban_diagnostic_on_a_different_file() {
    let expected = expected_bans(FORMS);
    let stray: BTreeSet<_> = ban_diagnostics().difference(&expected).collect();
    assert!(stray.is_empty(), "the ban flagged {stray:#?}");
}

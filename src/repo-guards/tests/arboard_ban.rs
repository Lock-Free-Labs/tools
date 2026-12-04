//! Mutation test of the clippy ban on `arboard::Clipboard`.
//!
//! `clippy.toml` bans `arboard::Clipboard` in `disallowed-types` and
//! `arboard::Clipboard::new` in `disallowed-methods`. Only `sysclip` may name
//! them.
//!
//! The module `common` runs the real clippy on one file for each syntactic form. A
//! path with no import, an import, a type annotation, an alias, and a renamed
//! dependency are separate ways for a ban to go quiet. Two files are the negative
//! half: an exempt call and a clean file.

mod common;

use std::sync::OnceLock;

use common::{BanFixture, Diagnostics, METHODS_LINT, TYPES_LINT};

const FIXTURE: BanFixture = BanFixture {
    package: "arboard",
    alias: "clip",
    stand_in: "pub struct Clipboard;\n\nimpl Clipboard {\n    pub fn new() -> Result<Self, String> {\n        Ok(Self)\n    }\n}\n",
    forms: &[
        (
            "imported.rs",
            Some(TYPES_LINT),
            "use arboard::Clipboard;\n\npub fn f(_c: Option<Clipboard>) {}\n",
        ),
        (
            "called.rs",
            Some(METHODS_LINT),
            "pub fn g() {\n    let _ = arboard::Clipboard::new();\n}\n",
        ),
        (
            "annotated.rs",
            Some(TYPES_LINT),
            "pub fn h(_c: &arboard::Clipboard) {}\n",
        ),
        (
            "aliased.rs",
            Some(TYPES_LINT),
            "use arboard::Clipboard as Board;\n\npub fn i(_c: Option<Board>) {}\n",
        ),
        (
            "renamed_crate.rs",
            Some(METHODS_LINT),
            "pub fn k() {\n    let _ = clip::Clipboard::new();\n}\n",
        ),
        (
            "exempt.rs",
            None,
            "#[expect(\n    clippy::disallowed_methods,\n    clippy::disallowed_types,\n    reason = \"the fixture of an exemption\"\n)]\npub fn m() {\n    let _ = arboard::Clipboard::new();\n}\n",
        ),
        ("clean.rs", None, "pub fn n() -> u32 {\n    7\n}\n"),
    ],
};

/// The diagnostics of one clippy run, which the tests of this file share.
fn diagnostics() -> &'static Diagnostics {
    static FOUND: OnceLock<Diagnostics> = OnceLock::new();
    FOUND.get_or_init(|| FIXTURE.diagnostics())
}

#[test]
fn clippy_bans_the_clipboard_of_arboard_in_each_syntactic_form() {
    FIXTURE.assert_each_form_is_banned(diagnostics());
}

#[test]
fn clippy_leaves_the_exempt_and_the_clean_forms_alone() {
    FIXTURE.assert_no_other_file_is_flagged(diagnostics());
}

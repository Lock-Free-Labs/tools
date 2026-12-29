//! Mutation test of the clippy ban on the `format` methods of chrono.
//!
//! `clippy.toml` bans `chrono::DateTime::format`, `chrono::NaiveDateTime::format`
//! and `chrono::NaiveTime::format` in `disallowed-methods`. A time that a person
//! reads goes through `clocktext`. `chrono::NaiveDate::format` stays open, because
//! a date has no clock.
//!
//! The module [`support`](crate::support) runs the real clippy on one file for
//! each syntactic form. A method call, a call through the path of the type, a
//! method that is a value, a call in a macro, and a renamed dependency are
//! separate ways for a ban to go quiet. Two files are the negative half: an
//! exempt call and a date with no clock.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use crate::support::{expected_bans, Form, Package, METHODS_LINT};

/// The source of the stand-in for chrono. The real chrono defines each type in a
/// private module and exports it again at its root. The stand-in has the same
/// shape, because clippy resolves the path of the ban through the export.
const STAND_IN: &str = r#"mod types {
    macro_rules! with_format {
        ($name:ident) => {
            impl $name {
                pub fn format(&self, text: &str) -> String {
                    text.to_string()
                }
            }
        };
    }

    pub struct DateTime<Tz>(pub Tz);
    pub struct NaiveDateTime;
    pub struct NaiveTime;
    pub struct NaiveDate;

    impl<Tz> DateTime<Tz> {
        pub fn format(&self, text: &str) -> String {
            text.to_string()
        }

        pub fn date_naive(&self) -> NaiveDate {
            NaiveDate
        }
    }

    with_format!(NaiveDateTime);
    with_format!(NaiveTime);
    with_format!(NaiveDate);
}

pub use types::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
"#;

/// Each module file of the fixture, the lint that the ban must raise on it,
/// and its source. A `None` lint means that the file must raise nothing.
const FORMS: &[Form] = &[
    (
        "date_time.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &chrono::DateTime<u8>) -> String {\n    at.format(\"%H:%M\")\n}\n",
    ),
    (
        "naive_date_time.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &chrono::NaiveDateTime) -> String {\n    at.format(\"%H:%M\")\n}\n",
    ),
    (
        "naive_time.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &chrono::NaiveTime) -> String {\n    at.format(\"%H:%M\")\n}\n",
    ),
    (
        "path_call.rs",
        Some(METHODS_LINT),
        "use chrono::DateTime;\n\npub fn f(at: &DateTime<u8>) -> String {\n    DateTime::format(at, \"%H:%M\")\n}\n",
    ),
    (
        "method_value.rs",
        Some(METHODS_LINT),
        "pub fn f(at: Option<&chrono::NaiveTime>) -> Option<String> {\n    let write = chrono::NaiveTime::format;\n    at.map(|at| write(at, \"%H:%M\"))\n}\n",
    ),
    (
        "in_a_macro.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &chrono::DateTime<u8>) {\n    println!(\"at {}\", at.format(\"%H:%M\"));\n}\n",
    ),
    (
        "renamed_crate.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &calendar::DateTime<u8>) -> String {\n    at.format(\"%H:%M\")\n}\n",
    ),
    (
        "exempt.rs",
        None,
        "#[expect(clippy::disallowed_methods, reason = \"the fixture of an exemption\")]\npub fn f(at: &chrono::DateTime<u8>) -> String {\n    at.format(\"%H%M%S\")\n}\n",
    ),
    (
        "date_only.rs",
        None,
        "pub fn f(at: &chrono::DateTime<u8>) -> String {\n    at.date_naive().format(\"%Y-%m-%d\")\n}\n",
    ),
];

/// The stand-in under its own name and under a second name, so that one form
/// can use a renamed dependency.
const PACKAGES: &[Package] = &[
    Package {
        directory: "chrono",
        name: "chrono",
        dependency: "chrono",
        source: STAND_IN,
    },
    Package {
        directory: "chrono-copy",
        name: "chrono",
        dependency: "calendar",
        source: STAND_IN,
    },
];

/// Runs clippy on the fixture one time for all of the tests.
fn ban_diagnostics() -> &'static BTreeSet<(String, String)> {
    static RESULT: OnceLock<BTreeSet<(String, String)>> = OnceLock::new();
    RESULT.get_or_init(|| crate::support::run_clippy(PACKAGES, FORMS))
}

#[test]
fn clippy_bans_the_format_of_a_chrono_time_in_each_syntactic_form() {
    let found = ban_diagnostics();
    let expected = expected_bans(FORMS);
    assert!(
        expected.is_subset(found),
        "the ban missed a form.\nexpected at least: {expected:#?}\nfound: {found:#?}"
    );
}

#[test]
fn clippy_leaves_an_exempt_call_and_a_date_with_no_clock_alone() {
    let found = ban_diagnostics();
    let expected = expected_bans(FORMS);
    let flagged: BTreeSet<&str> = expected.iter().map(|(file, _)| file.as_str()).collect();
    let stray: Vec<_> = found
        .iter()
        .filter(|(file, _)| !flagged.contains(file.as_str()))
        .collect();
    assert!(stray.is_empty(), "the ban flagged {stray:#?}");
}

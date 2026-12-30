//! Mutation test of the clippy bans on calls of jiff.
//!
//! `clippy.toml` bans `strftime` of `jiff::Timestamp`, `jiff::ZonedDateTime`,
//! `jiff::civil::DateTime` and `jiff::civil::Time` in `disallowed-methods`. A time
//! that a person reads goes through `clocktext`. `jiff::civil::Date::strftime`
//! stays open, because a date has no clock.
//!
//! `clippy.toml` also bans each raw read of the system zone:
//! `jiff::tz::TimeZone::system`, `jiff::tz::TimeZone::try_system` and
//! `jiff::ZonedDateTime::now`. A tool calls `clocktext::system_zone` instead.
//!
//! The module [`support`](crate::support) runs the real clippy on one file for
//! each syntactic form, as `chrono_format_ban` does for chrono. A method call, a
//! call through the path of the type, a method that is a value, a call in a macro,
//! and a renamed dependency are separate ways for a ban to go quiet. Two files are
//! the negative half: an exempt call and a date with no clock.
//!
//! The stand-in cannot tell that jiff gave a type a new name. The `#[expect]` of
//! `clocktext` holds the path of `jiff::civil::DateTime` against the real jiff.
//! The `#[expect]` of `clocktext` at `try_system` does the same for the path of
//! `jiff::tz::TimeZone`.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use crate::support::{expected_bans, Form, Package, METHODS_LINT};

/// The source of the stand-in for jiff. The real jiff defines each type in a
/// private module, and it exports the type again at its root or in `civil`. The
/// stand-in has the same shape, because clippy resolves the path of the ban
/// through the export. `strftime` has the generic parameters of the real one.
const STAND_IN: &str = r#"macro_rules! with_strftime {
    ($name:ident) => {
        pub struct $name;

        impl $name {
            pub fn strftime<'f, F: 'f + ?Sized + AsRef<[u8]>>(&self, format: &'f F) -> String {
                String::from_utf8_lossy(format.as_ref()).into_owned()
            }
        }
    };
}

mod timestamp {
    with_strftime!(Timestamp);
}

mod zoned {
    with_strftime!(ZonedDateTime);

    impl ZonedDateTime {
        pub fn date(&self) -> crate::civil::Date {
            crate::civil::Date
        }

        pub fn now() -> ZonedDateTime {
            ZonedDateTime
        }
    }
}

pub mod tz {
    mod timezone {
        pub struct TimeZone;

        impl TimeZone {
            pub fn system() -> TimeZone {
                TimeZone
            }

            pub fn try_system() -> Result<TimeZone, ()> {
                Ok(TimeZone)
            }
        }
    }

    pub use self::timezone::TimeZone;
}

pub mod civil {
    mod date {
        with_strftime!(Date);
    }

    mod datetime {
        with_strftime!(DateTime);
    }

    mod time {
        with_strftime!(Time);
    }

    pub use self::{date::Date, datetime::DateTime, time::Time};
}

pub use crate::{timestamp::Timestamp, zoned::ZonedDateTime};
"#;

/// Each module file of the fixture, the lint that the ban must raise on it,
/// and its source. A `None` lint means that the file must raise nothing.
const FORMS: &[Form] = &[
    (
        "timestamp.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &jiff::Timestamp) -> String {\n    at.strftime(\"%H:%M\")\n}\n",
    ),
    (
        "zoned_date_time.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &jiff::ZonedDateTime) -> String {\n    at.strftime(\"%H:%M\")\n}\n",
    ),
    (
        "civil_date_time.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &jiff::civil::DateTime) -> String {\n    at.strftime(\"%H:%M\")\n}\n",
    ),
    (
        "civil_time.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &jiff::civil::Time) -> String {\n    at.strftime(\"%H:%M\")\n}\n",
    ),
    (
        "path_call.rs",
        Some(METHODS_LINT),
        "use jiff::ZonedDateTime;\n\npub fn f(at: &ZonedDateTime) -> String {\n    ZonedDateTime::strftime(at, \"%H:%M\")\n}\n",
    ),
    (
        "method_value.rs",
        Some(METHODS_LINT),
        "pub fn f(at: Option<&jiff::civil::Time>) -> Option<String> {\n    let write = jiff::civil::Time::strftime::<str>;\n    at.map(|at| write(at, \"%H:%M\"))\n}\n",
    ),
    (
        "in_a_macro.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &jiff::Timestamp) {\n    println!(\"at {}\", at.strftime(\"%H:%M\"));\n}\n",
    ),
    (
        "renamed_crate.rs",
        Some(METHODS_LINT),
        "pub fn f(at: &calendar::ZonedDateTime) -> String {\n    at.strftime(\"%H:%M\")\n}\n",
    ),
    (
        "system_zone.rs",
        Some(METHODS_LINT),
        "pub fn f() -> jiff::tz::TimeZone {\n    jiff::tz::TimeZone::system()\n}\n",
    ),
    (
        "try_system_zone.rs",
        Some(METHODS_LINT),
        "pub fn f() -> bool {\n    jiff::tz::TimeZone::try_system().is_ok()\n}\n",
    ),
    (
        "now_in_the_system_zone.rs",
        Some(METHODS_LINT),
        "pub fn f() -> jiff::ZonedDateTime {\n    jiff::ZonedDateTime::now()\n}\n",
    ),
    (
        "system_zone_value.rs",
        Some(METHODS_LINT),
        "pub const ZONE: fn() -> jiff::tz::TimeZone = jiff::tz::TimeZone::system;\n",
    ),
    (
        "exempt.rs",
        None,
        "#[expect(clippy::disallowed_methods, reason = \"the fixture of an exemption\")]\npub fn f(at: &jiff::Timestamp) -> String {\n    at.strftime(\"%H%M%S\")\n}\n",
    ),
    (
        "date_only.rs",
        None,
        "pub fn f(at: &jiff::ZonedDateTime) -> String {\n    at.date().strftime(\"%Y-%m-%d\")\n}\n",
    ),
];

/// The stand-in under its own name and under a second name, so that one form
/// can use a renamed dependency.
const PACKAGES: &[Package] = &[
    Package {
        directory: "jiff",
        name: "jiff",
        dependency: "jiff",
        source: STAND_IN,
    },
    Package {
        directory: "jiff-copy",
        name: "jiff",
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
fn clippy_refuses_each_banned_call_of_jiff_in_each_syntactic_form() {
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

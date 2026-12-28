//! Guard tests for `repo_guards::library_users`.
//!
//! Each fixture is a real cargo workspace in its own `tempfile::TempDir`, and
//! the real `audit` reads it through `cargo metadata`. Nothing here names a
//! fixed path or sets an environment variable, so two copies of a test can run
//! at the same moment.
//!
//! Each fixture documents two libraries: `wire` in `CLAUDE.md`, and `rope` in
//! `README.md`. A test of one document gives the other one a correct list, thus
//! each violation comes from the list under test.
//!
//! Each mutation test asserts the whole list of violations. A test that asserts
//! only "not compliant" still passes when its own check stops, because a
//! different fault of the fixture can remain.

use crate::support::write;
use repo_guards::library_users::{self, Document, Violation};
use tempfile::TempDir;

/// The library whose users the `CLAUDE.md` of a fixture lists.
const WIRE: &str = "wire";

/// The library whose users the `README.md` of a fixture lists.
const ROPE: &str = "rope";

/// The crate that uses `wire` and `rope` in each fixture.
const KITE: &str = "kite";

/// The text of a fixture `CLAUDE.md` before the list of the users of `wire`.
const CLAUDE_PREFIX: &str = "# Guide\n\nThe crate `moss` is a mention.\n\n\
    ### Tools Currently Using wire\n\n";

/// The text of a fixture `README.md` before the text of the entry of `rope`.
const README_PREFIX: &str = "# Tools\n\nThe crate `moss` is a mention.\n\n\
    ## Shared Libraries\n\n### rope\n";

/// A list of the users of `wire` that names `kite` only.
const KITE_ITEM: &str = "- `kite` - the string of the kite";

/// The text of the entry of `rope`, which names `kite` only.
const KITE_SENTENCE: &str = "A library. Used by `kite`.";

/// The table of a normal dependency on `library`.
fn normal(library: &str) -> String {
    format!("[dependencies]\n{library} = {{ path = \"../{library}\" }}\n")
}

/// The table of a dev-dependency on `library`.
fn dev(library: &str) -> String {
    format!("[dev-dependencies]\n{library} = {{ path = \"../{library}\" }}\n")
}

/// The table of a build dependency on `library`.
fn build(library: &str) -> String {
    format!("[build-dependencies]\n{library} = {{ path = \"../{library}\" }}\n")
}

/// A workspace that holds `wire`, `rope`, `kite`, and `crates`. `kite` uses the
/// two libraries. Each entry of `crates` gives a name and the dependency tables
/// of that crate. A crate named `wire` or `rope` replaces the empty library.
fn workspace(crates: &[(&str, &str)], claude: &str, readme: &str) -> TempDir {
    let temp = TempDir::new().expect("a temp dir");
    let root = temp.path();
    write(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"src/*\"]\n",
    );
    write(root, "CLAUDE.md", claude);
    write(root, "README.md", readme);

    let kite = "[dependencies]\nwire = { path = \"../wire\" }\nrope = { path = \"../rope\" }\n";
    let base = [(WIRE, ""), (ROPE, ""), (KITE, kite)];
    for (name, tables) in base.iter().chain(crates) {
        let manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n{tables}"
        );
        write(root, &format!("src/{name}/Cargo.toml"), &manifest);
        write(root, &format!("src/{name}/src/lib.rs"), "");
        // Cargo permits a `build.rs` that no build dependency needs.
        write(root, &format!("src/{name}/build.rs"), "fn main() {}\n");
    }
    temp
}

/// The violations of a workspace.
fn violations(crates: &[(&str, &str)], claude: &str, readme: &str) -> Vec<Violation> {
    let workspace = workspace(crates, claude, readme);
    let report = library_users::audit(workspace.path()).expect("the audit reaches a verdict");
    assert_eq!(report.is_compliant(), report.violations().is_empty());
    report.violations().to_vec()
}

/// The violations of a workspace whose `CLAUDE.md` holds `list` below the
/// heading of `wire`.
fn claude_violations(crates: &[(&str, &str)], list: &str) -> Vec<Violation> {
    violations(
        crates,
        &format!("{CLAUDE_PREFIX}{list}\n"),
        &format!("{README_PREFIX}{KITE_SENTENCE}\n"),
    )
}

/// The line of `CLAUDE.md` that holds the heading of `wire`.
fn claude_heading() -> usize {
    CLAUDE_PREFIX.trim_end().lines().count()
}

/// The violation of a `CLAUDE.md` whose list does not name `user`.
fn missing_in_claude(user: &str) -> Violation {
    Violation::Missing {
        document: Document::Claude,
        line: claude_heading(),
        library: WIRE.to_owned(),
        user: user.to_owned(),
    }
}

/// The violation of a `CLAUDE.md` whose list names `name` on the 0-based line
/// `index` of the list.
fn stale_in_claude(index: usize, name: &str) -> Violation {
    Violation::Stale {
        document: Document::Claude,
        line: CLAUDE_PREFIX.lines().count() + 1 + index,
        library: WIRE.to_owned(),
        name: name.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// The list items of `CLAUDE.md`.
// ---------------------------------------------------------------------------

#[test]
fn a_new_user_that_no_list_item_names_is_missing() {
    for tables in [normal(WIRE), dev(WIRE), build(WIRE)] {
        assert_eq!(
            claude_violations(&[("lamp", &tables)], KITE_ITEM),
            [missing_in_claude("lamp")],
            "{tables}"
        );
    }
}

#[test]
fn a_list_item_that_names_no_user_is_stale() {
    // `lamp` is a crate that uses only `rope`, and `gone` is no crate at all.
    let list = format!("{KITE_ITEM}\n- `lamp` - the switch\n- `gone` - an old tool");
    assert_eq!(
        claude_violations(&[("lamp", &dev(ROPE))], &list),
        [stale_in_claude(1, "lamp"), stale_in_claude(2, "gone")]
    );
}

#[test]
fn a_mention_of_a_user_is_not_an_entry() {
    let lamp = normal(WIRE);
    for list in [
        // A second code span of an item.
        "- `kite` - the string of the kite, and of `lamp`",
        // A nested item.
        "- `kite` - the string of the kite\n  - `lamp` - the switch",
        // A paragraph after the list.
        "- `kite` - the string of the kite\n\n`lamp` uses it too.",
        // A list below the next heading.
        "- `kite` - the string of the kite\n\n#### More\n\n- `lamp` - the switch",
        // A list in a code block.
        "- `kite` - the string of the kite\n\n```markdown\n- `lamp` - the switch\n```",
        // A list in a block quote.
        "- `kite` - the string of the kite\n\n> - `lamp` - the switch",
    ] {
        assert_eq!(
            claude_violations(&[("lamp", &lamp)], list),
            [missing_in_claude("lamp")],
            "{list}"
        );
    }
}

#[test]
fn a_list_that_names_each_user_is_compliant() {
    let crates = [
        ("lamp", dev(WIRE)),
        ("moss", build(WIRE)),
        ("plum", format!("{}{}", normal(WIRE), dev(WIRE))),
    ];
    let crates: Vec<(&str, &str)> = crates.iter().map(|(name, t)| (*name, t.as_str())).collect();
    for list in [
        "- `kite` - the string\n- `lamp` - its tests\n- `moss`\n- `plum`, through `open`",
        // A loose list, a different marker, markup around the name, and text
        // before the list.
        "Some text.\n\n* `plum`\n\n* **`moss`** - a build\n\n* `lamp`\n\n* `kite`\n\nMore text.",
        // Two lists below one heading.
        "- `kite`\n- `lamp`\n\nThe others:\n\n1. `moss`\n2. `plum`",
    ] {
        assert_eq!(claude_violations(&crates, list), [], "{list}");
    }
}

#[test]
fn cargo_decides_which_dependency_is_a_use_of_the_library() {
    for table in [
        "[dependencies]\nlocal = { package = \"wire\", path = \"../wire\" }\n",
        "[target.'cfg(windows)'.dependencies]\nwire = { path = \"../wire\" }\n",
        "[dependencies]\nwire = { path = \"../wire\", optional = true }\n",
    ] {
        assert_eq!(
            claude_violations(&[("lamp", table)], KITE_ITEM),
            [missing_in_claude("lamp")],
            "{table}"
        );
    }
    // A package of the registry with the name of the library.
    let registry = "[dependencies]\nwire = \"3\"\n";
    assert_eq!(claude_violations(&[("lamp", registry)], KITE_ITEM), []);
    // A different library under the local name `wire`.
    let rope = "[dependencies]\nwire = { package = \"rope\", path = \"../rope\" }\n";
    assert_eq!(
        violations(
            &[("lamp", rope)],
            &format!("{CLAUDE_PREFIX}{KITE_ITEM}\n"),
            &format!("{README_PREFIX}Used by `kite` and `lamp`.\n"),
        ),
        []
    );
}

#[test]
fn a_library_that_tests_itself_is_not_its_own_user() {
    let itself = "[dev-dependencies]\nwire = { path = \".\" }\n";
    assert_eq!(claude_violations(&[(WIRE, itself)], KITE_ITEM), []);
}

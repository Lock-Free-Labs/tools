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

use crate::support::{repository_root, write};
use repo_guards::library_users::{self, Document, LibraryUsersError, Violation};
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

// ---------------------------------------------------------------------------
// The `Used by` sentences of `README.md`.
// ---------------------------------------------------------------------------

/// The violations of a workspace whose `README.md` holds `entry` below the
/// heading of `rope`.
fn readme_violations(crates: &[(&str, &str)], entry: &str) -> Vec<Violation> {
    violations(
        crates,
        &format!("{CLAUDE_PREFIX}{KITE_ITEM}\n"),
        &format!("{README_PREFIX}{entry}\n"),
    )
}

/// The line of `README.md` that holds the heading of `rope`.
fn readme_heading() -> usize {
    README_PREFIX.lines().count()
}

/// The violation of a `README.md` whose sentence does not name `user`.
fn missing_in_readme(user: &str) -> Violation {
    Violation::Missing {
        document: Document::Readme,
        line: readme_heading(),
        library: ROPE.to_owned(),
        user: user.to_owned(),
    }
}

/// The violation of a `README.md` whose sentence names `name` on the 0-based
/// line `index` of the entry.
fn stale_in_readme(index: usize, name: &str) -> Violation {
    Violation::Stale {
        document: Document::Readme,
        line: readme_heading() + 1 + index,
        library: ROPE.to_owned(),
        name: name.to_owned(),
    }
}

/// Each form of the entry of a library, with the users that its sentence names.
/// The line of each name is the 0-based line of the entry.
const SENTENCES: [(&str, &[(usize, &str)]); 13] = [
    // One name.
    ("Used by `kite`.", &[(0, "kite")]),
    // Two names.
    ("Used by `kite` and `lamp`.", &[(0, "kite"), (0, "lamp")]),
    // Three names, with and without an Oxford comma.
    (
        "Used by `kite`, `lamp`, and `moss`.",
        &[(0, "kite"), (0, "lamp"), (0, "moss")],
    ),
    (
        "Used by `kite`, `lamp` and `moss`.",
        &[(0, "kite"), (0, "lamp"), (0, "moss")],
    ),
    // Four names.
    (
        "Used by `kite`, `lamp`, `moss`, and `plum`.",
        &[(0, "kite"), (0, "lamp"), (0, "moss"), (0, "plum")],
    ),
    // Clauses between the names, and a sentence on two lines.
    (
        "Used by `kite`, which flies on it, and `lamp`, which hangs on it, and\nby `moss`.",
        &[(0, "kite"), (0, "lamp"), (1, "moss")],
    ),
    // A line break before the sentence, and one between its first two words.
    (
        "A library.\nUsed\nby `kite` and `lamp`.",
        &[(2, "kite"), (2, "lamp")],
    ),
    // A sentence between two others. The code span of the first one is not a name.
    (
        "The type `Rope.` is long. Used by `kite` and `lamp` to climb. It holds well.",
        &[(0, "kite"), (0, "lamp")],
    ),
    // A question mark and an exclamation mark before the sentence.
    (
        "A long rope? Used by `kite` and `lamp`.",
        &[(0, "kite"), (0, "lamp")],
    ),
    (
        "A long rope! Used by `kite` and `lamp`.",
        &[(0, "kite"), (0, "lamp")],
    ),
    // The sentence goes on to the end of its paragraph, thus the full stop of an
    // abbreviation hides no name.
    (
        "Used by `kite` (e.g. for its tests, vs. Rust) and `lamp`. See `moss` too.",
        &[(0, "kite"), (0, "lamp"), (0, "moss")],
    ),
    // A sentence with no full stop, before a list.
    (
        "A library. Used by `kite` and `lamp` to give:\n- The type `Knot`",
        &[(0, "kite"), (0, "lamp")],
    ),
    // The last paragraph of the entry, with markup, before a different one.
    (
        "It gives:\n- The type `Knot`\n\nUsed by [`kite`](src/kite/README.md) and **`lamp`**!\n\nSee `Knot`.",
        &[(3, "kite"), (3, "lamp")],
    ),
];

#[test]
fn a_new_user_that_no_sentence_names_is_missing() {
    let rope = normal(ROPE);
    for (entry, names) in SENTENCES {
        let mut crates: Vec<(&str, &str)> = names
            .iter()
            .filter(|(_, name)| *name != KITE)
            .map(|(_, name)| (*name, rope.as_str()))
            .collect();
        assert_eq!(readme_violations(&crates, entry), [], "{entry}");

        crates.push(("tent", &rope));
        assert_eq!(
            readme_violations(&crates, entry),
            [missing_in_readme("tent")],
            "{entry}"
        );
    }
}

#[test]
fn a_sentence_that_names_no_user_is_stale() {
    let rope = normal(ROPE);
    for (entry, names) in SENTENCES {
        for (line, gone) in names.iter().filter(|(_, name)| *name != KITE) {
            let crates: Vec<(&str, &str)> = names
                .iter()
                .filter(|(_, name)| *name != KITE && name != gone)
                .map(|(_, name)| (*name, rope.as_str()))
                .collect();
            assert_eq!(
                readme_violations(&crates, entry),
                [stale_in_readme(*line, gone)],
                "{entry}"
            );
        }
    }
}

#[test]
fn only_a_normal_or_a_build_dependency_makes_a_user_for_the_readme() {
    let crates = [("lamp", dev(ROPE)), ("moss", build(ROPE))];
    let crates: Vec<(&str, &str)> = crates.iter().map(|(name, t)| (*name, t.as_str())).collect();
    assert_eq!(readme_violations(&crates, "Used by `kite` and `moss`."), []);
    assert_eq!(
        readme_violations(&crates, "Used by `kite` and `lamp`."),
        [missing_in_readme("moss"), stale_in_readme(0, "lamp")]
    );
}

#[test]
fn a_heading_outside_the_shared_libraries_is_no_library() {
    let readme = format!(
        "# Tools\n\n### Before\n\n## Shared Libraries\n\n### rope\n{KITE_SENTENCE}\n\n\
         ## The tools\n\n### After\n"
    );
    let claude = format!("{CLAUDE_PREFIX}{KITE_ITEM}\n");
    let workspace = workspace(&[], &claude, &readme);
    let report = library_users::audit(workspace.path()).expect("the audit reaches a verdict");
    assert_eq!(
        report.lists(),
        [
            (Document::Claude, WIRE.to_owned()),
            (Document::Readme, ROPE.to_owned())
        ]
    );
}

// ---------------------------------------------------------------------------
// The refusals.
// ---------------------------------------------------------------------------

/// The refusal of a workspace with these two documents.
fn refusal(claude: &str, readme: &str) -> LibraryUsersError {
    let workspace = workspace(&[], claude, readme);
    match library_users::audit(workspace.path()) {
        Err(error) => error,
        Ok(report) => panic!("the audit gave a verdict on\n{claude}\n{readme}\n{report:?}"),
    }
}

/// A correct `CLAUDE.md`.
fn good_claude() -> String {
    format!("{CLAUDE_PREFIX}{KITE_ITEM}\n")
}

/// A correct `README.md`.
fn good_readme() -> String {
    format!("{README_PREFIX}{KITE_SENTENCE}\n")
}

#[test]
fn a_heading_with_no_list_is_a_refusal() {
    for body in [
        "",
        "All tools use it.",
        // The names in a paragraph.
        "`kite`.",
        // The names in a table and in a code block.
        "| Tool |\n| --- |\n| `kite` |",
        "```\n- `kite`\n```",
    ] {
        let error = refusal(&format!("{CLAUDE_PREFIX}{body}\n"), &good_readme());
        assert!(
            matches!(
                &error,
                LibraryUsersError::NoNames { document: Document::Claude, line, library }
                    if *line == claude_heading() && library == WIRE
            ),
            "{body}: {error}"
        );
    }
}

#[test]
fn a_list_in_a_block_quote_is_a_refusal() {
    let quote = "> ### Tools Currently Using rope\n>\n> - `gone` - an old tool";
    let error = refusal(&format!("{}\n{quote}\n", good_claude()), &good_readme());
    assert!(
        matches!(
            &error,
            LibraryUsersError::NoNames { document: Document::Claude, line, library }
                if *line == claude_heading() + 4 && library == ROPE
        ),
        "{error}"
    );
}

#[test]
fn an_entry_with_no_sentence_is_a_refusal() {
    for body in [
        "",
        "A library for `kite`.",
        // A sentence with no code span.
        "Used by all tools.",
        // A sentence that does not start with the two words.
        "It is used by `kite`.",
        "A library that is Used by `kite`.",
        "`rope` Used by `kite`.",
        // A sentence in a list item, and one in a code span.
        "It gives:\n- Used by `kite`",
        "`Used by` `kite`.",
    ] {
        let error = refusal(&good_claude(), &format!("{README_PREFIX}{body}\n"));
        assert!(
            matches!(
                &error,
                LibraryUsersError::NoNames { document: Document::Readme, line, library }
                    if *line == readme_heading() && library == ROPE
            ),
            "{body}: {error}"
        );
    }
}

#[test]
fn an_item_that_does_not_start_with_a_code_span_is_a_refusal() {
    for item in [
        "- lamp - the switch",
        "- the crate `lamp`",
        "-",
        "- - `lamp`",
    ] {
        let claude = format!("{CLAUDE_PREFIX}{KITE_ITEM}\n{item}\n");
        let error = refusal(&claude, &good_readme());
        assert!(
            matches!(
                &error,
                LibraryUsersError::NamelessItem { document: Document::Claude, line, library }
                    if *line == claude_heading() + 3 && library == WIRE
            ),
            "{item}: {error}"
        );
    }
}

#[test]
fn a_heading_that_names_no_member_is_a_refusal() {
    for (heading, expected) in [
        ("### Tools Currently Using wires", "wires"),
        ("### Tools Currently Using", ""),
        ("## Crates currently using `gone`", "gone"),
        ("#### Tools Currently Using wire and rope", "wire and rope"),
    ] {
        let claude = format!("{}\n{heading}\n\n{KITE_ITEM}\n", good_claude());
        let error = refusal(&claude, &good_readme());
        assert!(
            matches!(
                &error,
                LibraryUsersError::UnknownLibrary { document: Document::Claude, library, .. }
                    if library == expected
            ),
            "{heading}: {error}"
        );
    }
    for heading in ["### rope and wire", "#### More", "### gone", "> ## More"] {
        let readme = format!("{}\n{heading}\n\n{KITE_SENTENCE}\n", good_readme());
        let error = refusal(&good_claude(), &readme);
        assert!(
            matches!(
                &error,
                LibraryUsersError::UnknownLibrary {
                    document: Document::Readme,
                    ..
                }
            ),
            "{heading}: {error}"
        );
    }
}

#[test]
fn a_document_with_no_list_is_a_refusal() {
    // `## Shared Libraries` at the wrong level, with no entry, and in a code
    // block.
    let sentence = format!("### rope\n\n{KITE_SENTENCE}\n");
    for readme in [
        "# Tools\n".to_owned(),
        format!("# Tools\n\n### Shared Libraries\n\n{sentence}"),
        format!("## Shared Libraries\n\n## The tools\n\n{sentence}"),
        format!("```\n## Shared Libraries\n\n{sentence}```\n"),
    ] {
        let error = refusal(&good_claude(), &readme);
        assert!(
            matches!(
                &error,
                LibraryUsersError::NoLists {
                    document: Document::Readme
                }
            ),
            "{readme}: {error}"
        );
    }
    let error = refusal("# Guide\n\n- `kite`\n", &good_readme());
    assert!(
        matches!(
            &error,
            LibraryUsersError::NoLists {
                document: Document::Claude
            }
        ),
        "{error}"
    );
}

#[test]
fn a_document_that_the_guard_cannot_read_is_a_refusal() {
    for document in [Document::Claude, Document::Readme] {
        let workspace = workspace(&[], &good_claude(), &good_readme());
        std::fs::remove_file(workspace.path().join(document.file())).expect("remove the document");
        let error = library_users::audit(workspace.path()).expect_err("no document is a refusal");
        assert!(
            matches!(&error, LibraryUsersError::ReadDocument { path, .. } if path.ends_with(document.file())),
            "{error}"
        );
    }
}

#[test]
fn a_manifest_that_cargo_cannot_read_is_a_refusal() {
    let workspace = workspace(&[], &good_claude(), &good_readme());
    write(workspace.path(), "src/lamp/Cargo.toml", "[package\nname = ");
    let error = library_users::audit(workspace.path()).expect_err("a broken manifest is a refusal");
    assert!(matches!(&error, LibraryUsersError::Metadata(_)), "{error}");
}

// ---------------------------------------------------------------------------
// The report.
// ---------------------------------------------------------------------------

#[test]
fn the_report_gives_the_place_the_fact_and_the_repair_of_each_violation() {
    let both = format!("{}{}", normal(WIRE), dev(ROPE));
    let claude = format!("{CLAUDE_PREFIX}{KITE_ITEM}\n- `gone` - an old tool\n");
    let readme = format!("{README_PREFIX}Used by `kite` and `lamp`.\n");
    let workspace = workspace(&[("lamp", &both)], &claude, &readme);
    let report = library_users::audit(workspace.path()).expect("the audit reaches a verdict");
    assert_eq!(
        report.to_string(),
        "disagreements between the lists of the users of the shared libraries and cargo: 3\n\
         - CLAUDE.md:5: `lamp` depends on `wire`, and the list of `wire` does not name it. \
         Add `lamp` to the list.\n\
         - CLAUDE.md:8: the list of `wire` names `gone`, and `gone` is not a crate of this \
         workspace that depends on `wire`. Remove `gone` from the list.\n\
         - README.md:8: the list of `rope` names `lamp`, and `lamp` is not a crate of this \
         workspace that depends on `rope`. Each code span from `Used by` to the end of the \
         paragraph is the name of a user, and a dev-dependency makes no user here. Remove `lamp` \
         from the list."
    );
}

#[test]
fn each_refusal_gives_the_fact_and_the_next_step() {
    let rows = [
        (
            "# Guide\n".to_owned(),
            good_readme(),
            "CLAUDE.md has no list of the users of a library, so the guard proves nothing. \
             Write a heading `### Tools Currently Using <library>`, with its list",
        ),
        (
            good_claude(),
            "# Tools\n".to_owned(),
            "README.md has no list of the users of a library, so the guard proves nothing. \
             Write a heading `### <library>` below `## Shared Libraries`, with its list",
        ),
        (
            format!(
                "{}\n### Tools Currently Using gone\n\n{KITE_ITEM}\n",
                good_claude()
            ),
            good_readme(),
            "CLAUDE.md:9: the heading is for the library `gone`, and the workspace has no \
             member of that name. Write a heading `### Tools Currently Using <library>`, or \
             remove the heading",
        ),
        (
            good_claude(),
            format!("{}\n### gone\n\n{KITE_SENTENCE}\n", good_readme()),
            "README.md:10: the heading is for the library `gone`, and the workspace has no \
             member of that name. Write a heading `### <library>` below `## Shared Libraries`, \
             or remove the heading",
        ),
        (
            CLAUDE_PREFIX.to_owned(),
            good_readme(),
            "CLAUDE.md:5: the entry of `wire` has no list of its users that the guard can read. \
             Write one top-level list item for each user: \"- `<crate>` - <what it uses>\". If \
             the library has no user, remove the heading",
        ),
        (
            good_claude(),
            README_PREFIX.to_owned(),
            "README.md:7: the entry of `rope` has no list of its users that the guard can read. \
             Write a paragraph with the sentence \"Used by `<crate>`, `<crate>`, and \
             `<crate>`.\". If the library has no user, remove the heading",
        ),
        (
            format!("{CLAUDE_PREFIX}- lamp\n"),
            good_readme(),
            "CLAUDE.md:7: an item of the list of the users of `wire` does not start with a code \
             span. Write one top-level list item for each user: \"- `<crate>` - <what it uses>\"",
        ),
    ];
    for (claude, readme, expected) in rows {
        assert_eq!(refusal(&claude, &readme).to_string(), expected);
    }
}

#[test]
fn a_clean_report_gives_the_number_of_the_lists() {
    let workspace = workspace(&[], &good_claude(), &good_readme());
    let report = library_users::audit(workspace.path()).expect("the audit reaches a verdict");
    assert_eq!(
        report.to_string(),
        "each of the 2 lists of the users of a shared library agrees with cargo"
    );
}

// ---------------------------------------------------------------------------
// This repository.
// ---------------------------------------------------------------------------

/// The libraries whose users each document must list. A list that leaves its
/// document leaves the guard too, thus this test names each list one more time.
/// A new list needs no entry here.
const LISTS: [(Document, &[&str]); 2] = [
    (
        Document::Claude,
        &[
            "altscreen",
            "durations",
            "ghrest",
            "proven",
            "shellquote",
            "shellsetup",
            "stopsignals",
            "sysclip",
            "termbar",
            "termvideo",
            "testcolor",
            "testwait",
            "ttydetach",
        ],
    ),
    (
        Document::Readme,
        &[
            "clipboardmon",
            "durations",
            "filewalker",
            "gitscratch",
            "modtree",
            "nle-plugin-guest",
            "nle-plugins",
            "portplz-core",
            "proven",
            "repowalker",
            "runlimit",
            "termvideo",
            "ttydetach",
        ],
    ),
];

#[test]
fn each_list_of_this_repository_agrees_with_cargo() {
    let report = library_users::audit(&repository_root())
        .unwrap_or_else(|error| panic!("the audit reaches no verdict: {error}"));
    assert!(report.is_compliant(), "{report}");
    for (document, libraries) in LISTS {
        for library in libraries {
            assert!(
                report.lists().contains(&(document, (*library).to_owned())),
                "{document} has no list of the users of `{library}`"
            );
        }
    }
}

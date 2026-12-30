//! Guard tests for `repo_guards::meminfo_wall::audit`.
//!
//! Each test builds a real workspace on disk and gives it to the real `audit()`:
//! the list of the members, the walk of the source, the parse, and the rules
//! together. One fixture holds one syntactic form.
//!
//! Parallel safety: each fixture lives in its own `tempfile::TempDir`.

use std::path::Path;

use crate::support::{repository_root, write};
use meminfo::Key;
use repo_guards::meminfo_wall::{self, Form, MeminfoWallError};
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

/// The findings for a workspace with `files`.
fn reported(files: &[(&str, &str)]) -> Vec<(String, usize, Form)> {
    let dir = workspace(files);
    let report = meminfo_wall::audit(dir.path()).expect("the audit reaches a verdict");
    assert!(!report.files().is_empty(), "the audit read nothing");
    assert_eq!(report.is_compliant(), report.offenders().is_empty());
    report
        .offenders()
        .iter()
        .map(|offender| {
            let path = offender.path().to_string_lossy().replace('\\', "/");
            (path, offender.line(), offender.form())
        })
        .collect()
}

/// One syntactic form: its name, the text of a library, and the findings as lines
/// and forms.
type Case<'a> = (&'a str, &'a str, &'a [(usize, Form)]);

/// Asserts that each library of `cases` gives exactly its findings.
fn assert_reports(cases: &[Case]) {
    let mut wrong = Vec::new();
    for (name, source, expected) in cases {
        let expected: Vec<_> = expected
            .iter()
            .map(|(line, form)| (LIBRARY.to_owned(), *line, *form))
            .collect();
        let found = reported(&[(LIBRARY, source)]);
        if found != expected {
            wrong.push(format!("{name}: got {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_literal_that_names_the_file_is_refused() {
    assert_reports(&[
        (
            "a constant",
            "/// The file.\nconst FILE: &str = \"/proc/meminfo\";",
            &[(2, Form::File)],
        ),
        (
            "a script in the body of a macro",
            "fn script() -> String {\n    format!(\"cat /proc/meminfo; echo {}\", 1)\n}",
            &[(2, Form::File)],
        ),
        (
            "a path below a root",
            "fn file(root: &Path) -> PathBuf { root.join(\"proc/meminfo\") }",
            &[(1, Form::File)],
        ),
        (
            "the name of the file alone",
            "fn file(proc: &Path) -> PathBuf { proc.join(\"meminfo\") }",
            &[(1, Form::File)],
        ),
        (
            "a format with a directory",
            "fn file(proc: &str) -> String { format!(\"{proc}/meminfo\") }",
            &[(1, Form::File)],
        ),
        (
            "a byte string",
            "const FILE: &[u8] = b\"/proc/meminfo\";",
            &[(1, Form::File)],
        ),
        (
            "a C string",
            "const FILE: &CStr = c\"/proc/meminfo\";",
            &[(1, Form::File)],
        ),
        (
            "a raw string",
            "const FILE: &str = r#\"/proc/meminfo\"#;",
            &[(1, Form::File)],
        ),
        (
            "an escape",
            "const FILE: &str = \"/proc/mem\\u{69}nfo\";",
            &[(1, Form::File)],
        ),
        (
            "an associated constant",
            "struct Host;\nimpl Host {\n    const FILE: &'static str = \"/proc/meminfo\";\n}",
            &[(3, Form::File)],
        ),
        (
            "the argument of an attribute",
            "#[arg(help = \"Read /proc/meminfo\")]\nstruct Flag;",
            &[(1, Form::File)],
        ),
        (
            "an item in the body of a macro",
            "thread_local! {\n    static FILE: &str = \"/proc/meminfo\";\n}",
            &[(2, Form::File)],
        ),
    ]);
}

#[test]
fn a_literal_that_is_the_name_of_a_line_is_refused() {
    assert_reports(&[
        (
            "an argument",
            "fn total(text: &str) -> u64 { value(text, \"MemTotal\") }",
            &[(1, Form::Key)],
        ),
        (
            "a name with a colon",
            "fn dirty(line: &str) -> Option<&str> { line.strip_prefix(\"Dirty:\") }",
            &[(1, Form::Key)],
        ),
        (
            "a name with spaces and a colon",
            "const LINE: &str = \" Writeback: \";",
            &[(1, Form::Key)],
        ),
        (
            "a byte string",
            "const LINE: &[u8] = b\"MemAvailable\";",
            &[(1, Form::Key)],
        ),
        (
            "the pattern of a match",
            "fn known(name: &str) -> bool {\n    match name {\n        \"Dirty\" => true,\n        \
             _ => false,\n    }\n}",
            &[(3, Form::Key)],
        ),
        (
            "the body of a macro",
            "fn known(name: &str) -> bool { matches!(name, \"MemTotal\" | \"Dirty\") }",
            &[(1, Form::Key), (1, Form::Key)],
        ),
    ]);
}

/// The crate `meminfo` owns the list of the names, thus a new key needs no change of
/// the guard.
#[test]
fn the_name_of_each_key_is_refused() {
    for key in Key::ALL {
        let source = format!("const LINE: &str = \"{key}\";");
        assert_eq!(
            reported(&[(LIBRARY, &source)]),
            [(LIBRARY.to_owned(), 1, Form::Key)],
            "{key}"
        );
    }
}

#[test]
fn the_reader_of_procfs_is_refused() {
    assert_reports(&[
        (
            "a full path",
            "fn dirty() -> u64 { procfs::Meminfo::current().unwrap().dirty }",
            &[(1, Form::Reader)],
        ),
        ("an import", "use procfs::Meminfo;", &[(1, Form::Reader)]),
        (
            "an import with a different name",
            "use procfs::{\n    Current,\n    Meminfo as Memory,\n};",
            &[(3, Form::Reader)],
        ),
        (
            "the body of a macro",
            "fn show() { dbg!(procfs::Meminfo::current()); }",
            &[(1, Form::Reader)],
        ),
    ]);
}

#[test]
fn prose_the_shared_crate_and_a_different_word_are_clean() {
    assert_reports(&[
        (
            "doc comments and a comment",
            "//! Reads /proc/meminfo.\n\n/// `MemTotal` of `/proc/meminfo`.\n// \"MemTotal\"\n\
             pub fn total() {}",
            &[],
        ),
        (
            "a doc comment in the body of a macro",
            "flags! {\n    /// Reads /proc/meminfo.\n    Total => 1\n}",
            &[],
        ),
        (
            "the shared crate",
            "fn dirty(text: &str) -> u64 { meminfo::kib(text, meminfo::Key::Dirty).unwrap() }\n\
             const FILE: &str = meminfo::PATH;",
            &[],
        ),
        (
            "a longer word",
            "const NAMES: [&str; 3] = [\"meminfos\", \"my_meminfo\", \"/proc/meminfo2\"];",
            &[],
        ),
        (
            "a name in a sentence, a different line, and a different case",
            "const TEXTS: [&str; 4] = [\"Dirty pages\", \"WritebackTmp\", \"dirty\", \"Dirty::\"];",
            &[],
        ),
        ("a different type", "struct MeminfoError;", &[]),
    ]);
}

/// A test writes the text of the file as sample data.
#[test]
fn test_code_is_clean() {
    let copy = "const FILE: &str = \"/proc/meminfo\";\nconst LINE: &str = \"Dirty\";\n\
                use procfs::Meminfo;\n";
    let module = format!("#[cfg(test)]\nmod tests {{\n{copy}}}\n");
    let import = "#[cfg(test)]\nuse procfs::Meminfo;\n";
    let method = "struct Host;\nimpl Host {\n    #[cfg(test)]\n    fn file() -> &'static str { \
                  \"/proc/meminfo\" }\n}\n";
    for files in [
        vec![(LIBRARY, module.as_str())],
        vec![(LIBRARY, import)],
        vec![(LIBRARY, method)],
        vec![("src/one/tests/integration/main.rs", copy)],
        vec![
            (LIBRARY, "#[cfg(test)]\nmod tests;\n"),
            ("src/one/src/tests.rs", copy),
        ],
    ] {
        assert_eq!(reported(&files), [], "{files:?}");
    }
    // The same text in product code gives each finding.
    assert_eq!(
        reported(&[(LIBRARY, copy)]),
        [
            (LIBRARY.to_owned(), 1, Form::File),
            (LIBRARY.to_owned(), 2, Form::Key),
            (LIBRARY.to_owned(), 3, Form::Reader),
        ]
    );
}

#[test]
fn the_crate_and_the_guard_are_not_read() {
    let source = "const FILE: &str = \"/proc/meminfo\";\n";
    let guard = "src/repo-guards/src/meminfo_wall.rs";
    let dir = workspace(&[
        ("src/meminfo/src/lib.rs", source),
        ("src/repo-guards/src/lib.rs", "pub mod meminfo_wall;\n"),
        (guard, source),
        // The name of this crate only starts with the name of the owner.
        ("src/meminfos/src/lib.rs", source),
    ]);
    let report = meminfo_wall::audit(dir.path()).expect("a verdict");
    let expected = [
        "src/meminfos/src/lib.rs",
        LIBRARY,
        "src/repo-guards/src/lib.rs",
    ];
    assert_eq!(report.files(), expected.map(Path::new));
    let found: Vec<&Path> = report
        .offenders()
        .iter()
        .map(meminfo_wall::Offender::path)
        .collect();
    assert_eq!(found, [Path::new("src/meminfos/src/lib.rs")], "{report}");
}

#[test]
fn a_file_that_does_not_parse_is_refused() {
    let dir = workspace(&[(LIBRARY, "fn show( {")]);
    let error = meminfo_wall::audit(dir.path()).expect_err("a refusal");
    assert!(matches!(error, MeminfoWallError::Source(_)), "{error}");
    assert!(error.to_string().contains(LIBRARY), "{error}");
}

#[test]
fn the_report_names_the_place_and_the_remedy() {
    let dir = workspace(&[(LIBRARY, "\nconst LINE: &str = \"Dirty\";\n")]);
    let text = meminfo_wall::audit(dir.path())
        .expect("a verdict")
        .to_string();
    let place = format!("{LIBRARY}:2: {}", Form::Key);
    for part in [place.as_str(), "`meminfo::kib`", "`meminfo::PATH`"] {
        assert!(text.contains(part), "{part:?} is not in: {text}");
    }
}

/// Only the crate `meminfo` reads `/proc/meminfo` in this workspace.
#[test]
fn this_workspace_reads_the_memory_values_only_through_meminfo() {
    let report = meminfo_wall::audit(&repository_root()).expect("the audit reaches a verdict");

    assert!(report.is_compliant(), "{report}");
    for tool in ["src/drun/src/survey.rs", "src/glance/src/procfs.rs"] {
        assert!(
            report.files().iter().any(|file| file == Path::new(tool)),
            "the guard did not read {tool}"
        );
    }
}

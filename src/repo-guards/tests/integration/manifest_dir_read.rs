//! Tests of `repo_guards::manifest_dir_read`.
//!
//! Each fixture is a workspace on disk, and the real `audit_with` reads it. The
//! positive fixtures hold one syntactic form each, because each form is a
//! separate way for a matcher to miss a read. The negative fixtures hold a read
//! at run time, a read of a different variable, and prose.
//!
//! The guard reads this file too, thus each fixture source is a string.
//!
//! Parallel safety: each fixture is in a temporary directory of its own.

use crate::support::{repository_root, write};
use repo_guards::cache_records::{CacheRecordsError, RECORD_FILE};
use repo_guards::git_env_sweep::GitEnvSweepError;
use repo_guards::manifest_dir_read::{
    audit, audit_with, AllowedRead, ManifestDirReadError, Report,
};
use tempfile::TempDir;

/// The source file of the fixture package.
const LIBRARY: &str = "src/one/src/lib.rs";

/// The variable that the forms read.
const DIRECTORY: &str = "CARGO_MANIFEST_DIR";

/// The allow list of the fixtures.
const ALLOWED: [AllowedRead; 1] = [AllowedRead {
    file: LIBRARY,
    variable: DIRECTORY,
    record: "one: a program reads its directory",
}];

/// A record file that holds the record of [`ALLOWED`].
const RECORDS: &str = "# Cache\n\n## Recorded exceptions\n\n### `one`: a program reads its directory\n\n- **Reason:** a test.\n";

/// A source that reads the directory at compile time.
const READ: &str = "pub fn f() -> &'static str {\n    env!(\"CARGO_MANIFEST_DIR\")\n}\n";

/// A workspace with one package, whose file `src/lib.rs` holds `source`.
fn workspace(source: &str) -> TempDir {
    let temp = TempDir::new().expect("create the temporary directory");
    let root = temp.path();
    write(root, "Cargo.toml", "[workspace]\nmembers = [\"src/*\"]\n");
    write(root, RECORD_FILE, RECORDS);
    write(
        root,
        "src/one/Cargo.toml",
        "[package]\nname = \"one\"\nedition = \"2021\"\n",
    );
    write(root, LIBRARY, source);
    temp
}

/// The verdict about `temp` with the allow list `allowed`.
fn verdict(temp: &TempDir, allowed: &[AllowedRead]) -> Report {
    audit_with(temp.path(), allowed).expect("the audit reaches a verdict")
}

/// Each read that the audit refuses in `source`, as its line and its variable.
fn reads(source: &str) -> Vec<(usize, &'static str)> {
    let report = verdict(&workspace(source), &[]);
    assert_eq!(report.files_examined(), 1);
    report
        .offenders()
        .iter()
        .map(|offender| (offender.line, offender.variable))
        .collect()
}

#[test]
fn a_read_in_a_function_is_refused() {
    assert_eq!(reads(READ), [(2, DIRECTORY)]);
}

#[test]
fn a_read_in_a_constant_is_refused() {
    assert_eq!(
        reads("const DIR: &str = env!(\"CARGO_MANIFEST_DIR\");\n"),
        [(1, DIRECTORY)]
    );
}

#[test]
fn a_read_in_a_test_module_is_refused() {
    let source = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        let _ = env!(\"CARGO_MANIFEST_DIR\");\n    }\n}\n";
    assert_eq!(reads(source), [(5, DIRECTORY)]);
}

#[test]
fn a_read_inside_concat_is_refused() {
    let source =
        "const FILE: &str = concat!(\n    env!(\"CARGO_MANIFEST_DIR\"),\n    \"/x.json\"\n);\n";
    assert_eq!(reads(source), [(2, DIRECTORY)]);
}

/// The other places and spellings of the same read.
#[test]
fn each_other_form_of_the_read_is_refused() {
    for source in [
        // An include, which has the same cost as a constant.
        r#"const T: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/x"));"#,
        // An attribute, which a walk of the expressions does not enter.
        r#"#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md"))]"#,
        // The body of a macro definition.
        r#"macro_rules! dir { () => { env!("CARGO_MANIFEST_DIR") }; }"#,
        // The other macro, the paths of the macro, and the other delimiters.
        r#"const D: Option<&str> = option_env!("CARGO_MANIFEST_DIR");"#,
        r#"const D: &str = std::env!("CARGO_MANIFEST_DIR");"#,
        r#"const D: &str = ::core::env!["CARGO_MANIFEST_DIR"];"#,
        r#"const D: &str = env! { "CARGO_MANIFEST_DIR" };"#,
        r#"const D: &str = r#env!("CARGO_MANIFEST_DIR");"#,
        // The other spellings of the argument.
        r#"const D: &str = env!("CARGO_MANIFEST_DIR", "cargo sets it");"#,
        r##"const D: &str = env!(r#"CARGO_MANIFEST_DIR"#);"##,
        r#"const D: &str = env!("\x43ARGO_MANIFEST_DIR");"#,
        r#"const D: &str = env!(concat!("CARGO_", "MANIFEST_DIR"));"#,
    ] {
        assert_eq!(reads(source), [(1, DIRECTORY)], "{source}");
    }
}

/// The walk finds the reads of one level before the reads in its groups, thus
/// their order needs a sort.
#[test]
fn the_reads_of_a_file_are_in_the_order_of_their_lines() {
    let source = format!("{READ}const DIR: &str = env!(\"CARGO_MANIFEST_DIR\");\n");
    assert_eq!(reads(&source), [(2, DIRECTORY), (4, DIRECTORY)]);
}

#[test]
fn a_read_of_the_path_of_the_manifest_is_refused() {
    assert_eq!(
        reads(r#"const FILE: &str = env!("CARGO_MANIFEST_PATH");"#),
        [(1, "CARGO_MANIFEST_PATH")]
    );
}

#[test]
fn source_that_reads_no_path_of_the_checkout_at_compile_time_is_compliant() {
    for source in [
        // A read at run time.
        r#"pub fn f() -> Option<std::ffi::OsString> { std::env::var_os("CARGO_MANIFEST_DIR") }"#,
        r#"pub fn f() { assert!(std::env::var("CARGO_MANIFEST_DIR").is_ok()); }"#,
        // A different variable, also with the name in its message.
        r#"const V: &str = env!("CARGO_PKG_VERSION");"#,
        r#"const V: &str = env!("CARGO_PKG_VERSION", "CARGO_MANIFEST_DIR");"#,
        r#"const V: &str = env!("MY_CARGO_MANIFEST_DIR");"#,
        // Prose, and Rust in a string.
        "// env!(\"CARGO_MANIFEST_DIR\")\n",
        "/// env!(\"CARGO_MANIFEST_DIR\")\npub fn f() {}\n",
        r##"const S: &str = r#"env!("CARGO_MANIFEST_DIR")"#;"##,
        // A macro with a different name, and a function with the name `env`.
        r#"pub fn f() { print!("CARGO_MANIFEST_DIR"); }"#,
        r#"pub fn f(c: &mut std::process::Command) { c.env("CARGO_MANIFEST_DIR", "x"); }"#,
    ] {
        assert_eq!(reads(source), [], "{source}");
    }
}

/// The set of files holds the tests of a package, where most of the reads were.
#[test]
fn a_read_in_an_integration_test_is_refused() {
    let temp = workspace("");
    write(temp.path(), "src/one/tests/integration/main.rs", READ);
    let report = verdict(&temp, &[]);
    let files: Vec<_> = report.offenders().iter().map(|o| o.file.clone()).collect();
    assert_eq!(
        files,
        [std::path::Path::new("src/one/tests/integration/main.rs")]
    );
    assert!(!report.is_compliant());
}

#[test]
fn a_source_file_that_does_not_parse_is_a_refusal() {
    let broken = "pub fn f( {\n";
    let library = workspace(broken);
    let test = workspace("");
    write(test.path(), "src/one/tests/cli.rs", broken);
    for temp in [library, test] {
        let error = audit_with(temp.path(), &[]).expect_err("no parse is a refusal");
        assert!(
            matches!(
                error,
                ManifestDirReadError::Sources(GitEnvSweepError::ParseSource { .. })
            ),
            "{error}"
        );
    }
}

#[test]
fn an_empty_set_of_files_is_a_refusal() {
    let temp = workspace("");
    std::fs::remove_file(temp.path().join(LIBRARY)).expect("remove the only source file");
    let error = audit_with(temp.path(), &[]).expect_err("no file is a refusal");
    assert!(
        matches!(
            error,
            ManifestDirReadError::Sources(GitEnvSweepError::NoSourceFiles { .. })
        ),
        "{error}"
    );
}

#[test]
fn a_record_file_that_the_guard_cannot_use_is_a_refusal() {
    let temp = workspace("");
    write(temp.path(), RECORD_FILE, "# Cache\n");
    let error = audit_with(temp.path(), &[]).expect_err("no section is a refusal");
    assert!(
        matches!(
            error,
            ManifestDirReadError::Records(CacheRecordsError::NoSection)
        ),
        "{error}"
    );
}

#[test]
fn an_allowed_read_with_a_record_is_compliant() {
    let report = verdict(&workspace(READ), &ALLOWED);
    assert!(report.is_compliant(), "{report}");
}

/// An entry excuses one variable in one file, and nothing more.
#[test]
fn an_entry_excuses_only_its_own_variable_and_file() {
    let temp = workspace(&format!(
        "{READ}const FILE: &str = env!(\"CARGO_MANIFEST_PATH\");\n"
    ));
    write(temp.path(), "src/one/src/other.rs", READ);
    let report = verdict(&temp, &ALLOWED);
    let refused: Vec<_> = report
        .offenders()
        .iter()
        .map(|o| (o.file.to_string_lossy().into_owned(), o.variable))
        .collect();
    assert_eq!(
        refused,
        [
            (LIBRARY.to_owned(), "CARGO_MANIFEST_PATH"),
            ("src/one/src/other.rs".to_owned(), DIRECTORY),
        ]
    );
    assert_eq!(report.stale(), []);
}

#[test]
fn a_stale_entry_is_refused() {
    for source in [
        "",
        // The entry names a different variable, or the read is at run time.
        r#"const FILE: &str = env!("CARGO_PKG_NAME");"#,
        r#"pub fn f() -> bool { std::env::var_os("CARGO_MANIFEST_DIR").is_some() }"#,
    ] {
        let report = verdict(&workspace(source), &ALLOWED);
        assert_eq!(report.stale(), ALLOWED, "{source}");
        assert!(!report.is_compliant());
    }
}

#[test]
fn an_entry_with_no_record_is_refused() {
    let temp = workspace(READ);
    write(
        temp.path(),
        RECORD_FILE,
        "## Recorded exceptions\n\n### `one`: a different pattern\n",
    );
    let report = verdict(&temp, &ALLOWED);
    assert_eq!(report.unrecorded(), ALLOWED);
    assert!(!report.is_compliant());
}

#[test]
fn the_message_names_each_fault_and_gives_the_correction() {
    let temp = workspace("");
    write(temp.path(), RECORD_FILE, "## Recorded exceptions\n");
    write(temp.path(), "src/one/src/other.rs", READ);
    let message = verdict(&temp, &ALLOWED).to_string();
    for part in [
        "src/one/src/other.rs:2",
        "std::env::var_os",
        // The stale entry, and the entry with no record.
        "does not read CARGO_MANIFEST_DIR",
        "### one: a program reads its directory",
        "ALLOWED_READS",
        RECORD_FILE,
    ] {
        assert!(message.contains(part), "no {part:?} in:\n{message}");
    }
}

#[test]
fn this_workspace_reads_no_path_of_the_checkout_at_compile_time() {
    let report = audit(&repository_root()).expect("the audit reaches a verdict");
    assert!(report.is_compliant(), "{report}");
    assert!(
        report.files_examined() > 500,
        "the audit read only {} files",
        report.files_examined()
    );
}

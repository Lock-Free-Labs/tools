//! Guard tests for `repo_guards::sparkline_wall::audit`.
//!
//! Each test builds a real workspace on disk and gives it to the real `audit()`:
//! the list of the members, the walk of the source, the parse, and the rules
//! together. One fixture holds one syntactic form.
//!
//! This file is in the read set of the guard, and rule 2 includes test code. Thus
//! no constant here holds a row of glyphs, and each fixture is a string in a
//! test function.
//!
//! Parallel safety: each fixture lives in its own `tempfile::TempDir`.

use std::fs;
use std::path::Path;

use crate::support::repository_root;
use repo_guards::git_env_sweep::GitEnvSweepError;
use repo_guards::sparkline_wall::{self, Form, SparklineWallError};
use tempfile::TempDir;

/// The library root of the one member of a fixture.
const LIBRARY: &str = "src/one/src/lib.rs";

/// Write `contents` to `root/relative`, and make the parent directories.
fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    let parent = path.parent().expect("a path with a parent");
    fs::create_dir_all(parent)
        .unwrap_or_else(|error| panic!("cannot create {}: {error}", parent.display()));
    fs::write(&path, contents)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
}

/// Build a workspace with the member `one`, an empty library, and `files`.
fn workspace(files: &[(&str, &str)]) -> TempDir {
    let directory = TempDir::new().expect("a temp dir");
    let root = directory.path();
    write(root, "Cargo.toml", "[workspace]\nmembers = [\"src/*\"]\n");
    write(
        root,
        "src/one/Cargo.toml",
        "[package]\nname = \"one\"\nedition = \"2021\"\n",
    );
    write(root, LIBRARY, "");
    for (relative, contents) in files {
        write(root, relative, contents);
    }
    directory
}

/// The tables that the audit reports for a workspace with `files`.
fn reported(files: &[(&str, &str)]) -> Vec<(String, usize, Form)> {
    let workspace = workspace(files);
    let report = sparkline_wall::audit(workspace.path()).expect("the audit reaches a verdict");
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

/// Asserts that a library with `source` gives exactly the tables `expected`, as
/// lines and forms.
fn assert_reports(source: &str, expected: &[(usize, Form)]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|(line, form)| (LIBRARY.to_owned(), *line, *form))
        .collect();
    assert_eq!(
        reported(&[(LIBRARY, source)]),
        expected,
        "for the source:\n{source}"
    );
}

/// Asserts that a library with `source` gives no table.
fn assert_clean(source: &str) {
    assert_reports(source, &[]);
}

// ---------------------------------------------------------------------------
// Rule 1: an array of glyphs, test code included.
// ---------------------------------------------------------------------------

#[test]
fn refuses_a_const_array() {
    assert_reports(
        "/// The bars.\nconst BARS: [char; 3] = ['▁', '▄', '▇'];",
        &[(2, Form::Array)],
    );
}

#[test]
fn refuses_a_static_array() {
    assert_reports(
        "static BARS: &[char] = &['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];",
        &[(1, Form::Array)],
    );
}

#[test]
fn refuses_an_array_in_the_body_of_a_function() {
    assert_reports(
        "fn bar(level: usize) -> char {\n    let bars = ['▁', '▂', '▃'];\n    bars[level]\n}",
        &[(2, Form::Array)],
    );
}

#[test]
fn refuses_an_array_in_an_associated_constant() {
    assert_reports(
        "struct Bars;\nimpl Bars {\n    const ALL: [char; 3] = ['▁', '▂', '▃'];\n}",
        &[(3, Form::Array)],
    );
}

#[test]
fn refuses_an_array_in_test_code() {
    assert_reports(
        "#[cfg(test)]\nmod tests {\n    const BARS: [char; 3] = ['▁', '▂', '▃'];\n}",
        &[(3, Form::Array)],
    );
    assert_eq!(
        reported(&[(
            "src/one/tests/cli.rs",
            "#[test]\nfn draws() {\n    let bars = ['▁', '▂', '▃'];\n}",
        )]),
        [("src/one/tests/cli.rs".to_owned(), 3, Form::Array)]
    );
}

#[test]
fn refuses_an_array_that_spells_the_glyphs_as_escapes() {
    assert_reports(
        r"const BARS: [char; 3] = ['\u{2581}', '\u{2582}', '\u{2583}'];",
        &[(1, Form::Array)],
    );
}

#[test]
fn counts_the_full_block_as_a_glyph() {
    assert_reports(
        "const TOP: [char; 3] = ['▆', '▇', '█'];\nfn row() -> &'static str {\n    \"▆▇█\"\n}",
        &[(1, Form::Array), (3, Form::Text)],
    );
}

#[test]
fn refuses_an_array_that_holds_the_glyphs_in_its_elements() {
    assert_reports(
        "const BARS: [(f64, char); 3] = [(0.0, '▁'), (0.5, '▄'), (1.0, '▇')];",
        &[(1, Form::Array)],
    );
}

#[test]
fn refuses_each_inner_array_one_time() {
    assert_reports(
        "const BARS: [[char; 3]; 2] = [\n    ['▁', '▂', '▃'],\n    ['▅', '▆', '▇'],\n];",
        &[(2, Form::Array), (3, Form::Array)],
    );
}

#[test]
fn refuses_a_vec_of_glyphs() {
    assert_reports(
        "fn bars() -> Vec<char> {\n    vec!['▁', '▂', '▃']\n}",
        &[(2, Form::Array)],
    );
    assert_reports(
        "fn bars() -> Vec<char> {\n    vec!('▁', '▂', '▃')\n}",
        &[(2, Form::Array)],
    );
    assert_reports(
        "fn bars() -> Vec<char> {\n    std::vec!['▁', '▂', '▃']\n}",
        &[(2, Form::Array)],
    );
}

#[test]
fn refuses_an_array_in_the_body_of_a_macro_call() {
    assert_reports(
        "fn check(glyph: char) {\n    assert!(\n        ['▁', '▂', '▃'].contains(&glyph)\n    );\n}",
        &[(3, Form::Array)],
    );
}

// ---------------------------------------------------------------------------
// Rule 2: a constant that holds a string of glyphs, test code included.
// ---------------------------------------------------------------------------

#[test]
fn refuses_a_const_string_in_a_test_module() {
    assert_reports(
        "#[cfg(test)]\nmod tests {\n    const BARS: &str = \"▁▂▃▄▅▆▇\";\n}",
        &[(3, Form::Constant)],
    );
}

#[test]
fn refuses_a_static_string_in_a_tests_file() {
    assert_eq!(
        reported(&[("src/one/tests/cli.rs", "static BARS: &str = \"▁▂▃▄▅▆▇\";",)]),
        [("src/one/tests/cli.rs".to_owned(), 1, Form::Constant)]
    );
}

#[test]
fn refuses_a_const_string_in_product_code_one_time() {
    assert_reports("const BARS: &str = \"▁▂▃▄▅▆▇\";", &[(1, Form::Constant)]);
}

#[test]
fn refuses_a_row_of_a_golden_frame_in_a_constant() {
    assert_reports(
        "#[cfg(test)]\nconst FRAME: [&str; 2] = [\n    \"HOST  RECENT\",\n    \"a     ▁▅▃▇\",\n];",
        &[(4, Form::Constant)],
    );
}

#[test]
fn refuses_a_constant_inside_a_test_function_an_impl_and_a_trait() {
    assert_reports(
        "#[cfg(test)]\nfn draws() {\n    const BARS: &str = \"▁▂▃\";\n}",
        &[(3, Form::Constant)],
    );
    assert_reports(
        "#[cfg(test)]\nimpl Row {\n    const BARS: &str = \"▁▂▃\";\n}",
        &[(3, Form::Constant)],
    );
    assert_reports(
        "#[cfg(test)]\ntrait Bars {\n    const ALL: &'static str = \"▁▂▃\";\n}",
        &[(3, Form::Constant)],
    );
}

#[test]
fn refuses_a_static_in_a_macro_that_holds_items() {
    assert_reports(
        "#[cfg(test)]\nmod tests {\n    thread_local! {\n        static BARS: String = \"▁▂▃\".to_owned();\n    }\n}",
        &[(4, Form::Constant)],
    );
}

// ---------------------------------------------------------------------------
// Rule 3: a string of glyphs in product code.
// ---------------------------------------------------------------------------

#[test]
fn refuses_a_string_in_a_function_that_is_not_a_test() {
    assert_reports(
        "fn bar(level: usize) -> Option<char> {\n    \"▁▂▃▄▅▆▇\".chars().nth(level)\n}",
        &[(2, Form::Text)],
    );
}

#[test]
fn refuses_a_string_in_a_macro_call_of_product_code() {
    assert_reports(
        "fn help() {\n    println!(\"the bars are {}\", \"▁▂▃\");\n}",
        &[(2, Form::Text)],
    );
}

#[test]
fn refuses_each_kind_of_string_literal() {
    assert_reports(
        "fn bars() {\n    let _ = r\"▁▂▃\";\n    let _ = c\"▁▂▃\";\n    let _ = \"\\u{2581}\\u{2582}\\u{2583}\";\n    let _ = b\"\\xe2\\x96\\x81\\xe2\\x96\\x82\\xe2\\x96\\x83\";\n}",
        &[
            (2, Form::Text),
            (3, Form::Text),
            (4, Form::Text),
            (5, Form::Text),
        ],
    );
}

#[test]
fn refuses_a_string_in_an_attribute_of_product_code() {
    assert_reports(
        "#[command(about = \"draws ▁▂▃\")]\nstruct Cli;",
        &[(1, Form::Text)],
    );
}

#[test]
fn refuses_a_string_in_code_that_a_feature_also_compiles() {
    assert_reports(
        "#[cfg(any(test, feature = \"testing\"))]\nfn bars() -> &'static str {\n    \"▁▂▃\"\n}",
        &[(3, Form::Text)],
    );
    assert_reports(
        "#[cfg(not(test))]\nfn bars() -> &'static str {\n    \"▁▂▃\"\n}",
        &[(3, Form::Text)],
    );
}

#[test]
fn refuses_a_string_after_a_test_item() {
    assert_reports(
        "#[cfg(test)]\nfn draws() {\n    let _ = \"▁▂▃\";\n}\nfn bars() {\n    let _ = \"▁▂▃\";\n}",
        &[(6, Form::Text)],
    );
}

// ---------------------------------------------------------------------------
// The forms that pass.
// ---------------------------------------------------------------------------

#[test]
fn passes_a_string_in_a_test_function() {
    assert_clean("#[cfg(test)]\nfn draws() {\n    assert_eq!(row(), \"▁▂▃▄▅▆▇\");\n}");
}

#[test]
fn passes_a_string_in_each_kind_of_test_item() {
    assert_clean(
        "#[cfg(test)]\nmod tests {\n    fn draws() {\n        let _ = \"▁▂▃\";\n    }\n}\n\
         struct Row;\n\
         #[cfg(all(test, unix))]\nimpl Row {\n    fn golden() -> &'static str {\n        \"▁▂▃\"\n    }\n}\n\
         impl Row {\n    #[cfg(test)]\n    fn frame() -> &'static str {\n        \"▁▂▃\"\n    }\n}",
    );
}

#[test]
fn passes_a_string_in_a_tests_file() {
    assert_eq!(
        reported(&[(
            "src/one/tests/integration/main.rs",
            "#[test]\nfn draws() {\n    assert_eq!(row(), \"▁▂▃▄▅▆▇\");\n}",
        )]),
        []
    );
}

#[test]
fn passes_a_string_in_a_file_that_a_test_module_declares() {
    // No directory has the name `tests`, thus only the `mod` lines excuse the file.
    let string = "fn draws() {\n    let _ = \"▁▂▃\";\n}";
    assert_eq!(
        reported(&[
            (LIBRARY, "#[cfg(test)]\nmod checks;"),
            ("src/one/src/checks.rs", "mod frames;"),
            ("src/one/src/checks/frames.rs", string),
        ]),
        []
    );
    // The same file is product code when the `mod` line has no `cfg`.
    assert_eq!(
        reported(&[(LIBRARY, "mod frames;"), ("src/one/src/frames.rs", string)]),
        [("src/one/src/frames.rs".to_owned(), 2, Form::Text)]
    );
}

#[test]
fn passes_the_progress_characters_of_termbar() {
    // One glyph of the range, and the glyphs that fill a cell from the left.
    assert_clean(
        "pub const PROGRESS_CHARS: &str = \"█▉▊▋▌▍▎▏  \";\n\
         const EIGHTHS: [char; 9] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];",
    );
}

#[test]
fn passes_fewer_glyphs_than_a_table() {
    assert_clean(
        "const ENDS: [char; 2] = ['▁', '▇'];\n\
         const FULL: &str = \"████████\";\n\
         const FLOOR: char = '▁';\n\
         fn row() -> &'static str {\n    \"▁▁▁▇▇▇\"\n}",
    );
}

#[test]
fn passes_a_comment_that_shows_the_glyphs() {
    assert_clean(
        "//! The module draws `▁▂▃▄▅▆▇`.\n\n\
         /// The item draws `▁▂▃▄▅▆▇`.\n\
         #[doc = \"The attribute shows `▁▂▃`.\"]\n\
         fn draws() {\n    // A comment shows ▁▂▃.\n}\n\
         bars! {\n    /// A doc comment in a macro shows ▁▂▃.\n    first => 1,\n}",
    );
}

#[test]
fn passes_the_crate_that_holds_the_table() {
    let table = "pub const GLYPHS: [char; 3] = ['▁', '▂', '▃'];";
    let manifest = "[package]\nname = \"other\"\nedition = \"2021\"\n";
    assert_eq!(
        reported(&[
            ("src/sparkline/Cargo.toml", manifest),
            ("src/sparkline/src/lib.rs", table),
        ]),
        []
    );
    // A crate whose name only starts with the same letters is not the owner.
    assert_eq!(
        reported(&[
            ("src/sparklines/Cargo.toml", manifest),
            ("src/sparklines/src/lib.rs", table),
        ]),
        [("src/sparklines/src/lib.rs".to_owned(), 1, Form::Array)]
    );
}

// ---------------------------------------------------------------------------
// Refusals, the report, and this workspace.
// ---------------------------------------------------------------------------

#[test]
fn refuses_a_file_that_does_not_parse() {
    let workspace = workspace(&[(LIBRARY, "fn f( {")]);
    let error = sparkline_wall::audit(workspace.path()).expect_err("a refusal");
    assert!(
        matches!(
            error,
            SparklineWallError::Source(GitEnvSweepError::ParseSource { .. })
        ),
        "{error}"
    );
}

#[test]
fn the_report_names_each_table_and_the_next_step() {
    let workspace = workspace(&[(
        LIBRARY,
        "const BARS: [char; 3] = ['▁', '▂', '▃'];\n\
         const ROW: &str = \"▁▂▃\";\n\
         fn row() {\n    let _ = \"▁▂▃\";\n}",
    )]);
    let report = sparkline_wall::audit(workspace.path()).expect("the audit reaches a verdict");
    assert_eq!(
        report.to_string(),
        "Read 1 Rust source files; 3 glyph tables are outside the crate `sparkline`.\n\
         A second table and its scale draw the same series differently in two tools.\n\
         Take the glyphs from `sparkline::GLYPHS` and the scale from `sparkline::Scale`. In a \
         test, write an expected row in a function or a `let`, and not in a constant.\n\
         \n\
         src/one/src/lib.rs:1: an array of glyphs\n\
         src/one/src/lib.rs:2: a constant with a string of glyphs\n\
         src/one/src/lib.rs:4: a string of glyphs in product code"
    );
}

#[test]
fn a_clean_report_gives_the_number_of_the_files() {
    let workspace = workspace(&[]);
    let report = sparkline_wall::audit(workspace.path()).expect("the audit reaches a verdict");
    assert_eq!(
        report.to_string(),
        "Read 1 Rust source files; no glyph table is outside the crate `sparkline`."
    );
}

/// The guard finds the real table of the crate `sparkline` when a different crate
/// holds it. Thus a clean report on this workspace says something.
#[test]
fn refuses_a_copy_of_the_real_table() {
    let library = repository_root().join("src/sparkline/src/lib.rs");
    let source = fs::read_to_string(&library)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", library.display()));
    let forms: Vec<Form> = reported(&[(LIBRARY, &source)])
        .into_iter()
        .map(|(_, _, form)| form)
        .collect();
    assert_eq!(forms, [Form::Array]);
}

#[test]
fn this_workspace_holds_one_glyph_table() {
    let report = sparkline_wall::audit(&repository_root()).expect("the audit reaches a verdict");
    assert!(!report.files().is_empty(), "the audit read nothing");
    assert!(report.is_compliant(), "{report}");
}

//! Guard tests for `repo_guards::duration_wall::audit`.
//!
//! Each test builds a real workspace on disk and gives it to the real `audit()`:
//! the list of the members, the walk of the source, the parse, and the rule
//! together. One fixture holds one syntactic form.
//!
//! This file is in the read set of the guard, and the rule includes test code. Thus
//! each fixture is a string.
//!
//! Parallel safety: each fixture lives in its own `tempfile::TempDir`.

use std::fs;
use std::path::Path;

use crate::support::{repository_root, write};
use repo_guards::duration_wall::{self, DurationWallError, Exemption};
use repo_guards::git_env_sweep::GitEnvSweepError;
use tempfile::TempDir;

/// The library root of the one member of a fixture.
const LIBRARY: &str = "src/one/src/lib.rs";

/// The file that [`ONE_EXEMPTION`] names.
const EXEMPT_FILE: &str = "src/one/src/date.rs";

/// An exemption list of the tests, thus a change of the list of the workspace changes
/// no result here.
const ONE_EXEMPTION: &[Exemption] = &[Exemption {
    file: EXEMPT_FILE,
    function: "parse_duration",
    reason: "a fixture of the tests",
}];

/// A file of this workspace that reads a duration through the crate `durations`.
const PRODUCT_FILE: &str = "src/portcul/src/main.rs";

/// The library root of the one crate that reads and writes a duration.
const OWNER_LIBRARY: &str = "src/durations/src/lib.rs";

/// Build a workspace with one member for each of `files`, whose paths have the
/// form `src/<crate>/<directory>/<file>.rs`.
fn workspace(files: &[(&str, &str)]) -> TempDir {
    let directory = TempDir::new().expect("a temp dir");
    let root = directory.path();
    write(root, "Cargo.toml", "[workspace]\nmembers = [\"src/*\"]\n");
    for (relative, contents) in files {
        let name = relative
            .split('/')
            .nth(1)
            .expect("a path of the form src/<crate>/<directory>/<file>.rs");
        write(
            root,
            &format!("src/{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nedition = \"2021\"\n"),
        );
        write(root, relative, contents);
    }
    directory
}

/// The functions that the audit reports for a workspace with `files`, as
/// `path:line: function`.
fn reported(files: &[(&str, &str)]) -> Vec<String> {
    reported_with(files, duration_wall::EXEMPTIONS)
}

/// Do [`reported`] with `exemptions` as the exemption list.
fn reported_with(files: &[(&str, &str)], exemptions: &'static [Exemption]) -> Vec<String> {
    let workspace = workspace(files);
    let report = duration_wall::audit_with(workspace.path(), exemptions)
        .expect("the audit reaches a verdict");
    assert_eq!(report.is_compliant(), report.offenders().is_empty());
    report
        .offenders()
        .iter()
        .map(|offender| {
            format!(
                "{}:{}: {}",
                offender.path().to_string_lossy().replace('\\', "/"),
                offender.line(),
                offender.function()
            )
        })
        .collect()
}

/// Asserts that a library with `source` gives one parser: `parse`, on `line`.
fn assert_refuses(source: &str, line: usize) {
    assert_finds(source, line, "parse");
}

/// Asserts that a library with `source` gives one finding: `function`, on `line`.
fn assert_finds(source: &str, line: usize, function: &str) {
    assert_eq!(
        reported(&[(LIBRARY, source)]),
        [format!("{LIBRARY}:{line}: {function}")],
        "for the source:\n{source}"
    );
}

/// Asserts that a library with `source` gives no finding.
fn assert_passes(source: &str) {
    assert_eq!(
        reported(&[(LIBRARY, source)]),
        Vec::<String>::new(),
        "for the source:\n{source}"
    );
}

// ---------------------------------------------------------------------------
// The refused forms of a parser.
// ---------------------------------------------------------------------------

#[test]
fn refuses_a_function_that_returns_a_result() {
    assert_refuses(
        "/// Reads.\nfn parse(text: &str) -> Result<Duration, String> { todo!() }",
        2,
    );
}

#[test]
fn refuses_a_function_that_returns_an_option() {
    assert_refuses("fn parse(text: &str) -> Option<Duration> { None }", 1);
}

#[test]
fn refuses_a_method_in_an_impl_block() {
    for parameters in ["text: &str", "&self, text: &str", "self, text: &str"] {
        assert_refuses(
            &format!(
                "struct Reader;\nimpl Reader {{\n    \
                 fn parse({parameters}) -> Result<Duration, String> {{ todo!() }}\n}}"
            ),
            3,
        );
    }
}

#[test]
fn refuses_a_method_of_a_trait() {
    assert_refuses(
        "trait Read {\n    fn parse(&self, text: &str) -> Option<Duration>;\n}",
        2,
    );
}

#[test]
fn refuses_a_function_in_test_code() {
    let parser = "fn parse(text: &str) -> Option<Duration> { None }";
    assert_refuses(&format!("#[cfg(test)]\nmod tests {{\n    {parser}\n}}"), 3);

    let file = "src/one/tests/cli.rs";
    assert_eq!(
        reported(&[(LIBRARY, ""), (file, parser)]),
        [format!("{file}:1: parse")]
    );
}

#[test]
fn refuses_a_function_in_the_body_of_a_function() {
    assert_refuses(
        "fn outer() {\n    fn parse(text: &str) -> Option<Duration> { None }\n}",
        2,
    );
}

#[test]
fn refuses_each_path_and_each_lifetime_of_the_types() {
    let signatures = [
        "fn parse(text: &str) -> Result<Duration>",
        "fn parse(text: &str) -> anyhow::Result<Duration>",
        "fn parse(text: &str) -> std::result::Result<std::time::Duration, String>",
        "fn parse(text: &str) -> ::core::option::Option<chrono::Duration>",
        "fn parse(text: &'static str) -> Option<Duration>",
        "fn parse<'a>(text: &'a str) -> Result<Duration, Error<'a>>",
        "fn parse(text: &std::primitive::str) -> Option<Duration>",
        "fn parse(text: (&str)) -> (Option<(Duration)>)",
        "fn parse(_: &str) -> Option<Duration>",
        "pub(crate) const fn parse(text: &str) -> Option<Duration>",
        "async fn parse(text: &str) -> Option<Duration>",
    ];
    for signature in signatures {
        assert_refuses(&format!("{signature} {{ todo!() }}"), 1);
    }
}

#[test]
fn refuses_a_function_in_the_body_of_a_macro_call() {
    let parser = "fn parse(text: &str) -> Option<Duration> { None }";
    // A list of items, a block below a condition, and a call in a function.
    assert_refuses(&format!("items! {{\n    {parser}\n}}"), 2);
    assert_refuses(
        &format!("cfg_if! {{\n    if #[cfg(unix)] {{\n        {parser}\n    }}\n}}"),
        3,
    );
    assert_refuses(&format!("fn outer() {{\n    items!({parser});\n}}"), 2);
}

#[test]
fn reports_each_parser_in_the_order_of_the_files_and_the_lines() {
    let two = "fn first(text: &str) -> Option<Duration> { None }\n\
               fn second(text: &str) -> Option<Duration> { None }";
    assert_eq!(
        reported(&[("src/two/src/lib.rs", two), (LIBRARY, two)]),
        [
            "src/one/src/lib.rs:1: first",
            "src/one/src/lib.rs:2: second",
            "src/two/src/lib.rs:1: first",
            "src/two/src/lib.rs:2: second",
        ]
    );
}

// ---------------------------------------------------------------------------
// The refused forms of a writer.
// ---------------------------------------------------------------------------

#[test]
fn refuses_a_function_that_takes_a_duration_and_returns_a_string() {
    assert_finds(
        "/// Writes.\nfn text(span: Duration) -> String { todo!() }",
        2,
        "text",
    );
}

#[test]
fn refuses_a_function_that_takes_a_duration_and_returns_an_optional_string() {
    assert_finds(
        "fn text(span: Duration) -> Option<String> { None }",
        1,
        "text",
    );
}

#[test]
fn refuses_a_method_that_writes_a_duration() {
    for receiver in ["", "self, ", "&self, ", "&mut self, "] {
        let signature = format!("fn text({receiver}span: Duration) -> String");
        assert_finds(
            &format!("struct One;\nimpl One {{\n    {signature} {{ todo!() }}\n}}"),
            3,
            "text",
        );
        assert_finds(&format!("trait Write {{\n    {signature};\n}}"), 2, "text");
    }
}

#[test]
fn refuses_each_path_and_each_reference_of_the_types_of_a_writer() {
    let signatures = [
        "fn text(span: std::time::Duration) -> std::string::String",
        "fn text(span: chrono::Duration) -> ::core::option::Option<String>",
        "fn text(span: &Duration) -> Option<std::string::String>",
        "fn text<'a>(span: &'a Duration) -> String",
        "fn text(span: (Duration)) -> (Option<(String)>)",
        "fn text(mut span: Duration) -> String",
        "fn text(_: Duration) -> String",
        "pub(crate) const fn text(span: Duration) -> String",
        "async fn text(span: Duration) -> String",
    ];
    for signature in signatures {
        assert_finds(&format!("{signature} {{ todo!() }}"), 1, "text");
    }
}

/// The name tells what the function does, thus the types do not matter. A number
/// of seconds, a second parameter, and a buffer are such types.
#[test]
fn refuses_a_function_whose_name_says_that_it_formats_a_duration() {
    let functions = [
        ("format_elapsed", "(seconds: u64) -> String"),
        ("format_elapsed", "(&self) -> String"),
        ("format_elapsed", "(out: &mut String, seconds: u64)"),
        ("format_duration", "(total_seconds: f64) -> String"),
        (
            "format_duration",
            "(span: Duration, locale: &Locale) -> String",
        ),
        ("format_positive_duration", "(total_seconds: f64) -> String"),
        ("format_duration_seconds", "(left: i64) -> Option<String>"),
        ("format_age", "(age: Option<u64>) -> Cow<'static, str>"),
        ("format_age_detailed", "(age: Duration) -> String"),
        ("format_uptime", "(seconds: u64) -> String"),
    ];
    for (function, rest) in functions {
        assert_finds(
            &format!("struct One;\nimpl One {{\n    fn {function}{rest} {{ todo!() }}\n}}"),
            3,
            function,
        );
    }
}

#[test]
fn refuses_a_writer_in_each_place() {
    for (function, writer) in [
        ("text", "fn text(span: Duration) -> String { todo!() }"),
        (
            "format_age",
            "fn format_age(seconds: u64) -> String { todo!() }",
        ),
    ] {
        assert_finds(
            &format!("#[cfg(test)]\nmod tests {{\n    {writer}\n}}"),
            3,
            function,
        );
        assert_finds(&format!("fn outer() {{\n    {writer}\n}}"), 2, function);
        assert_finds(&format!("items! {{\n    {writer}\n}}"), 2, function);
        let file = "src/one/tests/cli.rs";
        assert_eq!(
            reported(&[(LIBRARY, ""), (file, writer)]),
            [format!("{file}:1: {function}")]
        );
    }
}

// ---------------------------------------------------------------------------
// The forms that pass.
// ---------------------------------------------------------------------------

#[test]
fn passes_a_function_that_takes_a_duration_and_returns_a_number() {
    assert_passes("fn nanos(span: Duration) -> f64 { todo!() }");
    assert_passes("fn whole_minutes(span: Duration) -> u64 { todo!() }");
}

#[test]
fn passes_a_function_with_a_duration_that_is_not_a_writer() {
    let signatures = [
        "fn half(span: Duration) -> Duration",
        "fn wait(&self, span: Duration)",
        "fn line(name: &str, span: Duration) -> String",
        "fn range(first: Duration, last: Duration) -> String",
        "fn text(span: Option<Duration>) -> String",
        "fn text(spans: &[Duration]) -> String",
        "fn text() -> String",
        "fn text(&self) -> String",
        "fn text(seconds: u64) -> String",
        "fn read(limit: Duration) -> Result<String, Error>",
        "fn lines(limit: Duration) -> Vec<String>",
    ];
    for signature in signatures {
        assert_passes(&format!(
            "struct One;\nimpl One {{\n    {signature} {{ todo!() }}\n}}"
        ));
    }
}

/// The rule of the name reads whole words between the underscores. A function
/// with no parameter has no duration to write: it is a test of a writer.
#[test]
fn passes_a_name_that_does_not_say_that_the_function_formats_a_duration() {
    let signatures = [
        "fn format_percentage(share: f64) -> String",
        "fn format_message(text: &str) -> String",
        "fn format_clock(seconds: f64) -> String",
        "fn reformat_age(seconds: u64) -> String",
        "fn age_format(seconds: u64) -> String",
        "fn elapsed(seconds: u64) -> String",
        "fn format_elapsed_writes_two_units()",
        "fn format_duration_of_one_second() -> Result<(), String>",
    ];
    for signature in signatures {
        assert_passes(&format!("{signature} {{ todo!() }}"));
    }
}

#[test]
fn passes_a_function_with_two_parameters() {
    assert_passes("fn parse(text: &str, min: Duration) -> Result<Duration, String> { todo!() }");
    assert_passes("fn between(first: &str, second: &str) -> Option<Duration> { None }");
}

#[test]
fn passes_a_function_with_a_different_parameter_or_a_different_result() {
    let signatures = [
        "fn parse() -> Option<Duration>",
        "fn parse(&self) -> Option<Duration>",
        "fn parse(seconds: u64) -> Option<Duration>",
        "fn parse(text: Option<&str>) -> Option<Duration>",
        "fn parse(lines: &[&str]) -> Option<Duration>",
        "fn parse(text: &mut str) -> Option<Duration>",
        "fn parse(text: &str)",
        "fn parse(text: &str) -> Duration",
        "fn parse(text: &str) -> Option<u64>",
        "fn parse(text: &str) -> Result<u64, Duration>",
        "fn parse(text: &str) -> Vec<Duration>",
        "fn parse(text: &str) -> Result<Self, Self::Err>",
    ];
    for signature in signatures {
        assert_passes(&format!(
            "struct One;\nimpl One {{\n    {signature} {{ todo!() }}\n}}"
        ));
    }
}

#[test]
fn passes_a_type_a_comment_and_a_string_that_show_a_parser() {
    assert_passes(
        "//! fn parse(text: &str) -> Option<Duration>\n\
         type Reader = fn(&str) -> Option<Duration>;\n\
         // fn parse(text: &str) -> Option<Duration> { None }\n\
         const TEXT: &str = \"fn parse(text: &str) -> Option<Duration> { None }\";\n\
         items! { read: fn(&str) -> Option<Duration>, \"fn parse(text: &str)\" }",
    );
}

#[test]
fn passes_the_crate_durations() {
    let both = "pub fn parse(text: &str) -> Option<Duration> { None }\n\
                pub fn elapsed(duration: Duration) -> String { todo!() }";
    assert_eq!(
        reported(&[(LIBRARY, ""), (OWNER_LIBRARY, both)]),
        Vec::<String>::new()
    );
    // A crate whose name only starts with the same letters is not the owner.
    assert_eq!(
        reported(&[("src/durations2/src/lib.rs", both)]),
        [
            "src/durations2/src/lib.rs:1: parse",
            "src/durations2/src/lib.rs:2: elapsed"
        ]
    );
}

// ---------------------------------------------------------------------------
// The exemption, the refusals, the report, and this workspace.
// ---------------------------------------------------------------------------

/// The function that [`ONE_EXEMPTION`] excuses.
const EXEMPT_PARSER: &str =
    "pub fn parse_duration(duration_str: &str) -> Result<Duration> { todo!() }";

/// Build a workspace where the exempt file holds `source`. Its library root is
/// empty.
fn exempt_file(source: &str) -> Vec<(&str, &str)> {
    vec![(LIBRARY, ""), (EXEMPT_FILE, source)]
}

#[test]
fn the_exempt_parser_is_not_reported() {
    let workspace = workspace(&exempt_file(EXEMPT_PARSER));
    let report = duration_wall::audit_with(workspace.path(), ONE_EXEMPTION)
        .expect("the audit reaches a verdict");
    assert!(report.is_compliant(), "{report}");
    assert!(
        report.unused_exemptions().is_empty(),
        "the exemption matched, and the report says that it did not: {:?}",
        report.unused_exemptions()
    );
}

#[test]
fn the_exemption_covers_one_function_of_one_file() {
    let copy = format!("{EXEMPT_PARSER}\nmod copy {{\n    {EXEMPT_PARSER}\n}}");
    assert_eq!(
        reported_with(&exempt_file(&copy), ONE_EXEMPTION),
        [format!("{EXEMPT_FILE}:3: parse_duration")],
        "a second function with the exempt name is a finding"
    );
    let other = format!("{EXEMPT_PARSER}\nfn parse(text: &str) -> Option<Duration> {{ None }}");
    assert_eq!(
        reported_with(&exempt_file(&other), ONE_EXEMPTION),
        [format!("{EXEMPT_FILE}:2: parse")],
        "a different function of the exempt file is a finding"
    );
    assert_eq!(
        reported_with(&[(LIBRARY, EXEMPT_PARSER)], ONE_EXEMPTION),
        [format!("{LIBRARY}:1: parse_duration")],
        "the exempt name in a different file is a finding"
    );
}

#[test]
fn an_exemption_that_matches_nothing_is_reported() {
    let workspace = workspace(&[(LIBRARY, "")]);
    let report = duration_wall::audit_with(workspace.path(), ONE_EXEMPTION)
        .expect("the audit reaches a verdict");
    assert_eq!(
        report.unused_exemptions(),
        ONE_EXEMPTION.iter().collect::<Vec<_>>()
    );
}

#[test]
fn refuses_a_file_that_does_not_parse() {
    let workspace = workspace(&[(LIBRARY, "fn f( {")]);
    let error = duration_wall::audit(workspace.path()).expect_err("a refusal");
    assert!(
        matches!(
            error,
            DurationWallError::Source(GitEnvSweepError::ParseSource { .. })
        ),
        "{error}"
    );
}

/// The part of a report about one parser, `parse`, on line 1 of [`LIBRARY`].
const PARSER_PART: &str = "\
Functions that read a duration from text by themselves: 1.
A second parser accepts different units and gives different messages.
Call `durations::parse` for a whole number and a unit, or `durations::parse_seconds` for a decimal \
number of seconds. If the function reads a different grammar, add an entry with its reason to \
`repo_guards::duration_wall::EXEMPTIONS`.

src/one/src/lib.rs:1: parse";

/// The part of a report about one writer, `text`, on line 2 of [`LIBRARY`].
const WRITER_PART: &str = "\
Functions that write a duration for a person by themselves: 1.
A second writer gives a different text for the same time.
Call `durations::elapsed` for the two largest units, or `durations::write` for the text of a flag \
or of a setting. If the function writes a different form, add an entry with its reason to \
`repo_guards::duration_wall::EXEMPTIONS`.

src/one/src/lib.rs:2: text";

/// The report of a workspace whose library holds `source`.
fn report_of(source: &str) -> String {
    let workspace = workspace(&[(LIBRARY, source)]);
    duration_wall::audit(workspace.path())
        .expect("the audit reaches a verdict")
        .to_string()
}

#[test]
fn the_report_names_each_function_and_the_next_step() {
    let parser = "fn parse(text: &str) -> Result<Duration, String> { todo!() }";
    let writer = "fn text(span: Duration) -> String { todo!() }";
    let read = "Read 1 Rust source files.";
    assert_eq!(report_of(parser), format!("{read}\n\n{PARSER_PART}"));
    assert_eq!(
        report_of(&format!("\n{writer}")),
        format!("{read}\n\n{WRITER_PART}")
    );
    assert_eq!(
        report_of(&format!("{parser}\n{writer}")),
        format!("{read}\n\n{PARSER_PART}\n\n{WRITER_PART}")
    );
}

#[test]
fn a_clean_report_gives_the_number_of_the_files() {
    assert_eq!(
        report_of(""),
        "Read 1 Rust source files; none reads or writes a duration by itself."
    );
}

/// The guard finds the real functions of the crate `durations` when a different
/// crate holds them. Thus a clean report on this workspace says something.
#[test]
fn refuses_a_copy_of_each_real_function() {
    let library = repository_root().join(OWNER_LIBRARY);
    let source = fs::read_to_string(&library)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", library.display()));
    let found = reported(&[(LIBRARY, &source)]);
    for function in ["parse", "write", "elapsed"] {
        assert!(
            found
                .iter()
                .any(|finding| finding.ends_with(&format!(": {function}"))),
            "no finding for {function}: {found:?}"
        );
    }
}

#[test]
fn this_workspace_reads_and_writes_a_duration_only_through_durations() {
    let report = duration_wall::audit(&repository_root()).expect("the audit reaches a verdict");
    assert!(report.is_compliant(), "{report}");
    assert!(
        report.unused_exemptions().is_empty(),
        "an exemption that matches nothing has no purpose: {:?}",
        report.unused_exemptions()
    );
    let read = |file: &str| report.files().iter().any(|path| path == Path::new(file));
    assert!(read(PRODUCT_FILE), "the guard did not read {PRODUCT_FILE}");
    assert!(!read(OWNER_LIBRARY), "the guard read the owner itself");
}

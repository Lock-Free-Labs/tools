//! Guard tests for `repo_guards::liveframe_wall::audit`.
//!
//! Every test builds a real workspace on disk and gives it to the real `audit()`:
//! the source walk, the parse, and the matcher together.
//!
//! This file is in the read set of the guard. A fixture is a string, thus its text
//! never becomes a call of this file.
//!
//! Parallel safety: each fixture lives in its own `tempfile::TempDir`.

use std::path::Path;

use crate::support::{repository_root, write};
use repo_guards::liveframe_wall::{self, LiveframeWallError, EXEMPTIONS};
use tempfile::TempDir;

/// The one file that holds a fixture, unless a test names another.
const FIXTURE_FILE: &str = "src/one/src/lib.rs";

/// A function body that the guard refuses.
const PAINT: &str = "queue!(out, MoveTo(0, 0), Clear(ClearType::All))?;";

/// Build a workspace on disk with one source file for each of `files`, which is a
/// path of the shape `src/<crate>/src/<file>.rs` and its text.
fn workspace(files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().expect("a temp dir");
    write(
        dir.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"src/*\"]\n",
    );
    for (file, source) in files {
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

/// The findings for one file whose text is `source`, as `line: function`.
fn reported(source: &str) -> Vec<String> {
    let dir = workspace(&[(FIXTURE_FILE, source)]);
    let report = liveframe_wall::audit(dir.path()).expect("the audit reaches a verdict");
    report
        .offenders()
        .iter()
        .map(|offender| {
            assert_eq!(offender.path(), Path::new(FIXTURE_FILE));
            format!("{}: {}", offender.line(), offender.function())
        })
        .collect()
}

/// Each spelling of the paint, with its name and the body of its function.
const FORMS: &[(&str, &str)] = &[
    (
        "execute!",
        "execute!(out, MoveTo(0, 0), Clear(ClearType::All))?;",
    ),
    ("queue!", PAINT),
    (
        "the other order",
        "queue!(out, Clear(ClearType::All), MoveTo(0, 0))?;",
    ),
    (
        "full paths",
        "execute!(out, crossterm::cursor::MoveTo(0, 0), \
         crossterm::terminal::Clear(crossterm::terminal::ClearType::All))?;",
    ),
    (
        "paths from a module",
        "execute!(out, cursor::MoveTo(0, 0), terminal::Clear(terminal::ClearType::All))?;",
    ),
    (
        "the re-export of ratatui",
        "execute!(out, ratatui::crossterm::cursor::MoveTo(0, 0), Clear(ClearType::All))?;",
    ),
    (
        "receivers of write_ansi",
        "MoveTo(0, 0).write_ansi(&mut out)?; Clear(ClearType::All).write_ansi(&mut out)?;",
    ),
    (
        "receivers of write_ansi, with full paths and in the other order",
        "let _ = crossterm::terminal::Clear(crossterm::terminal::ClearType::All)\
         .write_ansi(&mut out); \
         let _ = crossterm::cursor::MoveTo(0, 0).write_ansi(&mut out);",
    ),
    (
        "arguments of the method queue",
        "out.queue(MoveTo(0, 0))?.queue(Clear(ClearType::All))?;",
    ),
    (
        "two statements",
        "queue!(out, MoveTo(0, 0))?; flush(out)?; queue!(out, Clear(ClearType::All))?;",
    ),
    (
        "one call in a nested block",
        "if tall { queue!(out, Clear(ClearType::All))?; } queue!(out, MoveTo(0, 0))?;",
    ),
    (
        "a closure",
        "let paint = |out| queue!(out, MoveTo(0, 0), Clear(ClearType::All));",
    ),
    (
        "an import of the variant",
        "queue!(out, MoveTo(0, 0), Clear(All))?;",
    ),
    (
        "different spellings of zero, and commas at the end",
        "queue!(out, MoveTo(0u16, 0x0,), Clear(ClearType::All,))?;",
    ),
];

#[test]
fn each_spelling_of_the_paint_is_refused() {
    let mut wrong = Vec::new();
    for (name, body) in FORMS {
        let found = reported(&format!("fn show() {{ {body} }}\n"));
        if found != ["1: show"] {
            wrong.push(format!("{name}: got {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Each clean body, with its name.
const CLEAN: &[(&str, &str)] = &[
    (
        "a clear of the whole screen alone",
        "execute!(out, Clear(ClearType::All))?;",
    ),
    ("a move home alone", "execute!(out, MoveTo(0, 0))?;"),
    (
        "a move to a different line",
        "queue!(out, MoveTo(0, line), MoveTo(0, 1), Clear(ClearType::All))?;",
    ),
    (
        "a clear of a part of the screen",
        "queue!(out, MoveTo(0, 0), Clear(ClearType::FromCursorDown))?;",
    ),
    (
        "a comment",
        "// MoveTo(0, 0), Clear(ClearType::All)\n execute!(out, MoveTo(0, 0))?;",
    ),
    (
        "a string",
        "let text = \"MoveTo(0, 0), Clear(ClearType::All)\";",
    ),
    ("the helper", "painter.paint(&mut out, &frame)?;"),
];

#[test]
fn a_function_with_at_most_one_of_the_two_calls_is_clean() {
    let mut wrong = Vec::new();
    for (name, body) in CLEAN {
        let found = reported(&format!("fn show() {{ {body} }}\n"));
        if !found.is_empty() {
            wrong.push(format!("{name}: got {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_calls_of_two_functions_do_not_make_a_pair() {
    let source = "
fn home() { queue!(out, MoveTo(0, 0)); }
fn clear() { queue!(out, Clear(ClearType::All)); }
fn outer() {
    queue!(out, MoveTo(0, 0));
    fn inner() { queue!(out, Clear(ClearType::All)); }
}
";
    assert!(reported(source).is_empty());
}

#[test]
fn a_finding_names_the_function_that_holds_the_calls() {
    let source = format!(
        "
impl Screen {{
    fn size(&self) -> [u16; 2] {{ self.size }}
    fn method(&mut self) {{ {PAINT} }}
}}
trait Shown {{
    fn name(&self);
    fn default_method(&mut self) {{ {PAINT} }}
}}
macro_rules! show {{
    ($out:expr) => {{ {PAINT} }};
}}
fn outer() {{
    fn inner() {{ {PAINT} }}
}}
"
    );
    assert_eq!(
        reported(&source),
        [
            "4: method",
            "8: default_method",
            "11: (no function)",
            "14: inner"
        ]
    );
}

#[test]
fn the_files_of_the_two_owners_are_not_read() {
    let source = format!("fn show() {{ {PAINT} }}\n");
    // The third crate proves that the guard read this workspace.
    let dir = workspace(&[
        ("src/liveframe/src/lib.rs", &source),
        ("src/altscreen/src/lib.rs", &source),
        ("src/liveframes/src/lib.rs", &source),
    ]);
    let report = liveframe_wall::audit(dir.path()).expect("a verdict");
    assert_eq!(report.files(), [Path::new("src/liveframes/src/lib.rs")]);
    assert_eq!(report.offenders().len(), 1, "{report}");
}

#[test]
fn an_exemption_covers_one_function_of_one_file() {
    let exempt = EXEMPTIONS[0];
    let source = format!(
        "fn {name}() {{ {PAINT} }}\nfn other() {{ {PAINT} }}\nmod a {{ fn {name}() {{ {PAINT} }} }}\n",
        name = exempt.function
    );
    let dir = workspace(&[(exempt.file, &source), (FIXTURE_FILE, &source)]);
    let report = liveframe_wall::audit(dir.path()).expect("a verdict");

    let found: Vec<String> = report.offenders().iter().map(ToString::to_string).collect();
    let expected = [
        format!("{}:2: other", exempt.file),
        format!("{}:3: {}", exempt.file, exempt.function),
        format!("{FIXTURE_FILE}:1: {}", exempt.function),
        format!("{FIXTURE_FILE}:2: other"),
        format!("{FIXTURE_FILE}:3: {}", exempt.function),
    ];
    assert_eq!(found, expected);
    assert_eq!(report.unused_exemptions(), [&EXEMPTIONS[1]]);
}

#[test]
fn a_file_that_does_not_parse_is_refused() {
    let dir = workspace(&[(FIXTURE_FILE, "fn show( {")]);
    let error = liveframe_wall::audit(dir.path()).expect_err("a refusal");
    assert!(matches!(error, LiveframeWallError::Source(_)), "{error}");
    assert!(error.to_string().contains(FIXTURE_FILE), "{error}");
}

#[test]
fn the_report_names_the_function_and_the_remedy() {
    let dir = workspace(&[(FIXTURE_FILE, &format!("fn show() {{ {PAINT} }}\n"))]);
    let text = liveframe_wall::audit(dir.path())
        .expect("a verdict")
        .to_string();
    for part in [
        &format!("{FIXTURE_FILE}:1: show"),
        "liveframe::Painter::paint",
    ] {
        assert!(text.contains(part), "{part:?} is not in: {text}");
    }
}

/// The tools of this workspace paint a live frame only through `liveframe`, and
/// each function that [`EXEMPTIONS`] names still exists.
#[test]
fn this_workspace_paints_a_live_frame_only_through_liveframe() {
    let report = liveframe_wall::audit(&repository_root()).expect("the audit reaches a verdict");

    assert!(report.is_compliant(), "{report}");
    assert!(
        report.unused_exemptions().is_empty(),
        "an exemption that matches nothing has no purpose: {:?}",
        report.unused_exemptions()
    );
    for tool in ["src/gsw/src/watch.rs", "src/seescc/src/watch.rs"] {
        assert!(
            report.files().iter().any(|file| file == Path::new(tool)),
            "the guard did not read {tool}"
        );
    }
}

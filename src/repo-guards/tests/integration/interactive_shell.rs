//! Guard tests for `repo_guards::interactive_shell::audit`.
//!
//! Every test builds a real workspace on disk and gives it to the real
//! `audit()`: member enumeration, the source walk, the parse, and the matcher
//! together.
//!
//! Each fixture of the first half is one form in which a spawn gives a shell
//! the interactive flag together with a script. The second half holds the
//! commands that have one of the two flags, or the two flags for two different
//! programs, for example `docker exec -i -t job sh -c …`.
//!
//! This file is in the read set of the guard. A fixture is a raw string, thus
//! its text never becomes a call of this file.
//!
//! Parallel safety: each fixture lives in its own `tempfile::TempDir`.

use std::fs;
use std::path::Path;

use crate::support::repository_root;
use repo_guards::interactive_shell::{self, InteractiveShellError, EXEMPTIONS};
use tempfile::TempDir;

/// The one file that holds a fixture, unless a test names another.
const FIXTURE_FILE: &str = "src/one/src/lib.rs";

/// The file that [`EXEMPTIONS`] names.
const EXEMPT_FILE: &str = "src/chf/src/launch.rs";

/// The one entrance, whose files the guard does not read.
const ENTRANCE_FILE: &str = "src/ttydetach/src/lib.rs";

/// Build a workspace on disk with one member crate, with `source` in
/// `relative`.
fn workspace_at(relative: &str, source: &str) -> TempDir {
    let dir = TempDir::new().expect("a temp dir");
    let root = dir.path();
    write(root, "Cargo.toml", "[workspace]\nmembers = [\"src/*\"]\n");
    add_member(root, relative, source);
    dir
}

/// Add the member crate of `relative` to the workspace at `root`.
fn add_member(root: &Path, relative: &str, source: &str) {
    let member = Path::new(relative)
        .parent()
        .and_then(Path::parent)
        .expect("a path of the shape src/<crate>/src/<file>.rs");
    let name = member
        .file_name()
        .and_then(|name| name.to_str())
        .expect("the name of the crate");
    write(
        &root.join(member),
        "Cargo.toml",
        &format!("[package]\nname = \"{name}\"\nedition = \"2021\"\n"),
    );
    write(root, relative, source);
}

/// Write `contents` to `dir/relative`, and create the parent directories.
fn write(dir: &Path, relative: &str, contents: &str) {
    let path = dir.join(relative);
    let parent = path.parent().expect("a path with a parent");
    fs::create_dir_all(parent)
        .unwrap_or_else(|e| panic!("cannot create {}: {e}", parent.display()));
    fs::write(&path, contents).unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
}

/// The spawns that the audit reports for a workspace, as `function: flags`.
fn reported_in(dir: &TempDir) -> Vec<String> {
    let report = interactive_shell::audit(dir.path()).expect("the audit reaches a verdict");
    report
        .offenders()
        .iter()
        .flat_map(|offender| offender.spawns())
        .map(ToString::to_string)
        .collect()
}

/// The spawns that the audit reports for one file whose content is `source`.
fn reported(source: &str) -> Vec<String> {
    reported_in(&workspace_at(FIXTURE_FILE, source))
}

// ---------------------------------------------------------------------------
// One fixture for each form of the spawn
// ---------------------------------------------------------------------------

/// Each form, with its name, the body of its function, and the flags that the
/// report names.
const FORMS: &[(&str, &str, &str)] = &[
    (
        "one cluster in arg",
        r#"childenv::command(shell).arg("-ic").arg(script).output();"#,
        "-ic",
    ),
    (
        "the other order in the cluster",
        r#"childenv::command(shell).arg("-ci").arg(script).output();"#,
        "-ci",
    ),
    (
        "a login shell in one cluster",
        r#"childenv::command(shell).args(["-lic", script]).output();"#,
        "-lic",
    ),
    (
        "two flags in one args",
        r#"childenv::command(shell).args(["-i", "-c"]).arg(script).output();"#,
        "-i -c",
    ),
    (
        "two flags in one args, in the other order",
        r#"childenv::command(shell).args(["-c", "-i", script]).output();"#,
        "-c -i",
    ),
    (
        "two calls of arg",
        r#"childenv::command(shell).arg("-i").arg("-c").arg(script).output();"#,
        "-i -c",
    ),
    (
        "a login flag of its own",
        r#"childenv::command(shell).args(["-l", "-i", "-c", script]).output();"#,
        "-l -i -c",
    ),
    (
        "a login flag between two calls",
        r#"childenv::command(shell).arg("-i").arg("-l").args(["-c", script]).output();"#,
        "-i -l -c",
    ),
    (
        "a long login flag before the cluster",
        r#"childenv::command(shell).arg("--login").arg("-ic").arg(script).output();"#,
        "--login -ic",
    ),
    (
        "the long interactive flag",
        r#"childenv::command(shell).args(["--interactive", "-c", script]).output();"#,
        "--interactive -c",
    ),
    (
        "the long flag of a script",
        r#"childenv::command(shell).args(["-i", "--command", script]).output();"#,
        "-i --command",
    ),
    (
        "two statements",
        r#"let mut command = childenv::command(shell);
           command.arg("-i");
           command.current_dir(dir);
           command.arg("-c").arg(script);"#,
        "-i -c",
    ),
    (
        "a flag in a nested block",
        r#"let mut command = childenv::command(shell);
           if rc_file { command.arg("-i"); }
           command.arg("-c").arg(script);"#,
        "-i -c",
    ),
    (
        "a vec",
        r#"childenv::command(shell).args(vec!["-i", "-c", script]).output();"#,
        "-i -c",
    ),
    (
        "a reference to an array",
        r#"childenv::command(shell).args(&["-i", "-c", script]).output();"#,
        "-i -c",
    ),
    (
        "a converted string",
        r#"childenv::command(shell).arg(OsStr::new("-ic")).arg(script).output();"#,
        "-ic",
    ),
    (
        "a raw string",
        r##"childenv::command(shell).arg(r"-ic").arg(script).output();"##,
        "-ic",
    ),
    (
        "a macro body",
        r#"println!("{:?}", childenv::command(shell).arg("-ic").arg(script).output());"#,
        "-ic",
    ),
    (
        "a closure",
        r#"let run = || childenv::command(shell).args(["-i", "-c", script]).output();"#,
        "-i -c",
    ),
    (
        "a different constructor",
        r#"portable_pty::CommandBuilder::new(shell).args(["-i", "-c", script]);"#,
        "-i -c",
    ),
    (
        "a command in the argument of a different call",
        r#"spawn(childenv::fixture_command(shell).arg("-ic").arg(script));"#,
        "-ic",
    ),
    (
        "a command in the argument of arg",
        r#"outer.arg(name_of(childenv::command(shell).arg("-ic").arg(script)));"#,
        "-ic",
    ),
];

#[test]
fn each_form_of_the_spawn_is_reported() {
    let mut wrong = Vec::new();
    for (name, body, flags) in FORMS {
        let found = reported(&format!("fn start() {{\n{body}\n}}\n"));
        let expected = format!("start: {flags}");
        if found != [expected.clone()] {
            wrong.push(format!("{name}: expected {expected:?}, got {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_spawn_in_a_method_names_the_method() {
    let source = r#"
impl Shell {
    fn quiet(&self) {}
    fn read(&self) -> [u8; 4] { self.command().arg("-ic").arg(script); [0; 4] }
}
"#;
    assert_eq!(reported(source), ["read: -ic"]);
}

#[test]
fn two_functions_with_the_spawn_are_two_findings() {
    let source = r#"
fn one() { childenv::command(shell).arg("-ic"); }
fn two() { childenv::command(shell).args(["-i", "-c"]); }
"#;
    assert_eq!(reported(source), ["one: -ic", "two: -i -c"]);
}

// ---------------------------------------------------------------------------
// The commands that start no interactive shell with a script
// ---------------------------------------------------------------------------

/// Each clean command, with its name and the body of its function.
const CLEAN: &[(&str, &str)] = &[
    (
        "docker exec with a shell in the container",
        r#"childenv::command("docker").args(["exec", "-i", "-t", "job", "sh", "-c", "echo"]);"#,
    ),
    (
        "docker exec with one cluster",
        r#"childenv::command("docker").args(["exec", "-it", "job", "sh", "-c", "echo"]);"#,
    ),
    (
        "docker exec with the container in a variable",
        r#"childenv::command("docker").args(["exec", "-i", "-t"]).arg(job).args(["sh", "-c"]);"#,
    ),
    (
        "an input file of ffmpeg",
        r#"childenv::command(ffmpeg).arg("-i").arg(input).args(["-c", "copy"]);"#,
    ),
    (
        "an input file of ffmpeg in one array",
        r#"childenv::command(ffmpeg).args(["-i", input, "-c", "copy"]);"#,
    ),
    (
        "a script with no interactive flag",
        r#"childenv::command("sh").arg("-c").arg(script);"#,
    ),
    (
        "a login shell with a script",
        r#"childenv::command("zsh").args(["-lc", script]);"#,
    ),
    (
        "an interactive shell with no script",
        r#"childenv::command("zsh").arg("-i");"#,
    ),
    (
        "the headers of gh",
        r#"childenv::command("gh").args(["api", "-i", path]);"#,
    ),
    (
        "an interactive option that is off",
        r#"childenv::command("zsh").args(["+i", "-c", script]);"#,
    ),
    (
        "an argument of the script",
        r#"childenv::command("sh").args(["-c", script, "-i"]);"#,
    ),
    (
        "two commands in one function",
        r#"childenv::command("zsh").arg("-i"); childenv::command("sh").arg("-c").arg(script);"#,
    ),
    (
        "a comment",
        r#"// childenv::command(shell).arg("-ic")
           childenv::command("true");"#,
    ),
    (
        "a string",
        r##"let text = r#"childenv::command(shell).arg("-ic")"#;"##,
    ),
    ("a comparison", r#"assert_eq!(arguments, ["-ic", script]);"#),
    (
        "the helper",
        r#"ttydetach::interactive_shell(childenv::command(shell), script).output();"#,
    ),
];

#[test]
fn a_command_with_no_interactive_script_is_clean() {
    let mut wrong = Vec::new();
    for (name, body) in CLEAN {
        let found = reported(&format!("fn start() {{\n{body}\n}}\n"));
        if !found.is_empty() {
            wrong.push(format!("{name}: got {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_flag_of_one_function_does_not_join_a_flag_of_the_next_one() {
    let source = r#"
fn one(command: &mut Command) { command.arg("-i"); }
fn two(command: &mut Command) { command.arg("-c"); }
"#;
    assert!(reported(source).is_empty());
}

/// This is a limit of the guard. The guard does not know which flag takes a
/// value, thus the value of a flag divides the two flags, as each other argument
/// does.
#[test]
fn the_value_of_a_flag_divides_the_two_flags() {
    for body in [
        r#"childenv::command(shell).args(["-i", "-o", "pipefail", "-c", script]);"#,
        r#"childenv::command(shell).arg("-i").arg("--rcfile").arg(rc).arg("-c").arg(script);"#,
    ] {
        let found = reported(&format!("fn start() {{\n{body}\n}}\n"));
        assert!(found.is_empty(), "{body}: got {found:?}");
    }
}

#[test]
fn the_entrance_itself_is_not_reported() {
    let source = r#"fn shell() { command.arg("-ic").arg(script); }"#;
    let dir = workspace_at(ENTRANCE_FILE, source);
    // The second crate proves that the guard read this workspace.
    add_member(dir.path(), FIXTURE_FILE, source);

    let report = interactive_shell::audit(dir.path()).expect("a verdict");
    let paths: Vec<&Path> = report.offenders().iter().map(|o| o.path()).collect();
    assert_eq!(paths, [Path::new(FIXTURE_FILE)]);
}

// ---------------------------------------------------------------------------
// The exemption, the refusals, and the report
// ---------------------------------------------------------------------------

#[test]
fn the_exempt_spawn_is_not_reported() {
    let source =
        r#"fn exec_on_platform() { childenv::command(shell).arg("-ic").arg(script).exec() }"#;
    let dir = workspace_at(EXEMPT_FILE, source);
    let report = interactive_shell::audit(dir.path()).expect("a verdict");

    assert!(report.is_compliant(), "{report}");
    assert!(
        report.unused_exemptions().is_empty(),
        "the exemption matched, and the report says that it did not: {:?}",
        report.unused_exemptions()
    );
}

#[test]
fn the_exemption_covers_one_function_and_one_spelling() {
    let source = r#"
fn exec_on_platform() { childenv::command(shell).args(["-i", "-c"]).exec() }
fn read() { childenv::command(shell).arg("-ic").output() }
"#;
    let dir = workspace_at(EXEMPT_FILE, source);
    assert_eq!(
        reported_in(&dir),
        ["exec_on_platform: -i -c", "read: -ic"],
        "a different spelling and a different function of the exempt file are findings"
    );
}

/// A copy of the exempt line is the most likely second spawn.
#[test]
fn the_exemption_covers_one_spawn() {
    let source = r#"
fn exec_on_platform() {
    childenv::command(shell).arg("-ic").arg(script).exec();
    childenv::command(shell).arg("-ic").arg(script).output();
}
"#;
    let dir = workspace_at(EXEMPT_FILE, source);
    assert_eq!(reported_in(&dir), ["exec_on_platform: -ic"]);
}

#[test]
fn an_exemption_that_matches_nothing_is_reported() {
    let dir = workspace_at(FIXTURE_FILE, "fn start() {}");
    let report = interactive_shell::audit(dir.path()).expect("a verdict");
    assert_eq!(report.unused_exemptions().len(), EXEMPTIONS.len());
}

#[test]
fn a_file_that_does_not_parse_is_refused() {
    let dir = workspace_at(FIXTURE_FILE, "fn start( {");
    let error = interactive_shell::audit(dir.path()).expect_err("a refusal");
    assert!(matches!(error, InteractiveShellError::Source(_)), "{error}");
    assert!(error.to_string().contains(FIXTURE_FILE), "{error}");
}

#[test]
fn the_report_names_the_remedy() {
    let dir = workspace_at(
        FIXTURE_FILE,
        r#"fn start() { childenv::command(shell).arg("-ic"); }"#,
    );
    let text = interactive_shell::audit(dir.path())
        .expect("a verdict")
        .to_string();
    for part in [FIXTURE_FILE, "start: -ic", "ttydetach::interactive_shell"] {
        assert!(text.contains(part), "{part:?} is not in: {text}");
    }
}

/// The real workspace starts an interactive shell with a script only through
/// `ttydetach`, and in the one place that [`EXEMPTIONS`] names.
#[test]
fn this_workspace_starts_such_a_shell_only_through_ttydetach() {
    let report = interactive_shell::audit(&repository_root()).expect("the audit reaches a verdict");

    assert!(report.is_compliant(), "{report}");
    assert!(
        report.unused_exemptions().is_empty(),
        "an exemption that matches nothing has no purpose: {:?}",
        report.unused_exemptions()
    );
    assert!(
        report
            .files()
            .iter()
            .any(|file| file == Path::new(EXEMPT_FILE)),
        "the guard did not read {EXEMPT_FILE}"
    );
    assert!(
        !report
            .files()
            .iter()
            .any(|file| file == Path::new(ENTRANCE_FILE)),
        "the guard read the entrance itself"
    );
}

//! Holds `--lines` from the command line to the output and the files.
//!
//! Each run gets a home directory of its own, thus it reads the identity of the
//! fixtures and not the identity of the person who runs the tests.

use crate::support::{january, Workspace, USER};
use std::process::Output;

/// The table of the one commit that `workspace_with_one_commit` makes.
const REPORT: &str = "\
Repository  Commits  Code  Tests  Added  Deleted
------------------------------------------------
a                 1     2      0      2        0
------------------------------------------------
Total             1     2      0      2        0
";

/// The range from Monday, January 5, 2026, to the end of that day.
const MONDAY: [&str; 4] = ["--start", "2026-01-05", "--end", "2026-01-05 23:59:59"];

/// A workspace with the repository `code/a`, an empty directory `cwd`, and a home
/// directory.
fn workspace_with_one_commit() -> Workspace {
    let workspace = Workspace::new();
    let a = workspace.repository("code/a");
    a.commit(january(5, 9))
        .write("src/lib.rs", "pub fn one() {}\npub fn two() {}\n")
        .create();
    for directory in ["cwd", "home"] {
        std::fs::create_dir(workspace.path().join(directory)).expect("a directory must be made");
    }
    std::fs::write(
        workspace.path().join("home/.gitconfig"),
        format!("[user]\n\temail = {USER}\n"),
    )
    .expect("the git configuration must write");
    workspace
}

/// Runs `gitrdun <arguments> code` in the directory `cwd` of `workspace`.
fn gitrdun(workspace: &Workspace, arguments: &[&str]) -> Output {
    let home = workspace.path().join("home");
    childenv::fixture_command(env!("CARGO_BIN_EXE_gitrdun"))
        .args(arguments)
        .arg(workspace.path().join("code"))
        .current_dir(workspace.path().join("cwd"))
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("XDG_CONFIG_HOME", &home)
        .output()
        .expect("gitrdun must start")
}

fn stdout(output: &Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The name of each file in the directory `cwd` of `workspace`.
fn files(workspace: &Workspace) -> Vec<String> {
    std::fs::read_dir(workspace.path().join("cwd"))
        .expect("the directory must exist")
        .map(|entry| entry.expect("the entry must be readable").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn lines_prints_the_table_and_makes_no_automatic_file() {
    let workspace = workspace_with_one_commit();

    let mut arguments = MONDAY.to_vec();
    arguments.push("--lines");
    let output = stdout(&gitrdun(&workspace, &arguments));
    assert!(output.ends_with(REPORT), "{output}");
    assert_eq!(files(&workspace), Vec::<String>::new());

    let list = stdout(&gitrdun(&workspace, &MONDAY));
    assert!(list.contains("1 commits across 1 repositories"), "{list}");
    assert_eq!(
        files(&workspace).len(),
        1,
        "the commit list keeps its automatic file"
    );
}

#[test]
fn lines_shows_the_days_of_a_longer_range() {
    let workspace = workspace_with_one_commit();

    let output = stdout(&gitrdun(
        &workspace,
        &["--lines", "--start", "2026-01-04", "--end", "2026-01-07"],
    ));
    assert!(
        output.ends_with(&format!(
            "{REPORT}
Day        Commits  Code  Tests  Added  Deleted
-----------------------------------------------
Mon Jan 5        1     2      0      2        0
"
        )),
        "{output}"
    );
}

#[test]
fn lines_writes_the_file_of_output() {
    let workspace = workspace_with_one_commit();

    let mut arguments = MONDAY.to_vec();
    arguments.extend(["--lines", "--output", "lines.txt"]);
    stdout(&gitrdun(&workspace, &arguments));

    assert_eq!(files(&workspace), ["lines.txt"]);
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("cwd/lines.txt"))
            .expect("the report must be a file"),
        REPORT
    );
}

#[test]
fn lines_with_no_commit_says_so() {
    let workspace = workspace_with_one_commit();

    let output = stdout(&gitrdun(
        &workspace,
        &["--lines", "--claude", "--start", "2026-01-04"],
    ));
    assert!(output.contains("No commits found"), "{output}");
    assert!(!output.contains("Repository  Commits"), "{output}");
}

#[test]
fn lines_refuses_the_summaries_of_ollama() {
    let workspace = workspace_with_one_commit();
    for flag in ["--ollama", "--meta-ollama"] {
        let output = gitrdun(&workspace, &["--lines", flag]);
        let message = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(
            message.contains("--lines") && message.contains(flag),
            "{message}"
        );
    }
}

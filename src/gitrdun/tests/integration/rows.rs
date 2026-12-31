//! Holds which rows of a commit count, and which of them are tests.

use crate::support::{january, options, Fixture, NewCommit, Workspace};
use git2::FileMode;
use gitrdun::git::ScanOptions;
use gitrdun::lines::{LineCounter, Rows};
use jiff::SignedDuration;

/// Four rows of production code and seven rows of a test module.
const LIBRARY: &str = "\
pub fn one() -> u32 {
    1
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_is_one() {
        assert_eq!(super::one(), 1);
    }
}
";

/// The rows of a commit on top of the history of `fixture`.
fn rows(fixture: &Fixture, change: impl FnOnce(NewCommit<'_>) -> NewCommit<'_>) -> Rows {
    let commit = change(fixture.commit(january(6, 9))).create();
    LineCounter::default()
        .count_commit(&fixture.repo, commit)
        .expect("the fixture commit must count")
}

const fn counted(code: u64, tests: u64, deleted: u64) -> Rows {
    Rows {
        code,
        tests,
        deleted,
    }
}

/// `count` rows, each with its own text.
fn numbered_rows(count: usize) -> String {
    (0..count)
        .map(|row| format!("let row_{row} = {row};\n"))
        .collect()
}

#[test]
fn a_new_rust_file_gives_rows_to_both_columns() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");

    let rows = rows(&a, |commit| commit.write("src/lib.rs", LIBRARY));
    assert_eq!(rows, counted(4, 7, 0));
    assert_eq!(rows.added(), 11);
}

#[test]
fn a_changed_file_counts_only_its_changed_rows() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    rows(&a, |commit| commit.write("src/lib.rs", LIBRARY));

    let production = LIBRARY.replace("    1\n", "    2\n    // more\n");
    assert_eq!(
        rows(&a, |commit| commit.write("src/lib.rs", &production)),
        counted(2, 0, 1)
    );
    let test = production.replace("one(), 1", "one(), 2");
    assert_eq!(
        rows(&a, |commit| commit.write("src/lib.rs", &test)),
        counted(0, 1, 1)
    );
}

/// The span of a test comes from the file as it is in the commit. The rows of a
/// hunk that is far from the start of the file have the correct numbers.
#[test]
fn a_row_far_from_the_start_goes_to_the_correct_column() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    let before = format!("{}{LIBRARY}", numbered_rows(100));
    rows(&a, |commit| commit.write("src/lib.rs", &before));

    let after = before
        .replace("row_50 = 50", "row_50 = 0")
        .replace("    #[test]\n", "    // a note\n    #[test]\n");
    assert_eq!(
        rows(&a, |commit| commit.write("src/lib.rs", after)),
        counted(1, 1, 1)
    );
}

#[test]
fn a_renamed_file_counts_only_its_changed_rows() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    let before = numbered_rows(40);
    rows(&a, |commit| commit.write("src/before.rs", &before));

    let after = before.replace("row_7 = 7", "row_7 = 0");
    assert_eq!(
        rows(&a, |commit| commit
            .remove("src/before.rs")
            .write("lib/after.rs", after)),
        counted(1, 0, 1)
    );
}

/// `git` finds each identical file, whatever the count of the files is.
#[test]
fn a_move_of_very_many_files_counts_nothing() {
    const FILES: usize = 1_100;
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    let content = |file: usize| format!("let file_{file} = {file};\n");
    rows(&a, |commit| {
        (0..FILES).fold(commit, |commit, file| {
            commit.write(&format!("old/{file:04}.rs"), content(file))
        })
    });

    let moved = rows(&a, |commit| {
        (0..FILES).fold(commit, |commit, file| {
            commit
                .remove(&format!("old/{file:04}.rs"))
                .write(&format!("new/{file:04}.rs"), content(file))
        })
    });
    assert_eq!(moved, counted(0, 0, 0));
}

/// `git` does not compare more than 1,000 changed files with 1,000 others,
/// because the time grows with the product of the two counts.
#[test]
fn a_move_of_too_many_changed_files_counts_each_file() {
    const FILES: usize = 1_001;
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    let content = |file: usize| format!("// {file}\n{}", numbered_rows(3));
    rows(&a, |commit| {
        (0..FILES).fold(commit, |commit, file| {
            commit.write(&format!("old/{file:04}.rs"), content(file))
        })
    });

    let moved = rows(&a, |commit| {
        (0..FILES).fold(commit, |commit, file| {
            commit
                .remove(&format!("old/{file:04}.rs"))
                .write(&format!("new/{file:04}.rs"), content(file) + "// new\n")
        })
    });
    assert_eq!(moved, counted(5 * 1_001, 0, 4 * 1_001));
}

#[test]
fn a_deleted_file_counts_its_rows() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    rows(&a, |commit| {
        commit
            .write("src/lib.rs", LIBRARY)
            .write("README.md", "# A\n")
    });

    assert_eq!(
        rows(&a, |commit| commit.remove("src/lib.rs").remove("README.md")),
        counted(0, 0, 11)
    );
}

#[test]
fn a_file_that_a_glob_of_cdva_marks_is_all_tests() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");

    assert_eq!(
        rows(&a, |commit| commit
            .write("tests/a.rs", "fn helper() {}\n")
            .write("web/view.test.ts", "one();\ntwo();\n")
            .write("web/view.ts", "one();\n")),
        counted(1, 3, 0)
    );
}

#[test]
fn a_binary_file_counts_nothing() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");

    assert_eq!(
        rows(&a, |commit| commit
            .write("image.png", b"\x89PNG\0\0\n\0\n")
            .write("blob.c", b"int a;\n\0\0\0\n")),
        counted(0, 0, 0)
    );
}

#[test]
fn a_data_file_a_text_and_a_lock_file_count_nothing() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");

    assert_eq!(
        rows(&a, |commit| [
            "README.md",
            "data.json",
            "data.jsonl",
            "ci.yaml",
            "ci.yml",
            "Cargo.toml",
            "setup.ini",
            "setup.cfg",
            "feed.xml",
            "Cargo.lock",
            "package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "notes.txt",
            "LICENSE",
        ]
        .into_iter()
        .fold(commit, |commit, path| commit.write(path, "one\ntwo\n"))),
        counted(0, 0, 0)
    );
}

/// The text of a symbolic link is a path, and a submodule has no text.
#[test]
fn a_symbolic_link_and_a_submodule_count_nothing() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    let library = a.commit(january(5, 9)).create();
    let target = a.repo.blob(b"lib.rs").expect("the target must write");

    assert_eq!(
        rows(&a, |commit| commit
            .entry("link.rs", target, FileMode::Link)
            .entry("vendored/three.js", library, FileMode::Commit)),
        counted(0, 0, 0)
    );
}

/// Git reads a file as text when it holds no NUL byte, thus a Latin-1 source
/// counts.
#[test]
fn a_source_that_is_not_utf_8_counts() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");

    assert_eq!(
        rows(&a, |commit| commit
            .write("latin.c", b"/* caf\xe9 */\nint a;\n")
            .write("日本語/🎉.rs", "let a = \"日本語\";\n")),
        counted(3, 0, 0)
    );
}

#[test]
fn the_last_row_counts_without_a_newline() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");

    assert_eq!(
        rows(&a, |commit| commit.write("a.sh", "one\ntwo")),
        counted(2, 0, 0)
    );
    assert_eq!(
        rows(&a, |commit| commit.write("a.sh", "one\ntwo\n")),
        counted(1, 0, 1)
    );
}

#[test]
fn a_commit_with_no_change_counts_nothing() {
    let workspace = Workspace::new();
    let a = workspace.repository("a");

    assert_eq!(rows(&a, |commit| commit), counted(0, 0, 0));
    assert_eq!(rows(&a, |commit| commit), counted(0, 0, 0));
}

/// A search counts more than one commit at the same time.
#[test]
fn each_commit_of_a_search_keeps_its_own_rows() {
    const COMMITS: u8 = 60;
    let workspace = Workspace::new();
    let a = workspace.repository("a");
    for count in 1..=COMMITS {
        a.commit(january(6, 9) + SignedDuration::from_mins(count.into()))
            .message(&count.to_string())
            .write(&format!("{count}.rs"), numbered_rows(count.into()))
            .create();
    }

    let result = workspace.search(&ScanOptions {
        count_lines: true,
        ..options()
    });
    let lines = result.lines.expect("the search must count rows");
    let [repository] = &lines[..] else {
        panic!("the workspace must hold one repository: {lines:?}");
    };
    let found: Vec<_> = repository
        .commits
        .iter()
        .map(|one| (one.commit.subject().to_string(), one.rows))
        .collect();
    let newest_first: Vec<_> = (1..=COMMITS)
        .rev()
        .map(|count| (count.to_string(), counted(count.into(), 0, 0)))
        .collect();
    assert_eq!(found, newest_first);
}

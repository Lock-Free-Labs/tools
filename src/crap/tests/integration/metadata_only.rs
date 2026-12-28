//! End-to-end tests for an id that names only a metadata directory, driving the
//! real binary.
//!
//! Claude Code writes a directory `<id>/` beside the transcript `<id>.jsonl` of
//! a session. Some ids have the directory and no transcript. `crap` cannot
//! resume such an id, but the id is on the disk, thus the message must not say
//! that no session has it.
//!
//! Each test builds a `root/` that holds the current user (`home`) and, as
//! siblings, the other accounts.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

/// The session id that tests plant as a metadata directory.
const ID: &str = "b81d30f7-ea8e-4bb2-afdb-6754b8e7cf75";
/// The project folder that holds the metadata directory.
const FOLDER: &str = "-proj";

/// The exit code for "no session with that id".
const SESSION_NOT_FOUND_EXIT: i32 = 1;

/// The last two lines of a miss on a metadata directory with no skipped folder.
const NEXT_STEP: &str = "       no fix is known, because there is no transcript of this id.\n\
                         \x20      'crap --status' lists the sessions of the current directory.\n";

/// The last two lines of a miss that `--user` limited.
const WITHOUT_USER_STEP: &str =
    "       run the command again without --user. crap then searches your own tree,\n\
     \x20      the other accounts of this machine, and your backups.\n";

/// The account that the `--user` tests name.
const OTHER: &str = "other";
/// The words that limit the claim of a miss to the account [`OTHER`].
const OTHER_LIMIT: &str = "in the account 'other'";

/// A flat claim that no transcript of the id exists. A message must not make
/// such a claim when the search skipped a folder. It can make such a claim after
/// `--user` only if the same line names the account. The hedged forms "no
/// readable Claude session" and "has no readable transcript" do not match, on
/// purpose.
const ABSENCE_CLAIMS: &[&str] = &["no Claude session", "has no transcript", "no fix is known"];

/// The options of each command form that looks an id up.
const MISS_FORMS: &[&[&str]] = &[
    &[],
    &["--here"],
    &["--expand"],
    &["--here", "--expand"],
    &["--status"],
    &["--forks"],
];

/// The command forms that read the transcript of the id: each entry of
/// [`MISS_FORMS`] but the ones with `--forks`. `--forks` finds the transcript
/// and reports from the fork log, thus a transcript that `crap` cannot read is
/// not a failure for it.
fn reading_forms() -> impl Iterator<Item = &'static &'static [&'static str]> {
    MISS_FORMS.iter().filter(|form| !form.contains(&"--forks"))
}

/// A temp directory of its own for one test. It removes itself on drop.
fn unique_root(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("crap-md-{tag}-"))
        .tempdir()
        .unwrap()
}

/// The projects tree of `account`.
fn projects_of(root: &Path, account: &str) -> PathBuf {
    root.join(account).join(".claude/projects")
}

/// Plants the metadata directory of [`ID`] in `projects`, with the record of one
/// subagent and no transcript. Returns the path of the directory.
fn plant_metadata(projects: &Path) -> PathBuf {
    let dir = projects.join(FOLDER).join(ID);
    let subagents = dir.join("subagents");
    fs::create_dir_all(&subagents).unwrap();
    fs::write(
        subagents.join("agent-x.meta.json"),
        "{\"agentType\":\"general-purpose\",\"spawnDepth\":1}\n",
    )
    .unwrap();
    dir
}

/// Runs `crap <args>` with `HOME` set to `root/home`, from `root/work`.
fn run_crap(root: &Path, args: &[&str]) -> Output {
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(projects_of(root, "home")).unwrap();
    common::crap_command(&root.join("home"))
        .current_dir(&work)
        .args(args)
        .output()
        .expect("crap binary should run")
}

/// Runs `crap <args>`, which must be a miss. Returns its stderr without the ANSI
/// codes.
fn miss_stderr(root: &Path, args: &[&str]) -> String {
    let out = run_crap(root, args);
    let stderr = testcolor::strip_ansi(&String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        out.status.code(),
        Some(SESSION_NOT_FOUND_EXIT),
        "{args:?}: {stderr}"
    );
    assert!(
        out.stdout.is_empty(),
        "{args:?}: a miss must give the shell function nothing to run: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    stderr
}

/// Runs `crap <args>` for an id with only a metadata directory in the own tree,
/// and asserts the whole message.
fn assert_metadata_message(tag: &str, args: &[&str]) {
    let tmp = unique_root(tag);
    let root = tmp.path();
    let own = projects_of(root, "home");
    let metadata = plant_metadata(&own);

    let stderr = miss_stderr(root, args);

    assert_eq!(
        stderr,
        format!(
            "Error: session '{ID}' has no transcript to resume\n\
             \x20      found a metadata directory (usually of a subagent or a non-interactive session) but no {ID}.jsonl:\n\
             \x20        {}\n\
             \x20      looked under {}\n\
             {NEXT_STEP}",
            metadata.display(),
            own.display()
        )
    );
}

#[test]
fn a_resume_of_a_metadata_directory_says_there_is_no_transcript() {
    assert_metadata_message("resume", &[ID]);
}

#[test]
fn here_with_a_metadata_directory_says_there_is_no_transcript() {
    assert_metadata_message("here", &["--here", ID]);
}

#[test]
fn status_with_a_metadata_directory_says_there_is_no_transcript() {
    assert_metadata_message("status", &["--status", ID]);
}

#[test]
fn forks_with_a_metadata_directory_names_the_directory() {
    let tmp = unique_root("forks");
    let root = tmp.path();
    let own = projects_of(root, "home");
    let metadata = plant_metadata(&own);

    let stderr = miss_stderr(root, &["--forks", ID]);

    assert_eq!(
        stderr,
        format!(
            "Error: no Claude session and no fork log line has id '{ID}'\n\
             \x20      found a metadata directory (usually of a subagent or a non-interactive session) but no {ID}.jsonl:\n\
             \x20        {}\n\
             \x20      looked under {}\n\
             {NEXT_STEP}",
            metadata.display(),
            own.display()
        )
    );
}

#[test]
fn a_metadata_directory_in_a_backup_is_found_too() {
    let tmp = unique_root("backup");
    let root = tmp.path();
    let metadata =
        plant_metadata(&root.join("home/claude-backups/alice-work-mac-dot-claude/projects"));

    let stderr = miss_stderr(root, &[ID]);

    assert!(stderr.contains("has no transcript to resume"), "{stderr}");
    assert!(stderr.contains(&metadata.display().to_string()), "{stderr}");
}

#[test]
fn a_transcript_in_another_account_wins_over_a_metadata_directory() {
    let tmp = unique_root("wins");
    let root = tmp.path();
    plant_metadata(&projects_of(root, "home"));
    let folder = projects_of(root, "other").join(FOLDER);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join(format!("{ID}.jsonl")),
        format!("{{\"cwd\":\"{}\"}}\n", root.display()),
    )
    .unwrap();

    let out = run_crap(root, &[ID]);

    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_file_with_the_name_of_the_id_is_not_a_metadata_directory() {
    let tmp = unique_root("file");
    let root = tmp.path();
    let folder = projects_of(root, "home").join(FOLDER);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(ID), "").unwrap();

    let stderr = miss_stderr(root, &[ID]);

    assert!(stderr.contains("no Claude session found"), "{stderr}");
    assert!(!stderr.contains("metadata directory"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn a_metadata_directory_and_a_sealed_folder_give_a_hedged_headline() {
    let tmp = unique_root("sealed");
    let root = tmp.path();
    let metadata = plant_metadata(&projects_of(root, "home"));
    let locked = projects_of(root, "other").join("-locked");
    fs::create_dir_all(&locked).unwrap();
    let Some(seal) = common::Sealed::new(std::slice::from_ref(&locked)) else {
        return;
    };

    let stderr = miss_stderr(root, &[ID]);
    let forks_stderr = miss_stderr(root, &["--forks", ID]);
    drop(seal);

    // The sealed folder can hold the transcript, thus "no transcript" is not
    // certain.
    assert!(
        stderr.starts_with(&format!(
            "Error: session '{ID}' has no readable transcript to resume\n"
        )),
        "{stderr}"
    );
    assert!(stderr.contains(&metadata.display().to_string()), "{stderr}");
    assert!(
        stderr.contains("1 project dir under user 'other' is owner-only and was skipped."),
        "{stderr}"
    );
    assert!(stderr.contains("sudo -u other find"), "{stderr}");
    // The guidance for the skipped folder is the next step.
    assert!(!stderr.contains("no fix is known"), "{stderr}");
    // `--forks` hedges its own headline and names the directory too. It gives
    // the same guidance, thus it also gives no last two lines.
    assert!(
        forks_stderr.starts_with(&format!(
            "Error: no readable Claude session and no fork log line has id '{ID}'\n"
        )),
        "{forks_stderr}"
    );
    assert!(
        forks_stderr.contains("1 project dir under user 'other' is owner-only and was skipped."),
        "{forks_stderr}"
    );
    assert!(
        forks_stderr.contains("sudo -u other find"),
        "{forks_stderr}"
    );
    assert!(
        forks_stderr.contains(&metadata.display().to_string()),
        "{forks_stderr}"
    );
    assert!(!forks_stderr.contains("no fix is known"), "{forks_stderr}");
}

/// Runs `crap <options>` for [`ID`], which must fail. Asserts that no line of
/// its stderr holds an entry of [`ABSENCE_CLAIMS`]. Such a line is permitted
/// only when `limit` gives a text and the line also holds that text.
fn assert_no_flat_claim(root: &Path, options: &[&str], limit: Option<&str>) {
    let mut args = options.to_vec();
    args.push(ID);
    let out = run_crap(root, &args);
    let stderr = testcolor::strip_ansi(&String::from_utf8_lossy(&out.stderr));
    assert!(!out.status.success(), "{options:?}: {stderr}");
    assert!(
        out.stdout.is_empty(),
        "{options:?}: a miss must give the shell function nothing to run: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    for line in stderr.lines() {
        assert!(
            !ABSENCE_CLAIMS.iter().any(|claim| line.contains(claim))
                || limit.is_some_and(|limit| line.contains(limit)),
            "{options:?} makes a flat claim:\n{stderr}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_miss_that_skipped_a_folder_makes_no_flat_claim() {
    let tmp = unique_root("claim");
    let root = tmp.path();
    plant_metadata(&projects_of(root, "home"));
    let locked = projects_of(root, "other").join("-locked");
    fs::create_dir_all(&locked).unwrap();
    let Some(seal) = common::Sealed::new(std::slice::from_ref(&locked)) else {
        return;
    };

    for options in MISS_FORMS {
        assert_no_flat_claim(root, options, None);
    }
    drop(seal);
}

#[test]
fn a_miss_that_user_limited_claims_only_that_account() {
    let tmp = unique_root("user-claim");
    let root = tmp.path();
    plant_metadata(&projects_of(root, OTHER));
    let folder = root
        .join("home/claude-backups/alice-work-mac-dot-claude/projects")
        .join(FOLDER);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join(format!("{ID}.jsonl")),
        format!("{{\"cwd\":\"{}\"}}\n", root.display()),
    )
    .unwrap();

    // clap refuses `--forks` with `--user`.
    for options in MISS_FORMS.iter().filter(|form| !form.contains(&"--forks")) {
        let mut limited = options.to_vec();
        limited.extend(["--user", OTHER]);
        assert_no_flat_claim(root, &limited, Some(OTHER_LIMIT));
    }

    // The step that the message gives must work.
    let out = run_crap(root, &["--status", ID]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn user_with_a_metadata_directory_names_the_account_and_the_next_step() {
    let tmp = unique_root("user-metadata");
    let root = tmp.path();
    let projects = projects_of(root, OTHER);
    let metadata = plant_metadata(&projects);

    let stderr = miss_stderr(root, &["--user", OTHER, ID]);

    assert_eq!(
        stderr,
        format!(
            "Error: session '{ID}' has no transcript to resume {OTHER_LIMIT}\n\
             \x20      found a metadata directory (usually of a subagent or a non-interactive session) but no {ID}.jsonl:\n\
             \x20        {}\n\
             \x20      looked under {}\n\
             {WITHOUT_USER_STEP}",
            metadata.display(),
            projects.display()
        )
    );
}

#[test]
fn user_with_an_unknown_id_names_the_account_and_the_next_step() {
    let tmp = unique_root("user-unknown");
    let root = tmp.path();
    let projects = projects_of(root, OTHER);
    fs::create_dir_all(&projects).unwrap();

    let stderr = miss_stderr(root, &["--user", OTHER, ID]);

    assert_eq!(
        stderr,
        format!(
            "Error: no Claude session found with id '{ID}' {OTHER_LIMIT}\n\
             \x20      looked under {}\n\
             {WITHOUT_USER_STEP}",
            projects.display()
        )
    );
}

/// Plants the transcript of [`ID`] in `projects` with the bytes `contents`.
/// Returns the path of the file.
fn plant_transcript(projects: &Path, contents: &[u8]) -> PathBuf {
    let folder = projects.join(FOLDER);
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join(format!("{ID}.jsonl"));
    fs::write(&file, contents).unwrap();
    file
}

/// One transcript line that records `cwd`.
fn cwd_line(cwd: &Path) -> String {
    format!("{{\"cwd\":\"{}\"}}\n", cwd.display())
}

/// Asserts that `stderr` starts with the headline for a transcript that `crap`
/// found and cannot read.
fn assert_unreadable_headline(stderr: &str) {
    assert!(
        stderr.starts_with(&format!("Error: could not read the transcript of '{ID}': ")),
        "{stderr}"
    );
}

/// Plants in the account [`OTHER`] the metadata directory of [`ID`] and, beside
/// it, a transcript. Returns the path of the transcript.
#[cfg(unix)]
fn plant_beside_metadata(root: &Path) -> PathBuf {
    let projects = projects_of(root, OTHER);
    plant_metadata(&projects);
    plant_transcript(&projects, cwd_line(root).as_bytes())
}

#[cfg(unix)]
#[test]
fn an_unreadable_transcript_is_not_reported_as_absent() {
    let tmp = unique_root("unreadable-claim");
    let root = tmp.path();
    let transcript = plant_beside_metadata(root);
    let Some(seal) = common::Sealed::new(std::slice::from_ref(&transcript)) else {
        return;
    };

    for options in reading_forms() {
        assert_no_flat_claim(root, options, None);
    }
    drop(seal);
}

/// The names of the project folders in the own tree, in sorted order.
#[cfg(unix)]
fn own_folders(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(projects_of(root, "home"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(unix)]
#[test]
fn a_sealed_transcript_of_another_account_gives_the_copy_commands() {
    let tmp = unique_root("unreadable-other");
    let root = tmp.path();
    let transcript = plant_beside_metadata(root);
    let Some(seal) = common::Sealed::new(std::slice::from_ref(&transcript)) else {
        return;
    };

    for options in reading_forms() {
        let mut args = options.to_vec();
        args.push(ID);
        let stderr = miss_stderr(root, &args);
        assert_unreadable_headline(&stderr);
        assert!(
            stderr.contains(&transcript.display().to_string()),
            "{args:?}: {stderr}"
        );
        assert!(stderr.contains("sudo -u other find"), "{args:?}: {stderr}");
        assert!(stderr.contains("sudo -u other cat"), "{args:?}: {stderr}");
        assert!(
            stderr.contains(&format!("crap --here {ID}")),
            "{args:?}: {stderr}"
        );
        assert!(!stderr.contains("metadata directory"), "{args:?}: {stderr}");
        assert!(!stderr.contains("owner-only"), "{args:?}: {stderr}");
        assert_eq!(own_folders(root), Vec::<String>::new(), "{args:?}");
    }
    drop(seal);
}

#[cfg(unix)]
#[test]
fn a_sealed_transcript_in_your_own_tree_asks_for_read_permission() {
    let tmp = unique_root("unreadable-own");
    let root = tmp.path();
    let transcript = plant_transcript(&projects_of(root, "home"), cwd_line(root).as_bytes());
    let Some(seal) = common::Sealed::new(std::slice::from_ref(&transcript)) else {
        return;
    };

    for options in reading_forms() {
        let mut args = options.to_vec();
        args.push(ID);
        let stderr = miss_stderr(root, &args);
        assert_unreadable_headline(&stderr);
        assert!(
            stderr.contains(&transcript.display().to_string()),
            "{args:?}: {stderr}"
        );
        assert!(
            stderr.contains("give your account read permission for this file"),
            "{args:?}: {stderr}"
        );
        assert!(!stderr.contains("sudo"), "{args:?}: {stderr}");
        assert_eq!(own_folders(root), [FOLDER], "{args:?}");
    }
    drop(seal);
}

/// `--here` and `--here --expand` do not need the text of the transcript, thus
/// they continue with bytes that are not UTF-8.
#[test]
fn here_continues_with_a_transcript_that_is_not_utf8() {
    let forms: [&[&str]; 2] = [&["--here", ID], &["--here", "--expand", ID]];
    for args in forms {
        let tmp = unique_root("not-utf8-here");
        let root = tmp.path();
        plant_transcript(&projects_of(root, "home"), b"\xff\xfe\n");

        let out = run_crap(root, args);

        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn a_transcript_that_is_not_utf8_has_no_known_fix() {
    let tmp = unique_root("not-utf8");
    let root = tmp.path();
    let transcript = plant_transcript(&projects_of(root, "home"), b"\xff\xfe\n");

    let forms: [&[&str]; 2] = [&[ID], &["--status", ID]];
    for args in forms {
        let stderr = miss_stderr(root, args);
        assert_unreadable_headline(&stderr);
        assert!(
            stderr.contains(&transcript.display().to_string()),
            "{stderr}"
        );
        assert!(
            stderr.contains("no fix is known for this read error."),
            "{stderr}"
        );
        assert!(!stderr.contains("permission"), "{stderr}");
    }
}

//! `sidecar add <name> [--yes]`, tested through the binary.

use std::fs;
use std::path::Path;

use sidecar::registry::Registry;

use crate::support::{Fixture, GITHUB, HOST, OWNER};

/// The name of the new sidecar in these tests.
const NAME: &str = "pics";

/// A GitHub Enterprise host.
const ENTERPRISE: &str = "ghe.example.com";

/// The text of a file, or an empty string when the file is missing.
fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// The lines of `gh-calls.log` that are not reads.
fn posts(fixture: &Fixture) -> Vec<String> {
    fixture
        .gh_calls()
        .into_iter()
        .filter(|call| call.contains("-X POST"))
        .collect()
}

/// The two files that `sidecar add` edits in the worktree.
fn edited_files(worktree: &Path) -> (String, String) {
    (
        read(&worktree.join("sidecar.toml")),
        read(&worktree.join(".gitignore")),
    )
}

#[test]
fn an_invalid_name_is_refused_before_any_call() {
    let fixture = Fixture::new(&[]);
    let checkout = fixture.main_checkout();
    let before = (
        read(&checkout.join("sidecar.toml")),
        read(&checkout.join(".gitignore")),
    );
    let run = fixture.run(&checkout, &["add", "Bad_Name", "--yes"]);
    assert_eq!(run.code, 1, "{run:?}");
    assert!(run.stderr.contains("Bad_Name"), "{run:?}");
    assert!(
        run.stderr
            .contains("lowercase letters, digits, hyphens and dots"),
        "{run:?}"
    );
    assert!(fixture.gh_calls().is_empty(), "{:?}", fixture.gh_calls());
    assert_eq!(
        before,
        (
            read(&checkout.join("sidecar.toml")),
            read(&checkout.join(".gitignore"))
        )
    );
    assert!(!fixture.main_clone("Bad_Name").exists());
}

/// Asserts that `sidecar add` refuses the `origin` of `fixture`, that the message holds
/// each text of `parts`, and that the run starts no `gh` and changes nothing.
fn assert_origin_is_refused(fixture: &Fixture, env: &[(&str, &str)], parts: &[&str]) {
    let checkout = fixture.main_checkout();
    let before = edited_files(&checkout);
    let run = fixture.run_with_env(&checkout, &["add", NAME, "--yes"], env);
    assert_eq!(run.code, 1, "{run:?}");
    for part in parts {
        assert!(run.stderr.contains(part), "{part:?} not in {run:?}");
    }
    assert!(fixture.gh_calls().is_empty(), "{:?}", fixture.gh_calls());
    assert_eq!(before, edited_files(&checkout));
    assert!(!fixture.main_clone(NAME).exists());
}

#[test]
fn an_origin_on_a_different_host_is_refused_before_any_gh_call() {
    let fixture = Fixture::on_host("gitlab.example.com", &[]);
    let parts = ["gitlab.example.com", "GH_HOST"];
    assert_origin_is_refused(&fixture, &[], &parts);
    assert_origin_is_refused(&fixture, &[("GH_HOST", ENTERPRISE)], &parts);
}

#[test]
fn an_origin_at_a_local_path_is_refused_before_any_gh_call() {
    let fixture = Fixture::new(&[]);
    let local = fixture.remote(HOST);
    fixture.git(
        &fixture.main_checkout(),
        &["remote", "set-url", "origin", &local.to_string_lossy()],
    );
    assert_origin_is_refused(&fixture, &[], &["origin", "github.com"]);
}

#[test]
fn sidecar_add_prints_the_plan_with_the_host_before_it_does_it() {
    for host in [GITHUB, ENTERPRISE] {
        let fixture = Fixture::on_host(host, &[]);
        let run = fixture.run_with_env(
            &fixture.main_checkout(),
            &["add", NAME, "--yes"],
            &[("GH_HOST", ENTERPRISE)],
        );
        let plan = format!(
            "sidecar add will do these steps:\n  \
             - make the private repository {OWNER}/megarepo-data-pics on {host}\n"
        );
        assert!(run.stdout.contains(&plan), "{plan:?} not in {run:?}");
    }
}

#[test]
fn an_existing_public_repository_is_refused_and_nothing_changes() {
    let fixture = Fixture::new(&[]);
    fixture.make_sidecar_remote(NAME);
    fixture.set_visibility("megarepo-data-pics", "public");
    let checkout = fixture.main_checkout();
    let before = edited_files(&checkout);
    let run = fixture.run(&checkout, &["add", NAME, "--yes"]);
    assert_eq!(run.code, 1, "{run:?}");
    assert!(run.stderr.contains("public"), "{run:?}");
    assert_eq!(before, edited_files(&checkout));
    assert!(!fixture.main_clone(NAME).exists());
    assert!(fs::symlink_metadata(fixture.link(&checkout, NAME)).is_err());
    assert!(posts(&fixture).is_empty(), "{:?}", fixture.gh_calls());
}

#[test]
fn without_a_terminal_and_without_yes_add_refuses_and_changes_nothing() {
    let fixture = Fixture::new(&[]);
    let checkout = fixture.main_checkout();
    let before = edited_files(&checkout);
    let run = fixture.run(&checkout, &["add", NAME]);
    assert_eq!(run.code, 1, "{run:?}");
    assert!(run.stderr.contains("--yes"), "{run:?}");
    assert!(posts(&fixture).is_empty(), "{:?}", fixture.gh_calls());
    assert_eq!(before, edited_files(&checkout));
    assert!(!fixture.remote(&format!("megarepo-data-{NAME}")).exists());
    assert!(!fixture.main_clone(NAME).exists());
}

/// The names that the file `sidecar.toml` of `worktree` registers.
fn registered(worktree: &Path) -> Vec<String> {
    Registry::parse(&read(&worktree.join("sidecar.toml")))
        .expect("sidecar.toml is a valid registry")
        .sidecars()
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_new_name_makes_a_private_repository_and_links_it() {
    let fixture = Fixture::new(&[]);
    let worktree = fixture.add_host_worktree("feature");
    let run = fixture.run(&worktree, &["add", NAME, "--yes"]);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(
        fixture.gh_calls().contains(
            &"api --hostname github.com -X POST user/repos -f name=megarepo-data-pics -F private=true --jq .full_name"
                .to_string()
        ),
        "{:?}",
        fixture.gh_calls()
    );
    let remote = fixture.sidecar_remote(NAME);
    let files = fixture.git(&remote, &["ls-tree", "--name-only", "main"]);
    let mut files: Vec<&str> = files.lines().collect();
    files.sort_unstable();
    assert_eq!(files, [".gitattributes", "README.md"]);
    let attributes = fixture.try_git(&remote, &["show", "main:.gitattributes"]);
    assert_eq!(String::from_utf8_lossy(&attributes.stdout), "* -text\n");
    let readme = fixture.git(&remote, &["show", "main:README.md"]);
    assert!(
        readme.contains("megarepo") && readme.contains(NAME),
        "{readme}"
    );
    assert_eq!(registered(&worktree), [NAME]);
    let clone = fixture.main_clone(NAME);
    assert!(clone.join(".git").exists());
    assert_eq!(
        fs::canonicalize(fixture.link(&worktree, NAME)).unwrap(),
        fs::canonicalize(&clone).unwrap()
    );
    assert!(fixture
        .try_git(&worktree, &["check-ignore", "-q", "data/"])
        .status
        .success());
}

#[test]
fn a_new_name_for_an_organization_uses_the_org_path() {
    let fixture = Fixture::new(&[]);
    fixture.set_gh_user("someone-else");
    let run = fixture.run(&fixture.main_checkout(), &["add", NAME, "--yes"]);
    assert_eq!(run.code, 0, "{run:?}");
    assert_eq!(
        posts(&fixture),
        ["api --hostname github.com -X POST orgs/fixture-owner/repos -f name=megarepo-data-pics -F private=true --jq .full_name"]
    );
    assert!(fixture.sidecar_remote(NAME).exists());
}

/// Asserts that each `gh` call names `host`, and that there is a read and a POST.
fn assert_each_gh_call_names(fixture: &Fixture, host: &str) {
    let calls = fixture.gh_calls();
    let start = format!("api --hostname {host} ");
    for call in &calls {
        assert!(call.starts_with(&start), "{call:?} does not name {host}");
    }
    assert!(calls.len() > posts(fixture).len(), "no read: {calls:?}");
    assert_eq!(posts(fixture).len(), 1, "{calls:?}");
}

#[test]
fn an_origin_on_the_host_of_gh_host_asks_that_host() {
    for login in [OWNER, "someone-else"] {
        let fixture = Fixture::on_host(ENTERPRISE, &[]);
        fixture.set_gh_user(login);
        let run = fixture.run_with_env(
            &fixture.main_checkout(),
            &["add", NAME, "--yes"],
            &[("GH_HOST", ENTERPRISE)],
        );
        assert_eq!(run.code, 0, "{run:?}");
        assert_each_gh_call_names(&fixture, ENTERPRISE);
        assert!(fixture.sidecar_remote(NAME).exists());
    }
}

#[test]
fn an_origin_on_github_asks_github_when_gh_host_names_a_different_host() {
    let fixture = Fixture::new(&[]);
    let run = fixture.run_with_env(
        &fixture.main_checkout(),
        &["add", NAME, "--yes"],
        &[("GH_HOST", ENTERPRISE)],
    );
    assert_eq!(run.code, 0, "{run:?}");
    assert_each_gh_call_names(&fixture, GITHUB);
    assert!(fixture.sidecar_remote(NAME).exists());
}

#[test]
fn add_reads_the_url_that_git_uses_and_not_the_raw_url_of_origin() {
    let fixture = Fixture::new(&[]);
    let checkout = fixture.main_checkout();
    let short = format!("gh:{OWNER}/{HOST}.git");
    fixture.git(&checkout, &["remote", "set-url", "origin", &short]);
    let rule = format!("url.git@{GITHUB}:.insteadOf");
    fixture.git(&checkout, &["config", &rule, "gh:"]);
    let run = fixture.run(&checkout, &["add", NAME, "--yes"]);
    assert_eq!(run.code, 0, "{run:?}");
    assert_each_gh_call_names(&fixture, GITHUB);
}

/// Asserts that `sidecar add` adds `/data/` on its own line to a `.gitignore` that
/// starts with `before`.
fn assert_ignore_line_added(before: &str) {
    let fixture = Fixture::new(&[]);
    let checkout = fixture.main_checkout();
    fixture.write(&checkout.join(".gitignore"), before);
    let run = fixture.run(&checkout, &["add", NAME, "--yes"]);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(
        run.stdout.contains("add \"/data/\" to .gitignore"),
        "{run:?}"
    );
    let lines: Vec<String> = read(&checkout.join(".gitignore"))
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines, ["target/", "/data/"]);
    assert!(fixture
        .try_git(&checkout, &["check-ignore", "-q", "data/"])
        .status
        .success());
}

#[test]
fn a_missing_gitignore_line_is_added() {
    assert_ignore_line_added("target/\n");
}

#[test]
fn a_missing_gitignore_line_is_added_after_a_last_line_with_no_newline() {
    assert_ignore_line_added("target/");
}

#[test]
fn add_prints_the_token_step_with_the_settings_url() {
    let fixture = Fixture::new(&[]);
    let run = fixture.run(&fixture.main_checkout(), &["add", NAME, "--yes"]);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(run.stdout.contains("Do these steps by hand:"), "{run:?}");
    assert!(
        run.stdout
            .contains("https://github.com/settings/personal-access-tokens"),
        "{run:?}"
    );
    assert!(
        run.stdout.contains("fixture-owner/megarepo-data-pics"),
        "{run:?}"
    );
}

#[test]
fn add_prints_no_token_step_for_an_origin_on_an_enterprise_host() {
    let fixture = Fixture::on_host(ENTERPRISE, &[]);
    let run = fixture.run_with_env(
        &fixture.main_checkout(),
        &["add", NAME, "--yes"],
        &[("GH_HOST", ENTERPRISE)],
    );
    assert_eq!(run.code, 0, "{run:?}");
    let step = format!(
        "  1. Give CI its own credential that reads {ENTERPRISE}/{OWNER}/megarepo-data-pics, \
         for example an SSH key or a git credential helper. sidecar sends the CI token to \
         github.com only."
    );
    assert!(run.stdout.contains(&step), "{run:?}");
    assert!(
        !run.stdout.contains("settings/personal-access-tokens"),
        "{run:?}"
    );
}

/// The commit that `main` names in the bare remote of the sidecar `NAME`.
fn remote_main(fixture: &Fixture) -> String {
    fixture.git(&fixture.sidecar_remote(NAME), &["rev-parse", "main"])
}

#[test]
fn a_second_add_changes_nothing_and_exits_0() {
    let fixture = Fixture::new(&[]);
    let worktree = fixture.add_host_worktree("feature");
    let first = fixture.run(&worktree, &["add", NAME, "--yes"]);
    assert_eq!(first.code, 0, "{first:?}");
    let link = fixture.link(&worktree, NAME);
    let before = (
        edited_files(&worktree),
        fs::read_link(&link).unwrap(),
        remote_main(&fixture),
    );
    let posts_before = posts(&fixture).len();
    for args in [["add", NAME, "--yes"].as_slice(), ["add", NAME].as_slice()] {
        let run = fixture.run(&worktree, args);
        assert_eq!(run.code, 0, "{args:?}: {run:?}");
        assert!(run.stdout.contains("changes nothing"), "{run:?}");
        assert!(!run.stdout.contains("will do these steps"), "{run:?}");
        assert!(run.stdout.contains("Do these steps by hand:"), "{run:?}");
        assert_eq!(posts(&fixture).len(), posts_before);
        assert_eq!(
            before,
            (
                edited_files(&worktree),
                fs::read_link(&link).unwrap(),
                remote_main(&fixture)
            )
        );
    }
}

#[test]
fn an_existing_private_repository_is_used_and_nothing_is_made() {
    let fixture = Fixture::new(&[]);
    fixture.make_sidecar_remote(NAME);
    let main_before = remote_main(&fixture);
    let worktree = fixture.add_host_worktree("feature");
    let run = fixture.run(&worktree, &["add", NAME, "--yes"]);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(posts(&fixture).is_empty(), "{:?}", fixture.gh_calls());
    assert_eq!(remote_main(&fixture), main_before);
    assert_eq!(registered(&worktree), [NAME]);
    assert!(fs::symlink_metadata(fixture.link(&worktree, NAME)).is_ok());
    assert!(fixture.main_clone(NAME).join(".git").exists());
}

#[test]
fn an_existing_repository_without_main_gets_a_first_commit() {
    let fixture = Fixture::new(&[]);
    fixture.make_empty_sidecar_remote(NAME);
    let run = fixture.run(&fixture.main_checkout(), &["add", NAME, "--yes"]);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(posts(&fixture).is_empty(), "{:?}", fixture.gh_calls());
    let files = fixture.git(
        &fixture.sidecar_remote(NAME),
        &["ls-tree", "--name-only", "main"],
    );
    let mut files: Vec<&str> = files.lines().collect();
    files.sort_unstable();
    assert_eq!(files, [".gitattributes", "README.md"]);
}

#[test]
fn a_crlf_file_keeps_its_crlf_bytes_in_the_blob() {
    let fixture = Fixture::new(&[]);
    let run = fixture.run(&fixture.main_checkout(), &["add", NAME, "--yes"]);
    assert_eq!(run.code, 0, "{run:?}");
    let clone = fixture.main_clone(NAME);
    fs::write(clone.join("a.j2w"), b"1\r\n2\r\n").unwrap();
    fixture.git(&clone, &["-c", "core.autocrlf=input", "add", "a.j2w"]);
    fixture.git(&clone, &["commit", "--quiet", "-m", "crlf"]);
    let blob = fixture.try_git(&clone, &["cat-file", "-p", "HEAD:a.j2w"]);
    assert!(blob.status.success());
    assert_eq!(blob.stdout, b"1\r\n2\r\n");
}

#[test]
fn comments_in_sidecar_toml_stay() {
    const REGISTRY: &str = "# The sidecars of the project.\n\
        # link_dir is where the links go.\n\
        link_dir = \"data\" # the link directory\n\
        sidecars = [\"testdata\"] # the first\n";
    let fixture = Fixture::new(&[]);
    fixture.make_sidecar_remote("testdata");
    let checkout = fixture.main_checkout();
    fixture.write(&checkout.join("sidecar.toml"), REGISTRY);
    let run = fixture.run(&checkout, &["add", NAME, "--yes"]);
    assert_eq!(run.code, 0, "{run:?}");
    let text = read(&checkout.join("sidecar.toml"));
    for line in REGISTRY.lines().filter(|line| line.contains('#')) {
        let (_, rest) = line.split_once('#').unwrap();
        let comment = format!("#{rest}");
        assert!(text.contains(&comment), "{comment} is gone from:\n{text}");
    }
    assert_eq!(registered(&checkout), ["testdata", NAME]);
}

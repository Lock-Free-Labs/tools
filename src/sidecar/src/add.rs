//! `sidecar add <name> [--yes]`: make a sidecar repository and register it.

use std::io::{BufRead, IsTerminal};
use std::path::Path;

use anyhow::anyhow;
use ghrest::{GithubRepo, NotGithub};

use crate::clone::{inspect_clone, CloneState};
use crate::gh;
use crate::git::{MAIN_BRANCH, TOKEN_HOST};
use crate::host::{Host, RegistryPolicy};
use crate::link::{inspect_link, LinkState};
use crate::name::SidecarName;
use crate::registry::{self, REGISTRY_FILE};
use crate::remote::DATA_INFIX;
use crate::setup::run_setup;

/// The question that `sidecar add` asks on standard error.
const QUESTION: &str = "Do these steps? [y/N] ";

/// What the question about the plan decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirmation {
    /// Do the steps.
    Proceed,
    /// Stop. There is no `--yes` and no terminal to ask.
    NeedsYes,
    /// Stop. The user did not answer yes.
    Declined,
}

/// The page of github.com where a person gives the CI token read access to a
/// repository.
const PAT_SETTINGS_URL: &str = "https://github.com/settings/personal-access-tokens";

/// One step of the plan. The plan holds only the steps that are not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    MakeRepository,
    FirstCommit,
    Register,
    Ignore,
    Clone,
    Link,
}

/// What `sidecar add` found before it changed anything.
struct Facts {
    /// The repository of the host on GitHub. The sidecar has the same host and owner.
    origin: GithubRepo,
    repo: String,
    url: String,
    /// The steps that are not done, in the order that `sidecar add` does them.
    steps: Vec<Step>,
}

/// The environment variable that names one more GitHub host, as `gh` reads it.
const GH_HOST_VARIABLE: &str = "GH_HOST";

/// Reads the GitHub repository that the URL `origin` names. `gh_host` is the value of
/// `GH_HOST`.
///
/// # Errors
///
/// Returns an error that names the host and the next step when `origin` is not on
/// `github.com` or on `gh_host`, or when its path is not `OWNER/NAME`.
fn read_origin(origin: &str, gh_host: Option<&str>) -> anyhow::Result<GithubRepo> {
    GithubRepo::read_remote_url(origin, gh_host).map_err(|reason| match reason {
        NotGithub::NoHost => anyhow!(
            "sidecar add makes a repository on GitHub, and the URL of origin names no host. \
             Give origin a URL on github.com: \
             git remote set-url origin git@github.com:OWNER/NAME.git"
        ),
        NotGithub::OtherHost { host } => anyhow!(
            "sidecar add makes a repository on GitHub, and origin is on the host {host}, \
             which is not github.com and not the host of {GH_HOST_VARIABLE}. \
             If {host} is a GitHub Enterprise host, set {GH_HOST_VARIABLE}={host}. \
             If {host} is an SSH alias of github.com, give origin a URL on github.com: \
             git remote set-url origin git@github.com:OWNER/NAME.git"
        ),
        NotGithub::NoOwnerAndName { host } => anyhow!(
            "The URL of origin names no repository OWNER/NAME on {host}. \
             Correct it: git remote set-url origin git@{host}:OWNER/NAME.git"
        ),
    })
}

/// Asks GitHub and git about the sidecar repository. Returns whether the repository
/// exists and whether it has the branch `main`.
fn read_repository(
    host: &Host,
    origin: &GithubRepo,
    repo: &str,
    url: &str,
) -> anyhow::Result<(bool, bool)> {
    match gh::repository_visibility(origin, repo)? {
        None => return Ok((false, false)),
        Some(gh::Visibility::Private) => {}
        Some(gh::Visibility::Other(word)) => anyhow::bail!(
            "The repository {}/{repo} is {word}. A sidecar must be private. \
             sidecar add changes nothing.",
            origin.owner()
        ),
    }
    let heads = host.git().run(
        host.worktree_root(),
        [
            "ls-remote",
            "--heads",
            url,
            &format!("refs/heads/{MAIN_BRANCH}"),
        ],
    );
    if !heads.ok {
        anyhow::bail!("git cannot read {url}: {}", heads.stderr);
    }
    Ok((true, !heads.stdout.is_empty()))
}

/// Reads the state of the world. This function changes nothing.
fn read_facts(host: &Host, name: &SidecarName) -> anyhow::Result<Facts> {
    let gh_host = std::env::var(GH_HOST_VARIABLE).ok();
    let origin = read_origin(host.origin(), gh_host.as_deref())?;
    let repo = host.sidecar_repository(name);
    let url = host.sidecar_url(name)?;
    let (repository_exists, has_main) = read_repository(host, &origin, &repo, &url)?;
    let main_clone = host.main_clone(name);
    let clone_ready = inspect_clone(host.git(), &url, &main_clone) == CloneState::Ready;
    let link_ready = matches!(
        inspect_link(host.git(), &host.link(name), &main_clone),
        LinkState::MainClone | LinkState::Worktree { .. }
    );
    let todo = [
        (Step::MakeRepository, !repository_exists),
        (Step::FirstCommit, !has_main),
        (Step::Register, !host.registry().contains(name)),
        (Step::Ignore, !host.ignores_link_dir()),
        (Step::Clone, !clone_ready),
        (Step::Link, !link_ready),
    ];
    let steps = todo
        .into_iter()
        .filter_map(|(step, needed)| needed.then_some(step))
        .collect();
    Ok(Facts {
        origin,
        repo,
        url,
        steps,
    })
}

/// The line of the plan for `step`.
fn describe(step: Step, host: &Host, name: &SidecarName, facts: &Facts) -> String {
    match step {
        Step::MakeRepository => format!(
            "make the private repository {}/{} on {}",
            facts.origin.owner(),
            facts.repo,
            facts.origin.host()
        ),
        Step::FirstCommit => {
            format!("push a first commit on {MAIN_BRANCH} with README.md and .gitattributes")
        }
        Step::Register => format!("add \"{name}\" to {REGISTRY_FILE}"),
        Step::Ignore => format!("add \"{}\" to {IGNORE_FILE}", host.ignore_line()),
        Step::Clone => format!(
            "clone {} into {}",
            facts.url,
            host.main_clone(name).display()
        ),
        Step::Link => format!(
            "link {} to {}",
            host.link_shown(name),
            host.main_clone(name).display()
        ),
    }
}

/// Runs `sidecar add` in the directory `cwd`. Returns true when the link of the new
/// sidecar is correct at the end.
///
/// # Errors
///
/// Returns an error when the name is not valid or when a step fails.
pub fn run(cwd: &Path, raw_name: &str, yes: bool) -> anyhow::Result<bool> {
    let name = SidecarName::parse(raw_name)?;
    let host = Host::discover(cwd, RegistryPolicy::DefaultWhenMissing)?;
    let facts = read_facts(&host, &name)?;
    if facts.steps.is_empty() {
        println!("The sidecar {name} is ready. sidecar add changes nothing.");
        print_manual_steps(&facts.origin, &facts.repo, &name);
        return Ok(true);
    }
    println!("sidecar add will do these steps:");
    for step in &facts.steps {
        println!("  - {}", describe(*step, &host, &name, &facts));
    }
    let stdin = std::io::stdin();
    match confirm(yes, stdin.is_terminal(), &mut stdin.lock()) {
        Confirmation::Proceed => {}
        Confirmation::NeedsYes => {
            anyhow::bail!("sidecar add needs a yes. Run it in a terminal, or add --yes.")
        }
        Confirmation::Declined => {
            println!("sidecar add changes nothing.");
            return Ok(false);
        }
    }
    do_steps(&host, &name, &facts)
}

/// The name of the file that lists the paths git ignores.
const IGNORE_FILE: &str = ".gitignore";

/// The text of `.gitattributes` in the first commit. It stops git from changing line
/// endings, so a file with `\r\n` keeps its bytes.
const GITATTRIBUTES_TEXT: &str = "* -text\n";

/// The text of `README.md` in the first commit.
fn readme_text(host: &Host, name: &SidecarName) -> String {
    let host_name = host.name();
    let link = host.link_shown(name);
    format!(
        "# {host_name}{DATA_INFIX}{name}\n\n\
         The data of the sidecar `{name}` of the repository `{host_name}`.\n\n\
         `sidecar` links this repository at `{link}` in each worktree of `{host_name}`. \
         Run `sidecar setup` in a worktree of `{host_name}` to clone and link it.\n\n\
         Keep each file below 100 MB, because GitHub refuses a larger file. \
         This repository does not use Git LFS.\n"
    )
}

/// Runs git in `cwd` and turns a failure into an error.
fn git_must(host: &Host, cwd: &Path, args: &[&str]) -> anyhow::Result<()> {
    let result = host.git().run(cwd, args);
    if result.ok {
        Ok(())
    } else {
        anyhow::bail!("git {} failed: {}", args.join(" "), result.stderr)
    }
}

/// Makes the first commit in a scratch repository and pushes it to the sidecar.
fn push_first_commit(host: &Host, name: &SidecarName, url: &str) -> anyhow::Result<()> {
    let scratch = tempfile::tempdir()?;
    let dir = scratch.path();
    std::fs::write(dir.join("README.md"), readme_text(host, name))?;
    std::fs::write(dir.join(".gitattributes"), GITATTRIBUTES_TEXT)?;
    git_must(host, dir, &["init", "--quiet", "-b", MAIN_BRANCH])?;
    git_must(host, dir, &["add", "README.md", ".gitattributes"])?;
    let message = format!("Start the sidecar {name} of {}", host.name());
    git_must(host, dir, &["commit", "--quiet", "-m", &message])?;
    git_must(
        host,
        dir,
        &[
            "push",
            "--quiet",
            url,
            &format!("{MAIN_BRANCH}:refs/heads/{MAIN_BRANCH}"),
        ],
    )
}

/// Adds `line` at the end of the text file `path` on a line of its own. Makes the file
/// when it is missing. Adds a newline first when the file does not end with one.
fn append_line(path: &Path, line: &str) -> anyhow::Result<()> {
    let mut text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(anyhow::Error::new(error).context(format!("cannot read {}", path.display())))
        }
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(line);
    text.push('\n');
    std::fs::write(path, text).map_err(|error| {
        anyhow::Error::new(error).context(format!("cannot write {}", path.display()))
    })
}

/// Does the steps of the plan in order. Returns true when the new link is correct.
fn do_steps(host: &Host, name: &SidecarName, facts: &Facts) -> anyhow::Result<bool> {
    if facts.steps.contains(&Step::MakeRepository) {
        let login = gh::authenticated_user(&facts.origin)?;
        let owner_is_user = facts.origin.owner().eq_ignore_ascii_case(&login);
        gh::create_private_repository(&facts.origin, &facts.repo, owner_is_user)?;
    }
    if facts.steps.contains(&Step::FirstCommit) {
        push_first_commit(host, name, &facts.url)?;
    }
    if facts.steps.contains(&Step::Register) {
        registry::add_name_to_file(&host.worktree_root().join(REGISTRY_FILE), name)?;
    }
    if facts.steps.contains(&Step::Ignore) {
        append_line(&host.worktree_root().join(IGNORE_FILE), &host.ignore_line())?;
    }
    let reloaded = Host::discover(host.worktree_root(), RegistryPolicy::DefaultWhenMissing)?;
    let report = run_setup(&reloaded, Some(name));
    for action in &report.actions {
        println!("{action}");
    }
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    print_manual_steps(&facts.origin, &facts.repo, name);
    Ok(report.unlinked.is_empty())
}

/// Prints the steps that a person does by hand.
fn print_manual_steps(origin: &GithubRepo, repo: &str, name: &SidecarName) {
    println!("Do these steps by hand:");
    if origin.host() == TOKEN_HOST {
        println!(
            "  1. Give the CI token read access to {}/{repo}: {PAT_SETTINGS_URL}",
            origin.owner()
        );
    } else {
        println!(
            "  1. Give CI its own credential that reads {}/{}/{repo}, for example an SSH key or a git credential helper. sidecar sends the CI token to github.com only.",
            origin.host(),
            origin.owner()
        );
    }
    println!("  2. Name the sidecar {name} in the README of the project.");
    println!(
        "  3. Commit {REGISTRY_FILE} and {IGNORE_FILE}, and merge them through a pull request."
    );
}

/// Decides whether to do the steps of the plan.
///
/// With `yes`, it does not read. Without `yes` and without a terminal, it refuses.
/// On a terminal, it asks on standard error and reads one line from `input`.
/// The answer `y` or `yes`, in any case and with spaces around, means yes.
pub fn confirm(yes: bool, is_terminal: bool, input: &mut impl BufRead) -> Confirmation {
    if yes {
        return Confirmation::Proceed;
    }
    if !is_terminal {
        return Confirmation::NeedsYes;
    }
    eprint!("{QUESTION}");
    let mut line = String::new();
    if input.read_line(&mut line).is_err() {
        return Confirmation::Declined;
    }
    if matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Confirmation::Proceed
    } else {
        Confirmation::Declined
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// The message of `read_origin` for a refused URL, with `ghe.example.com` in `GH_HOST`.
    fn refusal(origin: &str) -> String {
        read_origin(origin, Some("ghe.example.com"))
            .expect_err("the origin is refused")
            .to_string()
    }

    #[test]
    fn an_origin_without_an_owner_names_its_host_and_the_repair() {
        for (origin, host) in [
            ("git@github.com:megarepo.git", "github.com"),
            ("https://ghe.example.com/a/b/c", "ghe.example.com"),
        ] {
            let repair = format!("git remote set-url origin git@{host}:OWNER/NAME.git");
            let message = refusal(origin);
            assert!(message.contains(&repair), "{origin}: {message}");
        }
    }

    #[test]
    fn a_refusal_never_prints_the_credentials_of_the_url() {
        for origin in [
            "https://user:s3cr3t@gitlab.example.com/owner/megarepo.git",
            "https://user:s3cr3t@github.com/megarepo.git",
            "ftp://user:s3cr3t@github.com/owner/megarepo.git",
        ] {
            let message = refusal(origin);
            assert!(!message.contains("s3cr3t"), "{message}");
        }
    }

    fn answer(yes: bool, is_terminal: bool, text: &str) -> (Confirmation, u64) {
        let mut input = Cursor::new(text.as_bytes().to_vec());
        let decision = confirm(yes, is_terminal, &mut input);
        (decision, input.position())
    }

    #[test]
    fn the_flag_goes_on_without_a_read() {
        for is_terminal in [true, false] {
            assert_eq!(
                answer(true, is_terminal, "n\n"),
                (Confirmation::Proceed, 0),
                "terminal: {is_terminal}"
            );
        }
    }

    #[test]
    fn no_terminal_and_no_flag_refuses_without_a_read() {
        assert_eq!(answer(false, false, "y\n"), (Confirmation::NeedsYes, 0));
    }

    #[test]
    fn a_yes_answer_on_a_terminal_goes_on() {
        for text in ["y\n", "YES\n", " yes \n", "Y\r\n", "yes"] {
            assert_eq!(
                answer(false, true, text).0,
                Confirmation::Proceed,
                "{text:?}"
            );
        }
    }

    #[test]
    fn any_other_answer_on_a_terminal_stops() {
        for text in ["n\n", "\n", "", "maybe\n", "yess\n", "no\n"] {
            assert_eq!(
                answer(false, true, text).0,
                Confirmation::Declined,
                "{text:?}"
            );
        }
    }
}

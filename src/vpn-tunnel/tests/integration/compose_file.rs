//! The generated compose file, as the real `docker compose` reads it.
//!
//! The tests of this module need the Docker CLI with its compose plugin, and no
//! Docker daemon. `docker compose config` reads files only.

use std::path::Path;
use std::process::Command;

use crate::support::{Fixture, Run};

/// The real `docker compose` in `directory`, with no key and no setting of
/// compose in its environment.
fn docker_compose(directory: &Path, args: &[&str]) -> Command {
    let mut command = childenv::fixture_command("docker");
    command.arg("compose").args(args).current_dir(directory);
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if ["COMPOSE_", "WIREGUARD_", "VPN_"]
            .iter()
            .any(|prefix| text.starts_with(prefix))
        {
            command.env_remove(&name);
        }
    }
    command
}

/// Whether this computer has the Docker CLI with its compose plugin.
///
/// The macOS runner of CI has no Docker. The Linux runner has it, so a Linux
/// run of CI with no Docker is a failure and not a skip.
fn docker_compose_is_installed(directory: &Path) -> bool {
    let installed = docker_compose(directory, &["version"])
        .output()
        .is_ok_and(|output| output.status.success());
    let is_ci = std::env::var_os("CI").is_some();
    assert!(
        installed || !(is_ci && cfg!(target_os = "linux")),
        "the Linux runner of CI must have docker compose"
    );
    if !installed {
        eprintln!("skipped: docker compose is not installed");
    }
    installed
}

/// Runs the real `docker compose` with `args` in `directory`.
fn run(directory: &Path, args: &[&str]) -> Run {
    let output = docker_compose(directory, args)
        .output()
        .expect("docker starts");
    Run::new(&output)
}

#[test]
fn compose_reads_the_file_with_no_key_and_prints_no_warning() {
    let fixture = Fixture::new();
    let tunnel = fixture.generate("a");
    if !docker_compose_is_installed(&tunnel) {
        return;
    }

    let run = run(&tunnel, &["config", "--quiet"]).success();

    assert_eq!(run.stderr, "", "compose puts variables in for each command");
}

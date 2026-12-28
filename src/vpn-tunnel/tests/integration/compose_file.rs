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

    // The real docker also reads the config of the person, and it can print a
    // warning about that. Only a line about a variable is a defect of the file.
    let about_a_variable: Vec<&str> = run
        .stderr
        .lines()
        .filter(|line| line.contains("WIREGUARD_PRIVATE_KEY") || line.contains("is not set"))
        .collect();
    assert_eq!(about_a_variable, Vec::<&str>::new(), "{run:?}");
}

#[test]
fn the_start_command_in_the_compose_file_works_in_the_tunnel_directory() {
    let fixture = Fixture::new();
    let tunnel = fixture.generate("a");
    let text = std::fs::read_to_string(tunnel.join("docker-compose.yml")).expect("the file");
    let command = text
        .split('"')
        .find_map(|quoted| quoted.strip_prefix("vpn-tunnel "))
        .expect("the file names a command of vpn-tunnel");

    let args: Vec<&str> = command.split_whitespace().collect();
    fixture.run_in(&tunnel, &args).success();

    assert_eq!(fixture.starts_and_stops(), ["up"]);
}

#[test]
fn the_override_file_that_generate_prints_puts_a_service_behind_the_tunnel() {
    let fixture = Fixture::new();
    let printed = fixture
        .run(&["generate", "--output-dir", "a", "--container-prefix", "a"])
        .success()
        .stdout;
    let tunnel = fixture.work().join("a");
    assert!(
        printed.contains("a/docker-compose.override.yml:\n"),
        "the text names the file: {printed}"
    );
    assert!(
        printed.contains("vpn-tunnel up --dir 'a'\n"),
        "the text names the command that starts all services: {printed}"
    );
    let example: String = printed
        .lines()
        .skip_while(|line| *line != "  services:")
        .map_while(|line| line.strip_prefix("  "))
        .flat_map(|line| [line, "\n"])
        .collect();
    let compose_file = std::fs::read_to_string(tunnel.join("docker-compose.yml"));
    let commented: String = example
        .lines()
        .map(|line| format!("#   {line}\n"))
        .collect();
    assert!(
        !example.is_empty() && compose_file.expect("the compose file").contains(&commented),
        "the compose file holds the same example: {example}"
    );

    std::fs::write(tunnel.join("docker-compose.override.yml"), example).expect("the override");
    // A new `generate` writes the compose file again, and not this file.
    fixture.generate("a");
    if !docker_compose_is_installed(&tunnel) {
        return;
    }
    let run = run(&tunnel, &["config", "--format", "json"]).success();

    let config: serde_json::Value = serde_json::from_str(&run.stdout).expect("JSON");
    let service = config
        .pointer("/services/my-service")
        .expect("the service of the override file");
    assert_eq!(service["network_mode"], "service:a-gluetun");
    assert_eq!(
        service["depends_on"]["a-gluetun"]["condition"],
        "service_healthy"
    );
}

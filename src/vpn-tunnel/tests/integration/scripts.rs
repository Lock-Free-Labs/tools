//! The generated scripts. Each one works on the tunnel of its own directory,
//! and `start.sh` and `restart.sh` start that tunnel through `vpn-tunnel`.

use crate::support::{Fixture, KEY_1, KEY_2};

#[test]
fn start_sh_starts_the_tunnel_with_a_selected_key() {
    let fixture = Fixture::new();
    fixture.install_vpn_tunnel();
    let tunnel = fixture.generate("a");
    fixture.runs("other-gluetun", KEY_1);

    // The script runs from a different directory.
    let run = fixture.run_script(&tunnel.join("start.sh")).success();

    assert_eq!(fixture.starts_and_stops(), ["up"]);
    assert_eq!(fixture.started_keys(), [Some(KEY_2.to_owned())]);
    assert!(run.stdout.contains("VPN IP: 203.0.113.7\n"), "{run:?}");
}

#[test]
fn restart_sh_restarts_the_tunnel_with_a_selected_key() {
    let fixture = Fixture::new();
    fixture.install_vpn_tunnel();
    let tunnel = fixture.generate("a");
    fixture.runs("other-gluetun", KEY_1);

    fixture.run_script(&tunnel.join("restart.sh")).success();

    assert_eq!(fixture.starts_and_stops(), ["down", "up"]);
    assert_eq!(fixture.started_keys(), [Some(KEY_2.to_owned())]);
}

#[test]
fn each_script_finds_its_tunnel_through_a_symlink() {
    let fixture = Fixture::new();
    fixture.install_vpn_tunnel();
    let tunnel = fixture.generate("a");
    let other = fixture.generate("b");
    fixture.run(&["up", "--dir", "b"]).success();
    // The list comes from the directory, thus it holds each new script.
    let mut scripts: Vec<_> = std::fs::read_dir(&tunnel)
        .expect("the tunnel directory")
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sh"))
        .collect();
    scripts.sort();
    assert!(!scripts.is_empty(), "no script in {}", tunnel.display());
    let expected = tunnel.canonicalize().expect("the tunnel directory");

    for script in &scripts {
        let name = script.file_name().expect("a file name").to_string_lossy();
        // The link is in the directory of a different tunnel.
        let link = other.join(format!("a-{name}"));
        std::os::unix::fs::symlink(script, &link).expect("a link to the script");
        let calls_before = fixture.docker_calls().len();

        fixture.run_script(&link).success();

        let directories: Vec<_> = fixture
            .docker_calls()
            .into_iter()
            .skip(calls_before)
            .filter(|call| call.args.first().is_some_and(|first| first == "compose"))
            .map(|call| call.cwd)
            .collect();
        assert!(!directories.is_empty(), "{name}: no docker compose call");
        assert!(
            directories.iter().all(|directory| *directory == expected),
            "{name}: {directories:?}"
        );
    }
    assert!(fixture.key_of_running("b-gluetun").is_some());
}

#[test]
fn a_script_that_cannot_find_its_directory_does_nothing() {
    let fixture = Fixture::new();
    fixture.install_vpn_tunnel();
    let tunnel = fixture.generate("a");
    let other = fixture.generate("b");
    fixture.realpath_fails();

    for (script, command) in [
        ("start.sh", "up"),
        ("restart.sh", "restart"),
        ("stop.sh", "down"),
        ("logs.sh", "logs"),
        ("status.sh", "status"),
    ] {
        // The working directory holds a different tunnel.
        let run = fixture
            .run_script_in(&other, &tunnel.join(script))
            .failure();
        assert!(
            run.stderr
                .contains(&format!("vpn-tunnel {command} --dir .")),
            "{script}: {run:?}"
        );
    }
    assert_eq!(fixture.docker_calls(), []);
}

#[test]
fn start_sh_names_the_install_command_when_vpn_tunnel_is_not_installed() {
    let fixture = Fixture::new();
    let tunnel = fixture.generate("a");

    for script in ["start.sh", "restart.sh"] {
        let run = fixture.run_script(&tunnel.join(script)).failure();
        assert!(
            run.stderr
                .contains("cargo install --git https://github.com/timmattison/tools vpn-tunnel"),
            "{script}: {run:?}"
        );
    }
    assert_eq!(fixture.docker_calls(), []);
}

//! The generated `start.sh` and `restart.sh` start the tunnel through
//! `vpn-tunnel`.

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
fn start_sh_finds_its_tunnel_through_a_symlink() {
    let fixture = Fixture::new();
    fixture.install_vpn_tunnel();
    let tunnel = fixture.generate("a");
    let link = fixture.home().join("start-a");
    std::os::unix::fs::symlink(tunnel.join("start.sh"), &link).expect("a link to the script");

    fixture.run_script(&link).success();

    let ups = fixture.compose_calls("up");
    let directories: Vec<_> = ups.iter().map(|call| call.cwd.clone()).collect();
    assert_eq!(
        directories,
        [tunnel.canonicalize().expect("the tunnel directory")]
    );
}

#[test]
fn a_script_that_cannot_find_its_directory_does_nothing() {
    let fixture = Fixture::new();
    fixture.install_vpn_tunnel();
    let tunnel = fixture.generate("a");
    let other = fixture.generate("b");
    fixture.realpath_fails();

    for (script, command) in [("start.sh", "up"), ("restart.sh", "restart")] {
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

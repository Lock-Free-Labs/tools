//! `vpn-tunnel generate` writes a tunnel directory that holds no key.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::support::{files_that_hold, Fixture, Run, ITEM, KEY_1, KEY_2};

/// Asserts that no file below `directory` holds a key of the default item.
#[track_caller]
fn assert_no_key_in(directory: &Path) {
    for key in [KEY_1, KEY_2] {
        assert_eq!(
            files_that_hold(directory, key),
            Vec::<PathBuf>::new(),
            "a file of the tunnel directory holds {key}"
        );
    }
}

#[test]
fn no_file_that_generate_writes_holds_a_key() {
    let fixture = Fixture::new();

    let run = fixture.run(&["generate", "--output-dir", "a"]).success();

    let tunnel = fixture.work().join("a");
    assert!(tunnel.join("docker-compose.yml").is_file());
    assert_no_key_in(&tunnel);
    let mode = std::fs::metadata(tunnel.join(".env"))
        .expect("the record")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "a user can add a secret to the file");
    for key in [KEY_1, KEY_2] {
        assert!(!run.stdout.contains(key), "{run:?}");
    }
}

#[test]
fn generate_runs_on_a_computer_with_no_docker() {
    let fixture = Fixture::new();
    let path = fixture.path_without_docker();

    let output = fixture
        .command(
            env!("CARGO_BIN_EXE_vpn-tunnel"),
            &fixture.work(),
            &["generate", "--output-dir", "a"],
        )
        .env("PATH", path)
        .output()
        .expect("vpn-tunnel starts");

    Run::new(&output).success();
}

#[test]
fn an_item_with_no_credential_field_stops_generate_and_names_the_next_step() {
    let fixture = Fixture::new();
    fixture.run(&["generate", "--output-dir", "a"]).success();
    let env_file = fixture.work().join("a").join(".env");
    let before = std::fs::read_to_string(&env_file).expect("the record");
    fixture.item("op://Private/Empty", &[]);

    let run = fixture
        .run(&[
            "generate",
            "--output-dir",
            "a",
            "--op-path",
            "op://Private/Empty",
        ])
        .failure();

    assert!(
        run.stderr
            .contains("no fields matching prefix \"credential\" found in 1Password item \"Empty\""),
        "{run:?}"
    );
    assert!(
        run.stderr
            .contains("Add a field with the name credential to that item"),
        "the error names the next step: {run:?}"
    );
    assert!(
        run.stderr
            .contains("Or name a different item with --op-path."),
        "generate has the --op-path option: {run:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&env_file).expect("the record"),
        before,
        "a failed generate changes no file"
    );
}

#[test]
fn a_path_of_a_field_is_not_a_path_of_an_item() {
    let fixture = Fixture::new();

    let run = fixture
        .run(&["generate", "--op-path", &format!("{ITEM}/credential")])
        .failure();

    assert!(run.stderr.contains("op://vault/item"), "{run:?}");
    assert!(!fixture.work().join("vpn").exists(), "{run:?}");
}

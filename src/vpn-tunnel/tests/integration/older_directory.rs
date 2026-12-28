//! A directory that an older version of `vpn-tunnel` generated. It holds the
//! key in its `.env` file, and it has no record of the 1Password item.

use std::path::PathBuf;

use crate::support::{files_that_hold, Fixture, KEY_1, KEY_2};

/// The key in the `.env` file of the older directory. No credential in
/// 1Password holds it, thus a start that uses it did not select it.
const OLD_KEY: &str = "key-from-the-env-file=";

/// The line that tells the user what to do with an older directory.
const NOTICE: &str = "The .env file of 'old tunnel' holds a WireGuard key, because an older \
                      version of vpn-tunnel wrote it. Run 'vpn-tunnel generate' into this \
                      directory again, with the same options, to remove the key.";

/// Makes the directory `old tunnel` in the layout of the older version.
fn older_directory(fixture: &Fixture) -> PathBuf {
    let directory = fixture.work().join("old tunnel");
    std::fs::create_dir(&directory).expect("the directory");
    std::fs::write(
        directory.join("docker-compose.yml"),
        concat!(
            "services:\n",
            "  old-gluetun:\n",
            "    image: qmcgaw/gluetun:v3.40\n",
            "    container_name: old-gluetun\n",
            "    environment:\n",
            "      - WIREGUARD_PRIVATE_KEY=${WIREGUARD_PRIVATE_KEY}\n",
        ),
    )
    .expect("the compose file");
    std::fs::write(
        directory.join(".env"),
        format!(
            "WIREGUARD_PRIVATE_KEY={OLD_KEY}\n\
             # Used by vpn-tunnel status and generate (not a Docker variable)\n\
             CREDENTIAL_FIELD=credential-2\n"
        ),
    )
    .expect("the .env file");
    directory
}

#[test]
fn up_starts_an_older_directory_with_the_key_of_its_env_file() {
    let fixture = Fixture::new();
    older_directory(&fixture);

    let run = fixture.run(&["up", "--dir", "old tunnel"]).success();

    assert_eq!(
        fixture.started_keys(),
        [None],
        "up gives no key through the environment"
    );
    assert_eq!(
        fixture.key_of_running("old-gluetun").as_deref(),
        Some(OLD_KEY)
    );
    assert_eq!(fixture.op_calls(), Vec::<String>::new());
    let notices = run.stderr.lines().filter(|line| *line == NOTICE).count();
    assert_eq!(notices, 1, "{run:?}");
}

#[test]
fn a_key_in_the_shell_of_the_user_does_not_reach_an_older_directory() {
    // Compose prefers the environment to the .env file.
    let fixture = Fixture::new();
    older_directory(&fixture);

    let status = fixture
        .command(
            env!("CARGO_BIN_EXE_vpn-tunnel"),
            &fixture.work(),
            &["up", "--dir", "old tunnel"],
        )
        .env("WIREGUARD_PRIVATE_KEY", "key-of-the-shell=")
        .output()
        .expect("vpn-tunnel starts")
        .status;

    assert!(status.success(), "{status}");
    assert_eq!(
        fixture.key_of_running("old-gluetun").as_deref(),
        Some(OLD_KEY)
    );
}

#[test]
fn restart_starts_an_older_directory_too() {
    let fixture = Fixture::new();
    older_directory(&fixture);

    let run = fixture.run(&["restart", "--dir", "old tunnel"]).success();

    assert_eq!(fixture.starts_and_stops(), ["down", "up"]);
    assert_eq!(
        fixture.key_of_running("old-gluetun").as_deref(),
        Some(OLD_KEY)
    );
    assert!(run.stderr.contains(NOTICE), "{run:?}");
}

#[test]
fn generate_removes_the_key_from_an_older_directory() {
    let fixture = Fixture::new();
    let directory = older_directory(&fixture);

    fixture
        .run(&[
            "generate",
            "--output-dir",
            "old tunnel",
            "--container-prefix",
            "old",
        ])
        .success();

    for key in [OLD_KEY, KEY_1, KEY_2] {
        assert_eq!(
            files_that_hold(&directory, key),
            Vec::<PathBuf>::new(),
            "a file holds {key}"
        );
    }
    // The label of the last start stays, thus the tunnel gets the credential
    // that it had.
    let run = fixture.run(&["up", "--dir", "old tunnel"]).success();
    assert_eq!(fixture.started_keys(), [Some(KEY_2.to_owned())]);
    assert!(!run.stderr.contains(NOTICE), "{run:?}");
}

#[test]
fn up_refuses_a_directory_with_no_record_and_no_key() {
    let fixture = Fixture::new();
    let directory = older_directory(&fixture);
    let env_file = directory.join(".env");
    let refusal = |name: &str| {
        let run = fixture.run(&["up", "--dir", "old tunnel"]).failure();
        assert!(
            run.stderr
                .contains("names no 1Password item and holds no key"),
            "{name}: {run:?}"
        );
        assert!(
            run.stderr.contains("Run 'vpn-tunnel generate' into"),
            "{name}: {run:?}"
        );
        assert_eq!(fixture.compose_calls("up"), [], "{name}");
    };

    std::fs::write(&env_file, "WIREGUARD_PRIVATE_KEY=\n").expect("the .env file");
    refusal("an empty key");
    std::fs::remove_file(&env_file).expect("the .env file");
    refusal("no .env file");
}

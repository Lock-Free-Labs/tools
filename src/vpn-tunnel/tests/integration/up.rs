//! `vpn-tunnel up` selects the key when the tunnel starts.

use crate::support::{Fixture, Run, ITEM, KEY_1, KEY_2};

#[test]
fn up_gives_the_first_key_of_the_recorded_item_to_compose() {
    let fixture = Fixture::new();
    let item = "op://Work/Tim's other key";
    fixture.item(
        item,
        &[("credential", "other-1="), ("credential-2", "other-2=")],
    );
    fixture
        .run(&["generate", "--output-dir", "a", "--op-path", item])
        .success();
    let tunnel = fixture.work().join("a");

    // The working directory is not the tunnel directory, and it is not the
    // directory where `generate` ran.
    let run = fixture
        .run_in(
            &fixture.home(),
            &["up", "--dir", tunnel.to_str().expect("a UTF-8 path")],
        )
        .success();

    let ups = fixture.compose_calls("up");
    assert_eq!(ups.len(), 1, "{ups:?}");
    let up = ups.first().expect("one call");
    assert_eq!(up.args, ["compose", "up", "-d"]);
    assert_eq!(up.cwd, tunnel.canonicalize().expect("the tunnel directory"));
    assert_eq!(up.key.as_deref(), Some("other-1="));
    for key in ["other-1=", "other-2=", KEY_1, KEY_2] {
        assert!(
            fixture
                .docker_calls()
                .iter()
                .all(|call| call.args.iter().all(|argument| !argument.contains(key))),
            "an argument of a docker call holds {key}: {:?}",
            fixture.docker_calls()
        );
        assert!(
            !run.stdout.contains(key) && !run.stderr.contains(key),
            "{run:?}"
        );
    }
    assert_eq!(
        fixture.op_calls().len(),
        1,
        "generate and up read one cache: {:?}",
        fixture.op_calls()
    );
}

#[test]
fn two_directories_that_were_generated_before_a_start_get_different_keys() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.generate("b");

    fixture.run(&["up", "--dir", "a"]).success();
    let run = fixture.run(&["up", "--dir", "b"]).success();

    assert_eq!(
        fixture.started_keys(),
        [Some(KEY_1.to_owned()), Some(KEY_2.to_owned())]
    );
    assert!(
        run.stdout
            .contains("Using credential: credential-2 (2 available, 1 held by a running tunnel)"),
        "{run:?}"
    );
}

#[test]
fn status_shows_the_credential_that_the_last_up_selected() {
    let fixture = Fixture::new();
    fixture.generate("a");
    let run = fixture.run(&["status", "--dir", "a"]).success();
    assert!(
        !run.stdout.contains("Credential:"),
        "no start selected a credential: {run:?}"
    );

    fixture.runs("other-gluetun", KEY_1);
    fixture.run(&["up", "--dir", "a"]).success();
    let run = fixture.run(&["status", "--dir", "a"]).success();
    assert!(run.stdout.contains("Credential: credential-2\n"), "{run:?}");

    // The tunnel moves to a different credential, and so does the label.
    fixture.run(&["down", "--dir", "a"]).success();
    fixture.stops("other-gluetun");
    fixture.runs("third-gluetun", KEY_2);
    fixture.run(&["up", "--dir", "a"]).success();
    let run = fixture.run(&["status", "--dir", "a"]).success();
    assert!(run.stdout.contains("Credential: credential\n"), "{run:?}");
}

#[test]
fn a_start_keeps_the_other_lines_of_the_env_file() {
    // Compose reads the file too. The compose file takes the time zone from
    // it, for example.
    let fixture = Fixture::new();
    let env_file = fixture.generate("a").join(".env");
    let text = std::fs::read_to_string(&env_file).expect("the record");
    std::fs::write(&env_file, format!("TZ=Europe/Berlin\n{text}# a note\n")).expect("an edit");

    for _ in 0..2 {
        fixture.run(&["up", "--dir", "a"]).success();
    }

    assert_eq!(
        std::fs::read_to_string(&env_file).expect("the record"),
        format!("TZ=Europe/Berlin\n{text}# a note\nCREDENTIAL_FIELD=credential\n")
    );
}

#[test]
fn a_second_up_keeps_the_key_of_the_running_tunnel() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.runs("other-gluetun", KEY_1);
    fixture.run(&["up", "--dir", "a"]).success();
    fixture.stops("other-gluetun");

    // The first credential is free now, and the tunnel does not move to it.
    // Compose thus finds no change and does not create the container again.
    let run = fixture.run(&["up", "--dir", "a"]).success();

    assert_eq!(
        fixture.started_keys(),
        [Some(KEY_2.to_owned()), Some(KEY_2.to_owned())]
    );
    assert!(
        run.stdout.contains(
            "Kept credential-2, because the running tunnel a-gluetun already holds its key."
        ),
        "{run:?}"
    );
}

#[test]
fn a_running_key_stays_when_a_different_credential_holds_it_now() {
    // Somebody exchanges the values of the two fields in 1Password. The label
    // of the last start then names the key of a different field.
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.run(&["up", "--dir", "a"]).success();
    fixture.item(ITEM, &[("credential", KEY_2), ("credential-2", KEY_1)]);
    fixture.run(&["invalidate"]).success();

    fixture.run(&["up", "--dir", "a"]).success();

    assert_eq!(
        fixture.started_keys(),
        [Some(KEY_1.to_owned()), Some(KEY_1.to_owned())]
    );
    let run = fixture.run(&["status", "--dir", "a"]).success();
    assert!(run.stdout.contains("Credential: credential-2\n"), "{run:?}");
}

#[test]
fn a_running_key_that_no_credential_holds_any_more_gives_way_to_the_new_one() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.run(&["up", "--dir", "a"]).success();
    fixture.item(
        ITEM,
        &[("credential", "new-key-1="), ("credential-2", KEY_2)],
    );

    // The cache still holds the old key until `invalidate`.
    fixture.run(&["up", "--dir", "a"]).success();
    fixture.run(&["invalidate"]).success();
    fixture.run(&["up", "--dir", "a"]).success();

    assert_eq!(
        fixture.started_keys(),
        [
            Some(KEY_1.to_owned()),
            Some(KEY_1.to_owned()),
            Some("new-key-1=".to_owned())
        ]
    );
}

#[test]
fn up_stops_when_running_tunnels_hold_every_credential() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.runs("scraper-gluetun", KEY_1);
    fixture.runs("third-gluetun", KEY_2);

    let run = fixture.run(&["up", "--dir", "a"]).failure();

    assert_eq!(fixture.compose_calls("up"), []);
    let expected = concat!(
        "error: every WireGuard credential is held by a running tunnel\n",
        "\n",
        "  credential           -> held by scraper-gluetun\n",
        "  credential-2         -> held by third-gluetun\n",
        "\n",
        "Add another credential to the item in 1Password, then run\n",
        "  vpn-tunnel invalidate --op-path 'op://Private/ProtonVPN WireGuard key'\n",
        "and start this tunnel again. The cache keeps the old list of credentials until then.\n",
        "Or stop an existing tunnel with: vpn-tunnel down --dir <path>\n",
    );
    assert_eq!(run.stderr, expected, "{run:?}");
}

#[test]
fn an_item_that_lost_its_credential_fields_names_generate_as_the_next_step() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.item(ITEM, &[]);
    fixture.run(&["invalidate"]).success();

    for command in ["up", "restart"] {
        let run = fixture.run(&[command, "--dir", "a"]).failure();

        assert!(
            run.stderr
                .contains("Add a field with the name credential to that item"),
            "{command}: {run:?}"
        );
        assert!(
            run.stderr.contains(
                "Or run 'vpn-tunnel generate' into this directory again, with a different \
                 --op-path."
            ),
            "{command} names a step that the user can do: {run:?}"
        );
        assert!(
            !run.stderr
                .contains("Or name a different item with --op-path."),
            "{command} has no --op-path option: {run:?}"
        );
    }
    assert_eq!(fixture.starts_and_stops(), Vec::<String>::new());
}

#[test]
fn up_stops_when_docker_cannot_report_the_running_tunnels() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.docker_is_down("Cannot connect to the Docker daemon\n");

    let run = fixture.run(&["up", "--dir", "a"]).failure();

    assert_eq!(fixture.compose_calls("up"), []);
    assert!(
        run.stderr.contains("Cannot connect to the Docker daemon"),
        "{run:?}"
    );
}

#[test]
fn up_stops_with_the_name_of_docker_when_no_docker_is_installed() {
    let fixture = Fixture::new();
    fixture.generate("a");
    let path = fixture.path_without_docker();

    let output = fixture
        .command(
            env!("CARGO_BIN_EXE_vpn-tunnel"),
            &fixture.work(),
            &["up", "--dir", "a"],
        )
        .env("PATH", path)
        .output()
        .expect("vpn-tunnel starts");

    let run = Run::new(&output).failure();
    assert!(run.stderr.contains("docker not found in PATH"), "{run:?}");
}

#[test]
fn the_health_and_the_ip_come_from_the_recorded_container() {
    // An override file adds a service whose name also holds the word gluetun.
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.has_other_service("a-exporter-for-gluetun");

    let up = fixture.run(&["up", "--dir", "a"]).success();
    let status = fixture.run(&["status", "--dir", "a"]).success();

    for run in [up, status] {
        assert!(run.stdout.contains("VPN IP: 203.0.113.7\n"), "{run:?}");
    }
    let targets: Vec<_> = fixture
        .docker_calls()
        .into_iter()
        .filter(|call| {
            call.args.first().is_some_and(|first| first == "exec")
                || call.args.iter().any(|argument| argument.contains("Health"))
        })
        .collect();
    assert!(
        !targets.is_empty()
            && targets
                .iter()
                .all(|call| call.args.contains(&"a-gluetun".to_owned())),
        "{targets:?}"
    );
}

#[test]
fn a_start_refuses_a_record_that_it_cannot_use() {
    let fixture = Fixture::new();
    let env_file = fixture.generate("a").join(".env");
    let record = std::fs::read_to_string(&env_file).expect("the record");
    let lines_without = |variable: &str| -> String {
        record
            .lines()
            .filter(|line| !line.starts_with(variable))
            .map(|line| format!("{line}\n"))
            .collect()
    };
    let refusal = |name: &str, texts: &[&str]| {
        let run = fixture.run(&["up", "--dir", "a"]).failure();
        for text in texts {
            assert!(run.stderr.contains(text), "{name}: {run:?}");
        }
        assert_eq!(fixture.compose_calls("up"), [], "{name}");
    };
    let generate_again = "Run 'vpn-tunnel generate' into this directory again";

    let bad_item = format!(
        "{}VPN_TUNNEL_OP_PATH=not-a-path\n",
        lines_without("VPN_TUNNEL_OP_PATH=")
    );
    std::fs::write(&env_file, bad_item).expect("the .env file");
    refusal(
        "a path that names no item",
        &["the line VPN_TUNNEL_OP_PATH of", generate_again],
    );

    std::fs::write(&env_file, lines_without("VPN_TUNNEL_CONTAINER=")).expect("the .env file");
    refusal(
        "no container",
        &["has no line VPN_TUNNEL_CONTAINER", generate_again],
    );

    // A directory cannot be read as a file, also by the user root.
    std::fs::remove_file(&env_file).expect("the .env file");
    std::fs::create_dir(&env_file).expect("a directory");
    refusal("a .env that cannot be read", &["cannot read", ".env"]);
}

#[test]
fn a_compose_up_that_fails_stops_the_run() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.compose_fails("up");

    let run = fixture.run(&["up", "--dir", "a"]).failure();

    assert!(
        run.stderr.contains("docker compose exited with status"),
        "{run:?}"
    );
    let health_calls: Vec<_> = fixture
        .docker_calls()
        .into_iter()
        .filter(|call| call.args.iter().any(|argument| argument.contains("Health")))
        .collect();
    assert_eq!(health_calls, []);
}

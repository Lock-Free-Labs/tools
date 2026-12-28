//! `vpn-tunnel up` selects the key when the tunnel starts.

use crate::support::{Fixture, KEY_1, KEY_2};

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

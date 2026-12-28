//! `vpn-tunnel restart` selects the key as `vpn-tunnel up` does.

use crate::support::{Fixture, ITEM, KEY_1, KEY_2};

#[test]
fn restart_gives_a_selected_key_to_compose() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.runs("other-gluetun", KEY_1);

    fixture.run(&["restart", "--dir", "a"]).success();

    assert_eq!(fixture.starts_and_stops(), ["down", "up"]);
    assert_eq!(fixture.started_keys(), [Some(KEY_2.to_owned())]);
    let run = fixture.run(&["status", "--dir", "a"]).success();
    assert!(run.stdout.contains("Credential: credential-2\n"), "{run:?}");
}

#[test]
fn restart_keeps_the_key_of_the_running_tunnel() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.runs("other-gluetun", KEY_1);
    fixture.run(&["up", "--dir", "a"]).success();
    fixture.stops("other-gluetun");

    fixture.run(&["restart", "--dir", "a"]).success();

    assert_eq!(
        fixture.started_keys(),
        [Some(KEY_2.to_owned()), Some(KEY_2.to_owned())]
    );
}

#[test]
fn restart_moves_to_the_new_key_when_no_credential_holds_the_running_one() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.run(&["up", "--dir", "a"]).success();
    fixture.item(
        ITEM,
        &[("credential", "new-key-1="), ("credential-2", KEY_2)],
    );
    fixture.run(&["invalidate"]).success();

    fixture.run(&["restart", "--dir", "a"]).success();

    assert_eq!(
        fixture.started_keys(),
        [Some(KEY_1.to_owned()), Some("new-key-1=".to_owned())]
    );
}

#[test]
fn a_restart_that_cannot_select_a_key_stops_no_tunnel() {
    // The key of the running tunnel left 1Password, and other tunnels hold
    // each new key. The old tunnel still works, thus it must stay.
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.runs("a-gluetun", "old-key=");
    fixture.runs("scraper-gluetun", KEY_1);
    fixture.runs("third-gluetun", KEY_2);

    let run = fixture.run(&["restart", "--dir", "a"]).failure();

    assert!(
        run.stderr
            .contains("every WireGuard credential is held by a running tunnel"),
        "{run:?}"
    );
    assert_eq!(fixture.starts_and_stops(), Vec::<String>::new());
}

#[test]
fn a_restart_whose_stop_fails_keeps_the_label_of_the_running_tunnel() {
    let fixture = Fixture::new();
    fixture.generate("a");
    fixture.run(&["up", "--dir", "a"]).success();
    // Another tunnel holds the first key now, thus a restart selects the
    // second credential.
    fixture.runs("other-gluetun", KEY_1);
    fixture.compose_fails("down");

    fixture.run(&["restart", "--dir", "a"]).failure();

    assert_eq!(fixture.starts_and_stops(), ["up", "down"]);
    assert_eq!(fixture.key_of_running("a-gluetun").as_deref(), Some(KEY_1));
    let run = fixture.run(&["status", "--dir", "a"]).success();
    assert!(run.stdout.contains("Credential: credential\n"), "{run:?}");
}

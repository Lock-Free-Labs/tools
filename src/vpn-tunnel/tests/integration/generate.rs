//! `vpn-tunnel generate` writes a tunnel directory that holds no key.

use std::path::{Path, PathBuf};

use crate::support::{files_that_hold, Fixture, ITEM, KEY_1, KEY_2};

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
    for key in [KEY_1, KEY_2] {
        assert!(!run.stdout.contains(key), "{run:?}");
    }
}

//! End-to-end tests of the 1Password service account token. Each test runs the
//! real `op-cache` binary with a fake `op` that records its environment.

use crate::support::{Fixture, REFERENCE};
use gitscratch::testing::{child_ran, run_child_half};
use shellquote::shell_quote;
use std::fs;

/// Tells a test that it runs as the child half of itself.
const CHILD_MARKER: &str = "OP_CACHE_TEST_CHILD";

/// A value that must stay in the shell of the person who runs the tests.
const DECOY: &str = "decoy-of-the-shell";

/// Installs a fake `op` that appends its environment to a file, and then runs
/// `body`.
fn install_recording_op(fixture: &Fixture, body: &str) {
    let environment = shell_quote(&fixture.path("op-environment").to_string_lossy());
    fixture.install_fake_op(&format!("env >> {environment}\n{body}"));
}

/// The environment of each run of the recording `op`, one variable on a line.
fn op_environment(fixture: &Fixture) -> String {
    fs::read_to_string(fixture.path("op-environment")).expect("op recorded its environment")
}

/// The fixture must hide the 1Password settings of the shell, or a test reads
/// the real token of the person who runs it. The parent half states the decoys,
/// because a test cannot change the environment of its own process.
#[test]
fn the_fixture_hides_the_1password_settings_of_the_shell() {
    if std::env::var_os(CHILD_MARKER).is_some() {
        let fixture = Fixture::new();
        install_recording_op(&fixture, "echo value");

        let output = fixture.read(REFERENCE);

        assert!(
            output.status.success(),
            "op-cache failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let environment = op_environment(&fixture);
        assert!(
            !environment.contains(DECOY),
            "a setting of the shell reached op: {environment}"
        );
        child_ran();
        return;
    }
    let outcome = run_child_half(
        "service_account::the_fixture_hides_the_1password_settings_of_the_shell",
        |child| {
            child
                .env(CHILD_MARKER, "1")
                .env("OP_SERVICE_ACCOUNT_TOKEN", DECOY)
                .env("OP_CONNECT_HOST", DECOY)
                .env("XDG_CONFIG_HOME", format!("/{DECOY}"));
        },
    );
    if let Err(report) = outcome {
        panic!("{report}");
    }
}

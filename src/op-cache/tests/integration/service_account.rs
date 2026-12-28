//! End-to-end tests of the 1Password service account token. Each test runs the
//! real `op-cache` binary with a fake `op` that records its environment.

use crate::support::{unique_token, Fixture, REFERENCE};
use gitscratch::testing::{child_ran, run_child_half};
use shellquote::shell_quote;
use std::fs;

/// Tells a test that it runs as the child half of itself.
const CHILD_MARKER: &str = "OP_CACHE_TEST_CHILD";

/// A value that must stay in the shell of the person who runs the tests.
const DECOY: &str = "decoy-of-the-shell";

/// The mode of a token file that op-cache accepts.
const PRIVATE_MODE: u32 = 0o600;

/// One way to make op-cache run `op`.
struct Request {
    /// The arguments of `op-cache`.
    args: &'static [&'static str],
    /// The body of a fake `op` that gives the value of this request.
    answer: &'static str,
}

/// One request for each operation of `op`.
const REQUESTS: [Request; 3] = [
    Request {
        args: &["read", REFERENCE],
        answer: "echo value",
    },
    Request {
        args: &["read-binary", "op://Private/Item/file.png", "out/file.png"],
        answer: "printf value > \"$3\"",
    },
    Request {
        args: &["list-fields", "op://Private/Item"],
        answer: r#"echo '{"title":"Item","fields":[{"label":"credential","value":"value"}]}'"#,
    },
];

/// A token with the prefix of a service account token, which no other test
/// shares.
fn service_account_token(label: &str) -> String {
    format!("ops_{}", unique_token(label))
}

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

/// The value of the variable `name` in `environment`, which holds one variable
/// on each line.
fn variable<'a>(environment: &'a str, name: &str) -> Option<&'a str> {
    environment
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
}

#[test]
fn each_operation_gives_op_the_trimmed_token_of_the_file() {
    for Request { args, answer } in REQUESTS {
        let fixture = Fixture::new();
        let token = service_account_token("file");
        fixture.write_token_file(format!(" \n{token}\n\n"), PRIVATE_MODE);
        install_recording_op(&fixture, answer);

        let output = fixture.command().args(args).output().expect("run op-cache");

        assert!(
            output.status.success(),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let environment = op_environment(&fixture);
        assert_eq!(
            variable(&environment, "OP_SERVICE_ACCOUNT_TOKEN"),
            Some(token.as_str()),
            "{args:?} gave op a different token"
        );
        assert_eq!(
            variable(&environment, "OP_BIOMETRIC_UNLOCK_ENABLED"),
            Some("false"),
            "{args:?} let op use the desktop app"
        );
    }
}

/// The rule of the audit trail: only an absolute `XDG_CONFIG_HOME` counts.
#[test]
fn the_token_file_is_below_home_without_a_usable_xdg_config_home() {
    for configured in [None, Some(""), Some("relative")] {
        let fixture = Fixture::new();
        let token = service_account_token("home");
        fixture.write_token_file(&token, PRIVATE_MODE);
        fs::rename(fixture.path("config"), fixture.path("home").join(".config"))
            .expect("move the configuration below the home directory");
        install_recording_op(&fixture, "echo value");

        let mut command = fixture.command();
        match configured {
            Some(value) => command.env("XDG_CONFIG_HOME", value),
            None => command.env_remove("XDG_CONFIG_HOME"),
        };
        let output = command
            .args(["read", REFERENCE])
            .output()
            .expect("run op-cache");

        assert!(
            output.status.success(),
            "XDG_CONFIG_HOME={configured:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            variable(&op_environment(&fixture), "OP_SERVICE_ACCOUNT_TOKEN"),
            Some(token.as_str()),
            "XDG_CONFIG_HOME={configured:?} hid the token file below HOME"
        );
    }
}

//! `ufa config check`, from the command line to the two output streams and the
//! exit status.
//!
//! No test here gives a Site Manager key that the check can send, because the
//! binary sends it to the real API. The unit tests of `config_check` cover that
//! request.

use crate::support::{Controller, Home};

/// The exit status of a report with no problem.
const NO_PROBLEM: Option<i32> = Some(0);

/// The exit status of a report with a problem.
const A_PROBLEM: Option<i32> = Some(1);

/// The command line of the check.
const CHECK: [&str; 2] = ["config", "check"];

/// The config file of issue #1065, with a typing error in `op_path`.
const CONFIG_WITH_A_TYPING_ERROR: &str = "url = \"https://127.0.0.1:9\"\n\
     op_pth = \"op://Private/ufa/key - x port 443\"\n";

/// A controller that takes each key.
fn controller() -> Controller {
    Controller::start(vec![(
        "/info",
        r#"{"applicationVersion":"9.3.45"}"#.to_string(),
    )])
}

/// The config file of the issue gives a warning and a problem, and the exit
/// status tells a script about the problem.
#[test]
fn the_config_file_of_the_issue_gives_a_warning_and_a_problem() {
    let home = Home::with_config(CONFIG_WITH_A_TYPING_ERROR);
    let path = home.config_path();

    let run = home.run(&[], &CHECK);

    assert_eq!(run.status, A_PROBLEM, "got {run:?}");
    for text in [
        "[warning] config file",
        "`op_pth`",
        "`op_path`",
        "[problem] controller key",
        "ufa config setup",
        &path.display().to_string(),
    ] {
        assert!(
            run.stdout.contains(text),
            "standard output must hold {text:?}, got {run:?}"
        );
    }
    assert_eq!(run.stderr, "", "the report is the whole answer");
    assert_eq!(
        std::fs::read_to_string(&path).expect("the config file stays"),
        CONFIG_WITH_A_TYPING_ERROR,
        "the check must leave the config file as it was"
    );
}

/// Each command works with a key that `ufa` does not know, so a warning does
/// not change the exit status.
#[test]
fn a_report_with_only_a_warning_exits_0() {
    let controller = controller();
    let home = Home::with_config(&format!(
        "url = \"{}\"\napi_key = \"a-key\"\nurl_of_the_old_controller = \"x\"\n",
        controller.url
    ));

    let run = home.run(&[], &CHECK);

    assert_eq!(run.status, NO_PROBLEM, "got {run:?}");
    assert!(run.stdout.contains("[warning] config file"), "got {run:?}");
    assert!(
        run.stdout.contains("[ok] controller connection"),
        "got {run:?}"
    );
}

/// The settings of the environment and of the `.env` file beside the config
/// file count, as they do for each command.
#[test]
fn the_check_reads_the_environment_and_the_settings_file() {
    let controller = controller();
    let home = Home::with_config("");
    std::fs::write(
        home.config_path().with_file_name(".env"),
        "UNIFI_API_KEY=a-key\n",
    )
    .expect("a settings file");

    let run = home.run(&[("UNIFI_URL", &controller.url)], &CHECK);

    assert_eq!(run.status, NO_PROBLEM, "got {run:?}");
    assert!(run.stdout.contains("UNIFI_API_KEY"), "got {run:?}");
    assert!(
        run.stdout.contains("[ok] controller connection"),
        "got {run:?}"
    );
}

/// `--output json` gives one document with the same entries, and the exit
/// status stays the same.
#[test]
fn the_json_report_is_one_document_with_the_exit_status_of_the_text() {
    let run = Home::empty().run(&[], &["config", "check", "--output", "json"]);

    assert_eq!(run.status, A_PROBLEM, "got {run:?}");
    let document: serde_json::Value =
        serde_json::from_str(&run.stdout).expect("standard output holds one document");
    let results: Vec<(&str, &str)> = document
        .as_array()
        .expect("the document is a list")
        .iter()
        .map(|entry| {
            let text = |key: &str| entry[key].as_str().expect("the entry has the key");
            (text("check"), text("result"))
        })
        .collect();
    assert_eq!(
        results,
        [
            ("config-file", "not-configured"),
            ("controller-url", "not-configured"),
            ("controller-key", "not-configured"),
            ("controller-connection", "not-configured"),
            ("site-manager-key", "not-configured"),
            ("site-manager-connection", "not-configured"),
            ("configuration", "problem"),
        ]
    );
}

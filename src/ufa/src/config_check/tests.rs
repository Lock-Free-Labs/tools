//! The checks of `ufa config check`, with no process, no real 1Password, and no
//! network.
//!
//! Each test gives the check a config file in a directory of its own, a
//! [`TestVault`] in place of 1Password, and a [`TestServer`] in place of each
//! API.

use super::{check_configuration, has_a_problem, Check, Entry, Outcome, Settings};
use crate::test_support::{FAKE_CLOUD_KEY, FAKE_CONTROLLER_KEY};
use crate::test_vault::{TempConfigDir, TestVault};
use std::fs;

/// A 1Password reference of a controller key.
const REFERENCE: &str = "op://Private/ufa/key - 192.168.1.1 port 443";

/// A 1Password reference of a Site Manager key.
const SITE_MANAGER_REFERENCE: &str = "op://Private/ufa/site manager key";

/// The form that a report gives for a 1Password reference.
const REFERENCE_FORM: &str = "op://<vault>/<item>/<field>";

/// The command that sets up the controller.
const SETUP: &str = "ufa config setup";

/// The command that sets up the Site Manager key.
const CLOUD_SETUP: &str = "ufa config cloud";

/// The config file of issue #1065, with a typing error in `op_path`. No server
/// listens on port 9 of the loopback address.
const CONFIG_WITH_A_TYPING_ERROR: &str = "url = \"https://127.0.0.1:9\"\n\
     op_pth = \"op://Private/ufa/key - x port 443\"\n";

/// Each key that ufa knows in the config file. Stated here rather than read
/// from the production function, so a key that the report omits fails a test.
const KNOWN_KEYS: [&str; 6] = [
    "url",
    "api_key",
    "insecure",
    "site_manager_api_key",
    "op_path",
    "sm_op_path",
];

/// A person who runs `ufa config check`: a config directory, and what the
/// flags and the environment give.
struct Person {
    /// The config directory. The settings name the config file in it.
    directory: TempConfigDir,
    /// What the flags and the environment give.
    settings: Settings,
}

impl Person {
    /// A person with no config file, no flag, and no variable.
    fn with_no_configuration(label: &str) -> Self {
        let directory = TempConfigDir::new(label);
        let settings = Settings {
            config_path: directory.config_file(),
            url: None,
            api_key: None,
            insecure: None,
            site_manager_api_key: None,
        };
        Self {
            directory,
            settings,
        }
    }

    /// A person whose config file holds `text`, with no flag and no variable.
    fn with_config(label: &str, text: &str) -> Self {
        let person = Self::with_no_configuration(label);
        fs::create_dir_all(&person.directory.dir).expect("a config directory");
        fs::write(&person.settings.config_path, text).expect("a config file");
        person
    }

    /// The path of the config file, as a report shows it.
    fn path(&self) -> String {
        self.settings.config_path.display().to_string()
    }

    /// Run the check with `vault` in place of 1Password. A request to the Site
    /// Manager API fails the test.
    async fn check(&self, vault: &TestVault) -> Vec<Entry> {
        let mut notes = Vec::new();
        check_configuration(
            &self.settings,
            vault,
            |_| panic!("this test must send no request to the Site Manager API"),
            &mut notes,
        )
        .await
        .expect("a vector takes each note")
    }
}

/// A 1Password that no read reaches.
fn no_1password() -> TestVault {
    TestVault::new("no-1password", &[], None)
}

/// The entry of `check`.
#[track_caller]
fn entry(entries: &[Entry], check: Check) -> &Entry {
    let found: Vec<&Entry> = entries
        .iter()
        .filter(|entry| entry.check == check)
        .collect();
    let [entry] = found.as_slice() else {
        panic!("the report must hold one entry for {check:?}, got {entries:#?}");
    };
    entry
}

/// The result of each check, in the order of the report.
fn results(entries: &[Entry]) -> Vec<(Check, Outcome)> {
    entries
        .iter()
        .map(|entry| (entry.check, entry.result))
        .collect()
}

/// Assert that the entry of `check` has `result`, and that its source, its
/// fact and its next step hold the given texts.
#[track_caller]
fn assert_entry(
    entries: &[Entry],
    check: Check,
    result: Outcome,
    source: &[&str],
    fact: &[&str],
    next_step: &[&str],
) {
    let entry = entry(entries, check);
    assert_eq!(entry.result, result, "got {entry:#?}");
    for (part, text, wanted) in [
        ("source", &entry.source, source),
        ("fact", &entry.fact, fact),
        ("next step", &entry.next_step, next_step),
    ] {
        let text = text.as_deref().unwrap_or_default();
        for wanted in wanted {
            assert!(
                text.contains(wanted),
                "the {part} must hold {wanted:?}, got {entry:#?}"
            );
        }
    }
}

// --- The config file ---------------------------------------------------------

/// The file of issue #1065: the report names the key with the typing error and
/// each key that ufa knows, and it says that the controller key is missing.
#[tokio::test]
async fn a_key_that_ufa_does_not_know_is_a_warning_that_names_the_known_keys() {
    let person = Person::with_config("unknown-key", CONFIG_WITH_A_TYPING_ERROR);
    let path = person.path();

    let entries = person.check(&no_1password()).await;

    let mut fact = vec!["`op_pth`"];
    let known: Vec<String> = KNOWN_KEYS.iter().map(|key| format!("`{key}`")).collect();
    fact.extend(known.iter().map(String::as_str));
    assert_entry(
        &entries,
        Check::ConfigFile,
        Outcome::Warning,
        &[&path],
        &fact,
        &["Correct the name"],
    );
    assert_entry(
        &entries,
        Check::ControllerKey,
        Outcome::Problem,
        &[],
        &["no key"],
        &[SETUP, "`op_path`", &path],
    );
    assert!(has_a_problem(&entries));
}

/// The report names each key that ufa does not know, and not only the first.
#[tokio::test]
async fn each_key_that_ufa_does_not_know_is_named() {
    let person = Person::with_config("unknown-keys", "url_ = \"x\"\n[controller]\nurl = \"y\"\n");

    let entries = person.check(&no_1password()).await;

    assert_entry(
        &entries,
        Check::ConfigFile,
        Outcome::Warning,
        &[],
        &["`url_`", "`controller`"],
        &[],
    );
}

/// A config file that cannot be parsed is a problem, and each setting that the
/// file can hold is skipped, because nobody knows if the file holds it.
#[tokio::test]
async fn a_file_that_cannot_be_parsed_is_a_problem_that_names_the_position() {
    let person = Person::with_config("unparsable", "insecure = true\nurl = \"https://a\n");
    let path = person.path();

    let entries = person.check(&no_1password()).await;

    assert_entry(
        &entries,
        Check::ConfigFile,
        Outcome::Problem,
        &[&path],
        &["line 2"],
        &["Correct", SETUP],
    );
    for check in [
        Check::ControllerUrl,
        Check::ControllerKey,
        Check::SiteManagerKey,
    ] {
        assert_entry(
            &entries,
            check,
            Outcome::Skipped,
            &[],
            &["config file"],
            &[],
        );
    }
    assert!(has_a_problem(&entries));
}

/// A directory in place of the config file cannot be read.
#[tokio::test]
async fn a_file_that_cannot_be_read_is_a_problem() {
    let person = Person::with_no_configuration("unreadable");
    fs::create_dir_all(&person.settings.config_path).expect("a directory");
    let path = person.path();

    let entries = person.check(&no_1password()).await;

    assert_entry(
        &entries,
        Check::ConfigFile,
        Outcome::Problem,
        &[&path],
        &["read"],
        &["permission"],
    );
}

/// A command reads a config file below a directory that it cannot open as no
/// file at all. The person then gets advice to run setup, and setup fails too.
/// So the check names the true cause.
#[tokio::test]
async fn a_config_directory_that_cannot_be_opened_is_a_problem() {
    let person = Person::with_no_configuration("no-directory");
    // A file in place of the directory. A mode of 0 does not stop root.
    fs::write(&person.directory.dir, "").expect("a file");

    let entries = person.check(&no_1password()).await;
    let _ = fs::remove_file(&person.directory.dir);

    assert_eq!(
        entry(&entries, Check::ConfigFile).result,
        Outcome::Problem,
        "got {entries:#?}"
    );
}

// --- The controller URL ------------------------------------------------------

#[tokio::test]
async fn a_controller_key_with_no_url_is_a_problem_of_the_url() {
    let person = Person::with_config(
        "no-url",
        &format!("api_key = \"{FAKE_CONTROLLER_KEY}\"\nurl = \" \"\n"),
    );
    let path = person.path();

    let entries = person.check(&no_1password()).await;

    assert_entry(
        &entries,
        Check::ControllerUrl,
        Outcome::Problem,
        &[],
        &["no URL"],
        &[SETUP, "`url`", &path],
    );
    assert_entry(
        &entries,
        Check::ControllerKey,
        Outcome::Ok,
        &["`api_key`", &path],
        &[],
        &[],
    );
}

/// A URL with a different scheme, with no scheme, or with no host reaches no
/// controller.
#[tokio::test]
async fn a_url_that_is_not_http_with_a_host_is_a_problem() {
    for url in [
        "192.168.1.1",
        "unifi.local:8443",
        "ftp://192.168.1.1",
        "https://",
        "file:///etc/hosts",
        "https://192.168.1.1:99999",
    ] {
        let person = Person::with_config(
            "bad-url",
            &format!("url = \"{url}\"\napi_key = \"{FAKE_CONTROLLER_KEY}\"\n"),
        );
        let path = person.path();

        let entries = person.check(&no_1password()).await;

        assert_entry(
            &entries,
            Check::ControllerUrl,
            Outcome::Problem,
            &["`url`", &path],
            &["http", "host"],
            &["https://192.168.1.1", &path],
        );
        assert_entry(
            &entries,
            Check::ControllerConnection,
            Outcome::Skipped,
            &[],
            &["controller URL"],
            &[],
        );
    }
}

#[tokio::test]
async fn a_cloud_console_url_is_a_problem() {
    for url in [
        "https://unifi.ui.com/consoles/ABC123/network/default/dashboard",
        "HTTPS://UniFi.ui.com/consoles/ABC123",
    ] {
        let mut person = Person::with_no_configuration("cloud-url");
        person.settings.url = Some(url.to_string());
        person.settings.api_key = Some(FAKE_CONTROLLER_KEY.into());

        let entries = person.check(&no_1password()).await;

        assert_entry(
            &entries,
            Check::ControllerUrl,
            Outcome::Problem,
            &["--url", "UNIFI_URL"],
            &["cloud console"],
            &["https://192.168.1.1", "ufa cloud"],
        );
    }
}

// --- The two keys ------------------------------------------------------------

/// A credential of the config file, and what the report says about it.
struct KeyCase {
    /// The check of the key.
    check: Check,
    /// The check that sends the key.
    connection: Check,
    /// The config file text that makes the other settings of the part correct.
    rest: &'static str,
    /// The field that holds the 1Password reference.
    field: &'static str,
    /// A correct reference.
    reference: &'static str,
    /// The command that sets up the key.
    setup: &'static str,
}

/// The controller key and the Site Manager key.
const KEY_CASES: [KeyCase; 2] = [
    KeyCase {
        check: Check::ControllerKey,
        connection: Check::ControllerConnection,
        rest: "url = \"https://127.0.0.1:9\"\n",
        field: "op_path",
        reference: REFERENCE,
        setup: SETUP,
    },
    KeyCase {
        check: Check::SiteManagerKey,
        connection: Check::SiteManagerConnection,
        rest: "",
        field: "sm_op_path",
        reference: SITE_MANAGER_REFERENCE,
        setup: CLOUD_SETUP,
    },
];

/// Text in a reference field that is not a reference to a field of an item can
/// be a key. So the report gives the field and the form, and not the text.
#[tokio::test]
async fn a_reference_in_a_wrong_form_is_a_problem_that_does_not_show_it() {
    for case in &KEY_CASES {
        for bad in [
            FAKE_CLOUD_KEY.to_string(),
            format!("op://{FAKE_CLOUD_KEY}"),
            format!("op://Private/{FAKE_CLOUD_KEY}"),
            format!("op://Private/ufa/{FAKE_CLOUD_KEY};"),
        ] {
            let person = Person::with_config(
                "bad-reference",
                &format!("{}{} = \"{bad}\"\n", case.rest, case.field),
            );
            let path = person.path();
            let vault = no_1password();

            let entries = person.check(&vault).await;

            let field = format!("`{}`", case.field);
            assert_entry(
                &entries,
                case.check,
                Outcome::Problem,
                &[&field, &path],
                &[&field, "not a 1Password reference"],
                &[REFERENCE_FORM, case.reference, case.setup],
            );
            assert_entry(&entries, case.connection, Outcome::Skipped, &[], &[], &[]);
            assert_eq!(vault.vault_reads(), 0, "a bad reference is never read");
            assert!(
                !format!("{entries:?}").contains(FAKE_CLOUD_KEY),
                "the report must not show the text, got {entries:#?}"
            );
        }
    }
}

#[tokio::test]
async fn a_reference_that_1password_cannot_read_is_a_problem_with_its_cause() {
    for case in &KEY_CASES {
        let person = Person::with_config(
            "unreadable-reference",
            &format!("{}{} = \"{}\"\n", case.rest, case.field, case.reference),
        );
        let path = person.path();

        let entries = person
            .check(&TestVault::new("locked-vault", &[], None))
            .await;

        let field = format!("`{}`", case.field);
        assert_entry(
            &entries,
            case.check,
            Outcome::Problem,
            &[&field, &path],
            &[
                "1Password",
                "the vault of this test cannot be read",
                case.reference,
            ],
            &["Unlock 1Password", case.setup],
        );
        assert_entry(&entries, case.connection, Outcome::Skipped, &[], &[], &[]);
    }
}

#[tokio::test]
async fn a_reference_that_holds_a_blank_key_is_a_problem() {
    for case in &KEY_CASES {
        let person = Person::with_config(
            "blank-reference",
            &format!("{}{} = \"{}\"\n", case.rest, case.field, case.reference),
        );
        let path = person.path();

        let entries = person
            .check(&TestVault::new("blank-vault", &[], Some(" \n")))
            .await;

        let field = format!("`{}`", case.field);
        assert_entry(
            &entries,
            case.check,
            Outcome::Problem,
            &[&field, &path],
            &["blank", case.reference],
            &["Put the key", case.setup],
        );
        assert_entry(&entries, case.connection, Outcome::Skipped, &[], &[], &[]);
    }
}

// --- The parts ---------------------------------------------------------------

/// A person with no configuration at all gets one problem, and the command
/// that repairs it. Each optional part is not a problem of its own.
#[tokio::test]
async fn no_configured_part_is_one_problem_that_names_setup() {
    let person = Person::with_no_configuration("neither");
    let path = person.path();

    let entries = person.check(&no_1password()).await;

    assert_eq!(
        results(&entries),
        [
            (Check::ConfigFile, Outcome::NotConfigured),
            (Check::ControllerUrl, Outcome::NotConfigured),
            (Check::ControllerKey, Outcome::NotConfigured),
            (Check::ControllerConnection, Outcome::NotConfigured),
            (Check::SiteManagerKey, Outcome::NotConfigured),
            (Check::SiteManagerConnection, Outcome::NotConfigured),
            (Check::Configuration, Outcome::Problem),
        ]
    );
    assert_entry(
        &entries,
        Check::ConfigFile,
        Outcome::NotConfigured,
        &[&path],
        &["no config file"],
        &[],
    );
    assert_entry(
        &entries,
        Check::Configuration,
        Outcome::Problem,
        &[],
        &["controller", "Site Manager"],
        &[SETUP],
    );
    assert!(has_a_problem(&entries));
}

/// The report holds each problem, and not only the first one.
#[tokio::test]
async fn each_of_two_problems_is_in_the_report() {
    let person = Person::with_config(
        "two-problems",
        "url = \"192.168.1.1\"\nop_path = \"a\"\nsm_op_path = \"b\"\n",
    );

    let entries = person.check(&no_1password()).await;

    assert_eq!(
        results(&entries),
        [
            (Check::ConfigFile, Outcome::Ok),
            (Check::ControllerUrl, Outcome::Problem),
            (Check::ControllerKey, Outcome::Problem),
            (Check::ControllerConnection, Outcome::Skipped),
            (Check::SiteManagerKey, Outcome::Problem),
            (Check::SiteManagerConnection, Outcome::Skipped),
        ]
    );
    assert_entry(
        &entries,
        Check::ControllerConnection,
        Outcome::Skipped,
        &[],
        &["controller URL", "controller key"],
        &[],
    );
}

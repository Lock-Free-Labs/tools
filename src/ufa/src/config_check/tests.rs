//! The checks of `ufa config check`, with no process, no real 1Password, and no
//! network.
//!
//! Each test gives the check a config file in a directory of its own, a
//! [`TestVault`] in place of 1Password, and a [`TestServer`] in place of each
//! API.

use super::{check_configuration, has_a_problem, Check, Entry, Outcome, Settings};
use crate::site_manager::SiteManagerClient;
use crate::test_server::{json_response, json_response_with_status, TestServer, INTEGRATION_API};
use crate::test_support::{parse_args_for_test, ScopedVar, FAKE_CLOUD_KEY, FAKE_CONTROLLER_KEY};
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

/// The header that carries the key to each API.
const API_KEY_HEADER: &str = "x-api-key";

/// A key that 1Password held before a person made a new one.
const OLD_KEY: &str = "old-key-from-before-the-rotation-5Wd8Rk";

/// The key that 1Password holds now.
const NEW_KEY: &str = "new-key-from-after-the-rotation-2Jm6Xt";

/// Words of the entry of a key that can have limited permissions.
const PERMISSION_HINT: &str = "limited permissions";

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
        self.check_against(vault, None).await.entries
    }

    /// Run the check with `vault` in place of 1Password, and with
    /// `site_manager` in place of the Site Manager API. Without a server, a
    /// request to that API fails the test.
    async fn check_against(&self, vault: &TestVault, site_manager: Option<&TestServer>) -> Checked {
        let mut notes = Vec::new();
        let entries = check_configuration(
            &self.settings,
            vault,
            |key| {
                let server = site_manager.expect("this test sends no Site Manager request");
                Ok(SiteManagerClient::talking_to(server.origin(), key.expose()))
            },
            &mut notes,
        )
        .await
        .expect("a vector takes each note");

        Checked {
            entries,
            notes: String::from_utf8(notes).expect("the notes are text"),
        }
    }
}

/// What one run of the check gave.
struct Checked {
    /// The entries of the report.
    entries: Vec<Entry>,
    /// Everything written beside the report.
    notes: String,
}

/// The answer of a controller that takes the key.
fn application_info() -> String {
    json_response(r#"{"applicationVersion":"9.3.45"}"#)
}

/// The answer of a Site Manager API that takes the key.
fn no_hosts() -> String {
    json_response(r#"{"data":[],"httpStatusCode":200,"traceId":"a7dc15e0eb4527142d78"}"#)
}

/// An answer that refuses the request with `status`.
fn refusal(status: &str) -> String {
    json_response_with_status(status, r#"{"message":"refused"}"#)
}

/// Assert that `server` got one request, for `path`, with `key` in its header.
#[track_caller]
fn assert_one_request(server: &TestServer, path: &str, key: &str) {
    let requests = server.requests();
    let [request] = requests.as_slice() else {
        panic!("the check must send one request, got {requests:?}");
    };
    assert_eq!(request.request_line(), format!("GET {path} HTTP/1.1"));
    assert_eq!(request.header(API_KEY_HEADER), Some(key));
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

/// A complete configuration has no problem, and each API gets one request with
/// its own key.
#[tokio::test]
async fn a_complete_configuration_has_no_problem() {
    let controller = TestServer::replying(&application_info()).await;
    let site_manager = TestServer::replying(&no_hosts()).await;
    let person = Person::with_config(
        "complete",
        &format!(
            "url = \"{}\"\nop_path = \"{REFERENCE}\"\nsm_op_path = \"{SITE_MANAGER_REFERENCE}\"\n",
            controller.origin()
        ),
    );
    let path = person.path();
    let vault = TestVault::new(
        "complete-vault",
        &[
            (REFERENCE, FAKE_CONTROLLER_KEY),
            (SITE_MANAGER_REFERENCE, FAKE_CLOUD_KEY),
        ],
        None,
    );

    let checked = person.check_against(&vault, Some(&site_manager)).await;

    assert_eq!(
        results(&checked.entries),
        [
            (Check::ConfigFile, Outcome::Ok),
            (Check::ControllerUrl, Outcome::Ok),
            (Check::ControllerKey, Outcome::Ok),
            (Check::ControllerConnection, Outcome::Ok),
            (Check::SiteManagerKey, Outcome::Ok),
            (Check::SiteManagerConnection, Outcome::Ok),
        ]
    );
    for (check, source) in [
        (Check::ConfigFile, ""),
        (Check::ControllerUrl, "`url` in "),
        (Check::ControllerKey, "`op_path` in "),
        (Check::ControllerConnection, "`op_path` in "),
        (Check::SiteManagerKey, "`sm_op_path` in "),
        (Check::SiteManagerConnection, "`sm_op_path` in "),
    ] {
        let source = format!("{source}{path}");
        assert_entry(&checked.entries, check, Outcome::Ok, &[&source], &[], &[]);
    }
    assert!(!has_a_problem(&checked.entries));
    assert_eq!(checked.notes, "");
    assert_one_request(
        &controller,
        &format!("{INTEGRATION_API}/info"),
        FAKE_CONTROLLER_KEY,
    );
    assert_one_request(&site_manager, "/v1/hosts", FAKE_CLOUD_KEY);
}

/// The Site Manager is optional.
#[tokio::test]
async fn a_configuration_with_only_the_controller_has_no_problem() {
    let controller = TestServer::replying(&application_info()).await;
    let mut person = Person::with_no_configuration("only-controller");
    person.settings.url = Some(controller.origin().to_string());
    person.settings.api_key = Some(FAKE_CONTROLLER_KEY.into());

    let entries = person.check(&no_1password()).await;

    assert_eq!(
        results(&entries),
        [
            (Check::ConfigFile, Outcome::NotConfigured),
            (Check::ControllerUrl, Outcome::Ok),
            (Check::ControllerKey, Outcome::Ok),
            (Check::ControllerConnection, Outcome::Ok),
            (Check::SiteManagerKey, Outcome::NotConfigured),
            (Check::SiteManagerConnection, Outcome::NotConfigured),
        ]
    );
    assert_entry(
        &entries,
        Check::ControllerKey,
        Outcome::Ok,
        &["--api-key", "UNIFI_API_KEY"],
        &[],
        &[],
    );
    assert_one_request(
        &controller,
        &format!("{INTEGRATION_API}/info"),
        FAKE_CONTROLLER_KEY,
    );
    assert!(!has_a_problem(&entries));
}

/// The controller is optional.
#[tokio::test]
async fn a_configuration_with_only_the_site_manager_has_no_problem() {
    let site_manager = TestServer::replying(&no_hosts()).await;
    let person = Person::with_config(
        "only-site-manager",
        &format!("site_manager_api_key = \"{FAKE_CLOUD_KEY}\"\n"),
    );
    let path = person.path();

    let checked = person
        .check_against(&no_1password(), Some(&site_manager))
        .await;

    assert_eq!(
        results(&checked.entries),
        [
            (Check::ConfigFile, Outcome::Ok),
            (Check::ControllerUrl, Outcome::NotConfigured),
            (Check::ControllerKey, Outcome::NotConfigured),
            (Check::ControllerConnection, Outcome::NotConfigured),
            (Check::SiteManagerKey, Outcome::Ok),
            (Check::SiteManagerConnection, Outcome::Ok),
        ]
    );
    assert_entry(
        &checked.entries,
        Check::SiteManagerKey,
        Outcome::Ok,
        &["`site_manager_api_key`", &path],
        &[],
        &[],
    );
    assert_one_request(&site_manager, "/v1/hosts", FAKE_CLOUD_KEY);
    assert!(!has_a_problem(&checked.entries));
}

/// `UNIFI_SITE_MANAGER_API_KEY` goes through clap and the settings to the
/// request.
#[tokio::test]
async fn the_site_manager_key_of_the_environment_reaches_the_request() {
    let args = {
        let _var = ScopedVar::set("UNIFI_SITE_MANAGER_API_KEY", FAKE_CLOUD_KEY);
        parse_args_for_test(["ufa", "config", "check"]).expect("ufa config check parses")
    };
    let site_manager = TestServer::replying(&no_hosts()).await;
    let mut person = Person::with_no_configuration("environment");
    person.settings = Settings::supplied_by(&args, person.directory.config_file());

    let checked = person
        .check_against(&no_1password(), Some(&site_manager))
        .await;

    assert_entry(
        &checked.entries,
        Check::SiteManagerConnection,
        Outcome::Ok,
        &["--site-manager-api-key", "UNIFI_SITE_MANAGER_API_KEY"],
        &[],
        &[],
    );
    assert_one_request(&site_manager, "/v1/hosts", FAKE_CLOUD_KEY);
}

// --- The two connections -----------------------------------------------------

/// An API that the check sends a request to.
struct Api {
    /// The check of the connection.
    connection: Check,
    /// The flag that supplies the key.
    flag: &'static str,
    /// The words that name the API in a fact.
    name: &'static str,
    /// Where a person makes a new key.
    new_key: &'static str,
    /// The command that shows the full error of a request.
    command: &'static str,
}

/// The controller.
const CONTROLLER: Api = Api {
    connection: Check::ControllerConnection,
    flag: "--api-key",
    name: "controller",
    new_key: "Settings -> Control Plane -> Integrations",
    command: "`ufa info`",
};

/// The Site Manager API.
const SITE_MANAGER: Api = Api {
    connection: Check::SiteManagerConnection,
    flag: "--site-manager-api-key",
    name: "Site Manager API",
    new_key: "unifi.ui.com",
    command: "`ufa cloud hosts`",
};

/// The entries of a check that sends one request of each API to `server`.
async fn check_both_against(label: &str, server: &TestServer) -> Vec<Entry> {
    let mut person = Person::with_no_configuration(label);
    person.settings.url = Some(server.origin().to_string());
    person.settings.api_key = Some(FAKE_CONTROLLER_KEY.into());
    person.settings.site_manager_api_key = Some(FAKE_CLOUD_KEY.into());

    person
        .check_against(&no_1password(), Some(server))
        .await
        .entries
}

/// A 401 refuses the key, and a new key is the repair.
#[tokio::test]
async fn a_401_is_a_problem_that_asks_for_a_new_key() {
    let server = TestServer::replying(&refusal("401 Unauthorized")).await;

    let entries = check_both_against("unauthorized", &server).await;

    for api in [CONTROLLER, SITE_MANAGER] {
        assert_entry(
            &entries,
            api.connection,
            Outcome::Problem,
            &[api.flag],
            &[api.name, "refused the key", "401 Unauthorized"],
            &["new key", api.new_key, api.flag],
        );
        let entry = entry(&entries, api.connection);
        assert!(
            !format!("{entry:?}").contains(PERMISSION_HINT),
            "a 401 is no answer to a key with limited permissions, got {entry:#?}"
        );
    }
}

/// A key with limited permissions also gets a 403.
#[tokio::test]
async fn a_403_is_a_problem_that_names_the_permissions_of_the_key() {
    let server = TestServer::replying(&refusal("403 Forbidden")).await;

    let entries = check_both_against("forbidden", &server).await;

    for api in [CONTROLLER, SITE_MANAGER] {
        assert_entry(
            &entries,
            api.connection,
            Outcome::Problem,
            &[api.flag],
            &[api.name, "403 Forbidden", PERMISSION_HINT],
            &["permissions", "new key", api.new_key, api.flag],
        );
    }
}

/// A server that is not the API answers with a different status, or with a
/// document that is not the document of the API.
#[tokio::test]
async fn an_answer_that_is_not_from_the_api_is_a_problem() {
    for (answer, status) in [
        (refusal("404 Not Found"), "404 Not Found"),
        (refusal("500 Internal Server Error"), "500"),
        (json_response("\"a web page\""), "200 OK"),
    ] {
        let server = TestServer::replying(&answer).await;

        let entries = check_both_against("other-answer", &server).await;

        for api in [CONTROLLER, SITE_MANAGER] {
            assert_entry(
                &entries,
                api.connection,
                Outcome::Problem,
                &[api.flag],
                &[api.name, status],
                &[api.command],
            );
        }
        assert_entry(
            &entries,
            Check::ControllerConnection,
            Outcome::Problem,
            &[],
            &[],
            &["--url"],
        );
    }
}

#[tokio::test]
async fn a_server_that_does_not_answer_is_a_problem() {
    let server = TestServer::hanging_up().await;

    let entries = check_both_against("no-answer", &server).await;

    for api in [CONTROLLER, SITE_MANAGER] {
        assert_entry(
            &entries,
            api.connection,
            Outcome::Problem,
            &[api.flag],
            &[api.name, "no answer"],
            &[api.command],
        );
    }
    assert_entry(
        &entries,
        Check::ControllerConnection,
        Outcome::Problem,
        &[],
        &[],
        &["--url"],
    );
}

/// A controller with a self-signed certificate is the usual case, and the
/// repair is a setting and not the URL.
#[tokio::test]
async fn a_tls_failure_is_a_problem_that_names_the_insecure_setting() {
    let (port, host) = crate::test_server::plain_http_host().await;
    let mut person = Person::with_no_configuration("tls");
    let path = person.path();
    person.settings.url = Some(format!("https://127.0.0.1:{port}"));
    person.settings.api_key = Some(FAKE_CONTROLLER_KEY.into());

    let entries = person.check(&no_1password()).await;
    host.abort();

    assert_entry(
        &entries,
        Check::ControllerConnection,
        Outcome::Problem,
        &["--url"],
        &["TLS"],
        &["self-signed", "`insecure = true`", &path, "http://"],
    );
}

/// ufa cannot put a key with a line break into a header, so it sends no
/// request. The entry must not say that the API gave no answer.
#[tokio::test]
async fn a_key_that_no_header_can_hold_is_a_problem_of_the_key() {
    let mut person = Person::with_no_configuration("line-break");
    person.settings.url = Some("https://127.0.0.1:9".to_string());
    person.settings.api_key = Some("a-key\nwith-a-line-break".into());

    let entries = person.check(&no_1password()).await;

    assert_entry(
        &entries,
        Check::ControllerConnection,
        Outcome::Problem,
        &["--api-key"],
        &["could not send"],
        &["line break", "`ufa info`"],
    );
}

/// A person who makes a new key puts it into 1Password, and op-cache still
/// holds the old one. Each command reads the key again after the refusal, so
/// the check does too, and the setup works.
#[tokio::test]
async fn a_key_that_changed_in_1password_passes_after_a_401() {
    let refused = refusal("401 Unauthorized");
    let controller = TestServer::taking_only(NEW_KEY, &application_info(), &refused).await;
    let site_manager = TestServer::taking_only(NEW_KEY, &no_hosts(), &refused).await;
    let person = Person::with_config(
        "rotated",
        &format!(
            "url = \"{}\"\nop_path = \"{REFERENCE}\"\nsm_op_path = \"{SITE_MANAGER_REFERENCE}\"\n",
            controller.origin()
        ),
    );
    let vault = TestVault::new(
        "rotated-vault",
        &[(REFERENCE, OLD_KEY), (SITE_MANAGER_REFERENCE, OLD_KEY)],
        Some(NEW_KEY),
    );

    let checked = person.check_against(&vault, Some(&site_manager)).await;

    assert!(
        !has_a_problem(&checked.entries),
        "got {:#?}",
        checked.entries
    );
    for (server, check) in [
        (&controller, Check::ControllerConnection),
        (&site_manager, Check::SiteManagerConnection),
    ] {
        assert_eq!(entry(&checked.entries, check).result, Outcome::Ok);
        let requests = server.requests();
        let sent: Vec<Option<&str>> = requests
            .iter()
            .map(|request| request.header(API_KEY_HEADER))
            .collect();
        assert_eq!(sent, [Some(OLD_KEY), Some(NEW_KEY)], "for {check:?}");
    }
    assert_eq!(
        checked.notes.matches("changed since ufa cached it").count(),
        2,
        "each new key gives one note, got {:?}",
        checked.notes
    );
}

/// The first read of a key comes from op-cache. A check that asks 1Password
/// each time breaks a setup that works while 1Password is locked.
#[tokio::test]
async fn a_cached_key_that_works_does_not_touch_1password() {
    let controller = TestServer::replying(&application_info()).await;
    let person = Person::with_config(
        "cached",
        &format!(
            "url = \"{}\"\nop_path = \"{REFERENCE}\"\n",
            controller.origin()
        ),
    );
    let vault = TestVault::new("cached-vault", &[(REFERENCE, FAKE_CONTROLLER_KEY)], None);

    let entries = person.check(&vault).await;

    assert!(!has_a_problem(&entries), "got {entries:#?}");
    assert_eq!((vault.vault_reads(), vault.forgets()), (0, 0));
}

/// The config file can hold `insecure`. When nobody knows what the file holds,
/// a request with the default can fail for a reason that is not true for the
/// person. A flag or a variable for each setting makes the file unnecessary.
#[tokio::test]
async fn a_broken_file_skips_the_connection_only_when_it_can_hold_a_setting() {
    let controller = TestServer::replying(&application_info()).await;
    let site_manager = TestServer::replying(&no_hosts()).await;
    let mut person = Person::with_config("broken-file", "insecure = tru\n");
    person.settings.url = Some(controller.origin().to_string());
    person.settings.api_key = Some(FAKE_CONTROLLER_KEY.into());
    person.settings.site_manager_api_key = Some(FAKE_CLOUD_KEY.into());

    let checked = person
        .check_against(&no_1password(), Some(&site_manager))
        .await;
    assert_entry(
        &checked.entries,
        Check::ControllerConnection,
        Outcome::Skipped,
        &[],
        &["config file"],
        &[],
    );
    assert_entry(
        &checked.entries,
        Check::SiteManagerConnection,
        Outcome::Ok,
        &[],
        &[],
        &[],
    );
    assert_eq!(controller.requests().len(), 0);

    person.settings.insecure = Some(false);
    let checked = person
        .check_against(&no_1password(), Some(&site_manager))
        .await;
    assert_entry(
        &checked.entries,
        Check::ControllerConnection,
        Outcome::Ok,
        &[],
        &[],
        &[],
    );
}

/// The check sends the key over the connection that a command uses, so it
/// gives the same warning about that connection.
#[tokio::test]
async fn a_connection_that_nobody_verifies_gives_the_warning_of_each_command() {
    let controller = TestServer::replying(&application_info()).await;
    let person = Person::with_config(
        "insecure",
        &format!(
            "url = \"{}\"\napi_key = \"{FAKE_CONTROLLER_KEY}\"\ninsecure = true\n",
            controller.origin()
        ),
    );

    let checked = person.check_against(&no_1password(), None).await;

    assert!(
        checked
            .notes
            .contains("TLS certificate verification is off"),
        "got {:?}",
        checked.notes
    );
    assert!(!has_a_problem(&checked.entries));
}

//! `ufa config check`: what is wrong with the configuration that a command
//! uses now.
//!
//! [`check_configuration`] does the checks and gives one [`Entry`] for each of
//! them. [`report`] renders the entries. The two are separate, so a test
//! covers each check with no process and with no capture of a stream.
//!
//! # No entry holds a key
//!
//! A person pastes the report into a bug report. A key can be in more places
//! than the fields for a key: a person can paste it into `op_path` or into the
//! URL, a URL can hold a password, and a server can repeat the key that it
//! got. So an entry never takes text from the URL, from a reference that ufa
//! refused, from the value of a field, or from the answer of a server. The
//! text of an entry names the setting, and `ufa info` and `ufa cloud hosts`
//! show the full error of a request.

use crate::config::{self, Config, ConnectionTest, KeyStore, ResolvedKey};
use crate::http::{failed_answer, reason_for_no_answer, FailedAnswer, NoAnswer};
use crate::output::{render_output, OutputFormat, Report};
use crate::secret::Secret;
use crate::site_manager::{is_cloud_console_url, SiteManagerClient};
use crate::{Args, Commands, ConfigCommand, Credential, FoundCredential, FoundUrl};
use anyhow::Result;
use reqwest::StatusCode;
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use url::Url;

#[cfg(test)]
mod tests;

/// The command that writes a complete configuration.
const SETUP: &str = "ufa config setup";

/// The field of the config file that holds the URL of the controller.
const URL_FIELD: &str = "url";

/// A URL that names a controller, for a next step.
const URL_EXAMPLE: &str = "https://192.168.1.1";

/// The flag and the environment variable that supply one setting.
///
/// clap gives one value for the two, so a report names both of them.
struct Supply {
    /// The flag.
    flag: &'static str,
    /// The environment variable.
    variable: &'static str,
}

/// What supplies the URL of the controller.
const URL_SUPPLY: Supply = Supply {
    flag: "--url",
    variable: "UNIFI_URL",
};

/// What supplies the `insecure` setting of the controller.
const INSECURE_SUPPLY: Supply = Supply {
    flag: "--insecure",
    variable: "UNIFI_INSECURE",
};

/// One of the two keys, with the names that a report uses for it.
struct KeySetting {
    /// The credential, which holds the order of its sources.
    credential: Credential,
    /// The check of this key.
    check: Check,
    /// What supplies this key.
    supply: Supply,
    /// The field of the config file that holds the 1Password reference.
    reference_field: &'static str,
    /// The field of the config file that holds the key itself.
    key_field: &'static str,
    /// A correct 1Password reference for this key.
    reference_example: &'static str,
    /// The command that asks for this key.
    setup: &'static str,
}

/// The key of the controller.
const CONTROLLER_KEY: KeySetting = KeySetting {
    credential: Credential::Controller,
    check: Check::ControllerKey,
    supply: Supply {
        flag: "--api-key",
        variable: "UNIFI_API_KEY",
    },
    reference_field: "op_path",
    key_field: "api_key",
    reference_example: "op://Private/ufa/key - 192.168.1.1 port 443",
    setup: SETUP,
};

/// The Site Manager key.
const SITE_MANAGER_KEY: KeySetting = KeySetting {
    credential: Credential::SiteManager,
    check: Check::SiteManagerKey,
    supply: Supply {
        flag: "--site-manager-api-key",
        variable: "UNIFI_SITE_MANAGER_API_KEY",
    },
    reference_field: "sm_op_path",
    key_field: "site_manager_api_key",
    reference_example: config::SITE_MANAGER_REFERENCE_EXAMPLE,
    setup: "ufa config cloud",
};

/// An API that a check sends a key to, with the words that a report uses for
/// it.
struct Api {
    /// The check of the connection.
    check: Check,
    /// The API, as a fact names it at the start of a sentence.
    name: &'static str,
    /// Where a person makes a key for the API.
    new_key: &'static str,
    /// The command that sends a request and shows the whole error of it.
    command: &'static str,
}

/// The API of the controller.
const CONTROLLER_API: Api = Api {
    check: Check::ControllerConnection,
    name: "The controller",
    new_key: "in Settings -> Control Plane -> Integrations of the controller",
    command: "ufa info",
};

/// The Site Manager API.
const SITE_MANAGER_API: Api = Api {
    check: Check::SiteManagerConnection,
    name: "The Site Manager API",
    new_key: "in the API section of unifi.ui.com",
    command: "ufa cloud hosts",
};

/// What a check needs of the command line, of the environment, and of the
/// configuration directory.
///
/// The type has no `Debug`, because the URL can hold a password.
pub struct Settings {
    /// Where the config file is, or goes when setup writes it.
    pub config_path: PathBuf,
    /// The URL of the controller, from the flag or the environment.
    pub url: Option<String>,
    /// The key of the controller, from the flag or the environment.
    pub api_key: Option<Secret>,
    /// Whether to skip the check of the TLS certificate, from the flag or the
    /// environment.
    pub insecure: Option<bool>,
    /// The Site Manager key, from the flag or the environment.
    pub site_manager_api_key: Option<Secret>,
}

impl Settings {
    /// The settings that a command line and the environment supplied.
    ///
    /// # Arguments
    ///
    /// * `args` - The parsed arguments. clap put the `UNIFI_*` variables into
    ///   them.
    /// * `config_path` - The path of the config file.
    ///
    /// # Returns
    ///
    /// The settings.
    pub fn supplied_by(args: &Args, config_path: PathBuf) -> Self {
        let site_manager_api_key = match &args.command {
            Commands::Config {
                command:
                    ConfigCommand::Check {
                        site_manager_api_key,
                    },
            } => site_manager_api_key.clone(),
            _ => None,
        };

        Self {
            config_path,
            url: args.url.clone(),
            api_key: args.api_key.clone(),
            insecure: args.insecure,
            site_manager_api_key,
        }
    }
}

/// One check of the configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Check {
    /// The config file can be read and parsed, and ufa knows each key in it.
    ConfigFile,
    /// The URL of the controller is one that ufa can use.
    ControllerUrl,
    /// ufa can get the key of the controller.
    ControllerKey,
    /// The controller answers a request that carries the key.
    ControllerConnection,
    /// ufa can get the Site Manager key.
    SiteManagerKey,
    /// The Site Manager API answers a request that carries the key.
    SiteManagerConnection,
    /// The configuration names a controller or the Site Manager.
    Configuration,
}

impl Check {
    /// The name of the check, as a person reads it.
    fn name(self) -> &'static str {
        match self {
            Self::ConfigFile => "config file",
            Self::ControllerUrl => "controller URL",
            Self::ControllerKey => "controller key",
            Self::ControllerConnection => "controller connection",
            Self::SiteManagerKey => "Site Manager key",
            Self::SiteManagerConnection => "Site Manager connection",
            Self::Configuration => "configuration",
        }
    }
}

/// What a check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// Nothing is wrong.
    Ok,
    /// Each command works, but a person probably made a mistake.
    Warning,
    /// A command that needs this setting fails.
    Problem,
    /// ufa did not do the check, because a check before it found a problem.
    Skipped,
    /// The part is optional, and no source names it.
    NotConfigured,
}

impl Outcome {
    /// The word for the result, as a person reads it.
    fn word(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Problem => "problem",
            Self::Skipped => "skipped",
            Self::NotConfigured => "not configured",
        }
    }
}

/// What one check gave, as the report shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// The check.
    pub check: Check,
    /// What it found.
    pub result: Outcome,
    /// Where the setting came from.
    pub source: Option<String>,
    /// What is wrong, or why ufa did not do the check.
    pub fact: Option<String>,
    /// The command to run, or the change to make.
    pub next_step: Option<String>,
}

impl Entry {
    /// A check that found nothing wrong with the setting of `source`.
    fn ok(check: Check, source: String) -> Self {
        Self {
            check,
            result: Outcome::Ok,
            source: Some(source),
            fact: None,
            next_step: None,
        }
    }

    /// A check that found a problem. A problem always has a next step.
    fn problem(
        check: Check,
        source: Option<String>,
        fact: impl Into<String>,
        next_step: impl Into<String>,
    ) -> Self {
        Self {
            check,
            result: Outcome::Problem,
            source,
            fact: Some(fact.into()),
            next_step: Some(next_step.into()),
        }
    }

    /// A check that ufa did not do, because of a problem of each check in
    /// `causes`.
    fn skipped(check: Check, causes: &[Check]) -> Self {
        let causes: Vec<&str> = causes.iter().map(|cause| cause.name()).collect();
        Self {
            check,
            result: Outcome::Skipped,
            source: None,
            fact: Some(format!(
                "ufa did not do this check, because it needs a value from a check that found a \
                 problem: {}.",
                causes.join(", ")
            )),
            next_step: None,
        }
    }

    /// A check of a setting that no source names, and that nothing needs.
    fn not_configured(check: Check) -> Self {
        Self {
            check,
            result: Outcome::NotConfigured,
            source: None,
            fact: None,
            next_step: None,
        }
    }
}

/// What a check gives to the checks after it.
enum Value<T> {
    /// The value of the setting, and the source that a report names.
    Usable {
        /// The value.
        value: T,
        /// Where the value came from.
        source: String,
    },
    /// ufa has no value, because this check found a problem.
    Refused(Check),
    /// No source names the setting, and nothing needs it.
    NotConfigured,
}

impl<T> Value<T> {
    /// The check that found the problem, when there is no value because of
    /// one.
    fn cause(&self) -> Option<Check> {
        match self {
            Self::Refused(cause) => Some(*cause),
            Self::Usable { .. } | Self::NotConfigured => None,
        }
    }
}

/// What the check of the config file gives to the checks after it.
enum ConfigFile {
    /// The configuration, or `None` when there is no config file.
    Usable(Option<Config>),
    /// Nobody knows what the config file holds.
    Refused,
}

impl ConfigFile {
    /// The configuration, when ufa could read one.
    fn config(&self) -> Option<&Config> {
        match self {
            Self::Usable(config) => config.as_ref(),
            Self::Refused => None,
        }
    }
}

/// Do each check of the configuration that a command uses now.
///
/// The check reads each key as a command does. A key that changed in
/// 1Password after op-cache kept a copy of it thus passes, with the note that
/// a command gives.
///
///
/// # Arguments
///
/// * `settings` - What the command line and the environment supplied, and the
///   path of the config file.
/// * `keys` - The store that reads a 1Password reference.
/// * `site_manager` - Makes the client that sends a key to the Site Manager
///   API. A test gives a client of a local server.
/// * `notes` - Where the notes beside the report go.
///
/// # Returns
///
/// One entry for each check, in the order that the report shows them.
///
/// # Errors
///
/// Returns an error if a note cannot be written.
pub async fn check_configuration(
    settings: &Settings,
    keys: &impl KeyStore,
    site_manager: impl Fn(&Secret) -> Result<SiteManagerClient>,
    notes: &mut impl Write,
) -> Result<Vec<Entry>> {
    let path = settings.config_path.as_path();
    let (file_entry, file) = check_config_file(path);

    let url = crate::find_url(settings.url.clone(), file.config());
    let key = CONTROLLER_KEY
        .credential
        .find(settings.api_key.clone(), file.config());
    let site_manager_key = SITE_MANAGER_KEY
        .credential
        .find(settings.site_manager_api_key.clone(), file.config());

    let nothing_is_configured = matches!(file, ConfigFile::Usable(_))
        && url.is_none()
        && key.is_none()
        && site_manager_key.is_none();
    let missing_url = key.is_some().then(|| {
        Entry::problem(
            Check::ControllerUrl,
            None,
            "The configuration has a key for the controller, but no URL.",
            format!(
                "Run `{SETUP}`, or set {}.",
                field_of_config(URL_FIELD, path)
            ),
        )
    });
    let missing_key = url.is_some().then(|| {
        Entry::problem(
            Check::ControllerKey,
            None,
            "The configuration has a URL for the controller, but no key.",
            format!(
                "Run `{}`, or set {}.",
                CONTROLLER_KEY.setup,
                field_of_config(CONTROLLER_KEY.reference_field, path)
            ),
        )
    });

    let (url_entry, url) = match url {
        Some(FoundUrl::Supplied(url)) => check_url(supplied_by(&URL_SUPPLY), &url),
        Some(FoundUrl::Configured(url)) => check_url(field_of_config(URL_FIELD, path), url),
        None => without_a_source(Check::ControllerUrl, &file, missing_url),
    };
    let (key_entry, key) = match key {
        Some(found) => check_key(&CONTROLLER_KEY, found, path, keys),
        None => without_a_source(Check::ControllerKey, &file, missing_key),
    };
    let (site_manager_key_entry, site_manager_key) = match site_manager_key {
        Some(found) => check_key(&SITE_MANAGER_KEY, found, path, keys),
        None => without_a_source(Check::SiteManagerKey, &file, None),
    };

    let controller_connection = match (url, key) {
        // The file can hold `insecure`, and nobody knows what it holds. A
        // request with the default can then fail for a reason that is not true
        // for this person.
        (Value::Usable { .. }, Value::Usable { .. })
            if matches!(file, ConfigFile::Refused) && settings.insecure.is_none() =>
        {
            Entry::skipped(Check::ControllerConnection, &[Check::ConfigFile])
        }
        (
            Value::Usable {
                value: url,
                source: url_source,
            },
            Value::Usable {
                value: key,
                source: key_source,
            },
        ) => {
            let insecure = crate::resolve_insecure(settings.insecure, file.config(), notes)?;
            let place = place_of_the_key(&key, &key_source);
            let url = url.as_str();
            let result = crate::run_with_the_current_key(
                CONTROLLER_KEY.credential,
                key,
                keys,
                notes,
                |key| async move {
                    match config::run_connection_test(url, &key, insecure).await {
                        ConnectionTest::Passed { .. } => Ok(()),
                        ConnectionTest::Failed(error) => Err(error),
                    }
                },
            )
            .await;
            check_connection(
                &CONTROLLER_API,
                format!("{url_source}, and {key_source}"),
                &place,
                &format!("Make sure that {url_source} gives the URL of a UniFi controller."),
                &controller_tls_step(settings.insecure, insecure, path),
                result,
            )
        }
        (url, key) => without_a_value(Check::ControllerConnection, [url.cause(), key.cause()]),
    };
    let site_manager_connection = match site_manager_key {
        Value::Usable { value: key, source } => {
            let place = place_of_the_key(&key, &source);
            let result = crate::run_with_the_current_key(
                SITE_MANAGER_KEY.credential,
                key,
                keys,
                notes,
                |key| {
                    let client = site_manager(&key);
                    async move { client?.get_hosts().await.map(drop) }
                },
            )
            .await;
            check_connection(
                &SITE_MANAGER_API,
                source,
                &place,
                "Make sure that this machine can open https://api.ui.com.",
                "Make sure that no proxy changes the TLS connections of this machine.",
                result,
            )
        }
        key => without_a_value(Check::SiteManagerConnection, [key.cause(), None]),
    };

    let mut entries = vec![
        file_entry,
        url_entry,
        key_entry,
        controller_connection,
        site_manager_key_entry,
        site_manager_connection,
    ];
    if nothing_is_configured {
        entries.push(Entry::problem(
            Check::Configuration,
            None,
            "The configuration names no controller and no Site Manager key, thus each command \
             that sends a request fails.",
            format!("Run `{SETUP}`."),
        ));
    }

    Ok(entries)
}

/// The source of a setting that the flag or the environment gives.
fn supplied_by(supply: &Supply) -> String {
    format!(
        "the flag {} or the environment variable {}",
        supply.flag, supply.variable
    )
}

/// The source of a setting that a field of the config file gives.
fn field_of_config(field: &str, path: &Path) -> String {
    format!("`{field}` in {}", path.display())
}

/// Names of keys of the config file, each in a code span.
///
/// The name of a key is text that a person wrote, so a control character in it
/// shows as an escape and not as itself.
fn code_spans(keys: &[String]) -> String {
    let spans: Vec<String> = keys
        .iter()
        .map(|key| format!("`{}`", key.escape_debug()))
        .collect();
    spans.join(", ")
}

/// Do the check of the config file.
///
/// # Arguments
///
/// * `path` - The path of the config file.
///
/// # Returns
///
/// The entry, and what the config file holds.
fn check_config_file(path: &Path) -> (Entry, ConfigFile) {
    let check = Check::ConfigFile;
    let source = path.display().to_string();
    let refused = |error: &anyhow::Error, next_step: String| {
        let entry = Entry::problem(
            check,
            Some(path.display().to_string()),
            format!("{error:#}"),
            next_step,
        );
        (entry, ConfigFile::Refused)
    };

    let text = match Config::read_text(path) {
        Ok(Some(text)) => text,
        Ok(None) => {
            let entry = Entry {
                source: Some(source),
                fact: Some("There is no config file at this path.".to_string()),
                ..Entry::not_configured(check)
            };
            return (entry, ConfigFile::Usable(None));
        }
        Err(error) => {
            return refused(
                &error,
                "Make sure that the path is a text file, and that you have permission to read \
                 it and to open each directory above it."
                    .to_string(),
            )
        }
    };

    let parsed = Config::parse(path, &text).and_then(|config| {
        let unknown = Config::unknown_keys(&text)?;
        Ok((config, unknown, Config::field_names()?))
    });
    let (config, unknown, known) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            return refused(
                &error,
                format!(
                    "Correct the text at that position. As an alternative, move the file to a \
                     different place, and run `{SETUP}`."
                ),
            )
        }
    };

    let entry = if unknown.is_empty() {
        Entry::ok(check, source)
    } else {
        Entry {
            check,
            result: Outcome::Warning,
            source: Some(source),
            fact: Some(format!(
                "ufa does not know these keys, and it ignores them: {}. The keys that ufa knows \
                 are {}.",
                code_spans(&unknown),
                code_spans(&known)
            )),
            next_step: Some("Correct the name of each key, or remove the key.".to_string()),
        }
    };
    (entry, ConfigFile::Usable(Some(config)))
}

/// The entry of a setting that no source names.
///
/// # Arguments
///
/// * `check` - The check of the setting.
/// * `file` - The config file. When nobody knows what it holds, it can name
///   the setting, so the check is skipped.
/// * `problem` - The problem, when a different setting needs this one.
///
/// # Returns
///
/// The entry, and the absent value.
fn without_a_source<T>(
    check: Check,
    file: &ConfigFile,
    problem: Option<Entry>,
) -> (Entry, Value<T>) {
    match (file, problem) {
        (ConfigFile::Refused, _) => (
            Entry::skipped(check, &[Check::ConfigFile]),
            Value::Refused(Check::ConfigFile),
        ),
        (ConfigFile::Usable(_), Some(problem)) => (problem, Value::Refused(check)),
        (ConfigFile::Usable(_), None) => (Entry::not_configured(check), Value::NotConfigured),
    }
}

/// The entry of a connection that ufa has no URL or no key for.
///
/// # Arguments
///
/// * `check` - The check of the connection.
/// * `causes` - The check that found the problem of each absent value.
///
/// # Returns
///
/// A skipped check that names each cause one time. Without a cause, the part
/// is not configured.
fn without_a_value(check: Check, causes: [Option<Check>; 2]) -> Entry {
    let mut causes: Vec<Check> = causes.into_iter().flatten().collect();
    causes.dedup();
    if causes.is_empty() {
        Entry::not_configured(check)
    } else {
        Entry::skipped(check, &causes)
    }
}

/// Do the check of the URL of the controller.
///
/// The entry never shows the URL, because it can hold a password, and a person
/// can paste a key into its place.
///
/// # Arguments
///
/// * `source` - Where the URL came from.
/// * `url` - The URL.
///
/// # Returns
///
/// The entry, and the URL when ufa can use it.
fn check_url(source: String, url: &str) -> (Entry, Value<String>) {
    let check = Check::ControllerUrl;
    let usable = Url::parse(url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host());

    let problem = match usable {
        None => Entry::problem(
            check,
            Some(source.clone()),
            "This is not an http or https URL with a host. The report does not show the text, \
             because it can hold a key or a password.",
            format!("Change {source} to the URL of the controller, for example {URL_EXAMPLE}."),
        ),
        // The client compares the text that it got, and the parsed URL has the
        // scheme and the host in lower case. The two together also find a
        // cloud console that the client would send a request to.
        Some(parsed) if is_cloud_console_url(url) || is_cloud_console_url(parsed.as_str()) => {
            Entry::problem(
                check,
                Some(source.clone()),
                "This is the URL of a cloud console, and ufa cannot send the request of a \
                 controller command to it.",
                format!(
                    "Change {source} to the local URL of the controller, for example \
                     {URL_EXAMPLE}. To see your cloud consoles, run `ufa cloud hosts`."
                ),
            )
        }
        Some(_) => {
            return (
                Entry::ok(check, source.clone()),
                Value::Usable {
                    value: url.to_string(),
                    source,
                },
            )
        }
    };
    (problem, Value::Refused(check))
}

/// Do the check of a key, which can read it from 1Password.
///
/// # Arguments
///
/// * `setting` - The key, with the names that the report uses for it.
/// * `found` - The source that names the key.
/// * `path` - The path of the config file.
/// * `keys` - The store that reads a 1Password reference.
///
/// # Returns
///
/// The entry, and the key when ufa could get it.
fn check_key(
    setting: &KeySetting,
    found: FoundCredential<'_>,
    path: &Path,
    keys: &impl KeyStore,
) -> (Entry, Value<ResolvedKey>) {
    let check = setting.check;
    let usable = |key: ResolvedKey, source: String| {
        let entry = Entry::ok(check, source.clone());
        (entry, Value::Usable { value: key, source })
    };
    let config = match found {
        FoundCredential::Supplied(key) => {
            return usable(
                ResolvedKey::without_reference(key),
                supplied_by(&setting.supply),
            )
        }
        FoundCredential::Configured(config) => config,
    };

    let reference = setting.credential.reference(config);
    let field = match reference {
        Some(_) => setting.reference_field,
        None => setting.key_field,
    };
    let source = field_of_config(field, path);
    let setup = setting.setup;
    let different_key = format!("To use a different key, change {source}, or run `{setup}`.");
    let (fact, next_step) = if reference.is_some_and(|text| config::field_reference(text).is_none())
    {
        (
            format!(
                "The text in `{field}` is not a 1Password reference to a field. The report does \
                 not show the text, because it can be a key."
            ),
            format!(
                "Correct the reference, or run `{setup}`. {}",
                config::reference_form(setting.reference_example)
            ),
        )
    } else {
        match setting.credential.resolve(config, keys) {
            Ok(key) => return usable(key, source),
            Err(error) if config::holds_no_key(&error) => (
                format!(
                    "The 1Password field {} is blank.",
                    reference.unwrap_or_default()
                ),
                format!("Put the key into that field. {different_key}"),
            ),
            // op-cache reads a blank field as a field that it cannot read, so
            // the next step names that cause too.
            Err(error) => (
                format!("ufa could not read the key from 1Password: {error:#}"),
                format!(
                    "Unlock 1Password, and make sure that the field exists and that it holds \
                     the key. {different_key}"
                ),
            ),
        }
    };
    (
        Entry::problem(check, Some(source), fact, next_step),
        Value::Refused(check),
    )
}

/// Where a person puts a new key.
///
/// # Arguments
///
/// * `key` - The key that ufa uses now.
/// * `source` - The source of that key, as the report names it.
///
/// # Returns
///
/// The source itself, or the field of 1Password when the source holds a
/// reference.
fn place_of_the_key(key: &ResolvedKey, source: &str) -> String {
    match key.reference() {
        Some(_) => format!("the 1Password field that {source} names"),
        None => source.to_string(),
    }
}

/// The step for a TLS connection to the controller that failed.
///
/// The step follows the value of `insecure` that ufa uses. The flag and the
/// variable win over the config file, so a change of the file then has no
/// effect. With `true`, ufa does no check of the certificate, so the
/// certificate is not the cause.
///
/// # Arguments
///
/// * `supplied` - What the flag or the environment variable gives.
/// * `insecure` - The value that ufa uses.
/// * `path` - The path of the config file.
///
/// # Returns
///
/// The step.
fn controller_tls_step(supplied: Option<bool>, insecure: bool, path: &Path) -> String {
    let no_tls = "If the controller does not use TLS, start the URL with http://.";
    if insecure {
        return no_tls.to_string();
    }

    let change = match supplied {
        Some(_) => format!("change {} to `true`", supplied_by(&INSECURE_SUPPLY)),
        None => format!(
            "set `insecure = true` in {}, or give `--insecure true`",
            path.display()
        ),
    };
    format!("If the certificate is self-signed and you trust the network, {change}. {no_tls}")
}

/// The entry of a connection, from the result of its request.
///
/// The entry gives the status of an answer, and never its text, because a
/// server can repeat the key that it got. It also gives no text of the error,
/// because the error of a request holds the URL. The next step names the
/// command that shows the whole error.
///
/// # Arguments
///
/// * `api` - The API that got the request.
/// * `source` - Where the settings of the request came from.
/// * `place` - Where a person puts a new key.
/// * `address` - The step that makes sure that the request goes to the API.
/// * `tls_step` - The step for a TLS connection that failed.
/// * `result` - The result of the request.
///
/// # Returns
///
/// The entry.
fn check_connection(
    api: &Api,
    source: String,
    place: &str,
    address: &str,
    tls_step: &str,
    result: Result<()>,
) -> Entry {
    let error = match result {
        Ok(()) => return Entry::ok(api.check, source),
        Err(error) => error,
    };

    let Api {
        name,
        new_key,
        command,
        ..
    } = api;
    let whole_error = format!("To see the whole error, run `{command}` with the same flags.");
    let (fact, next_step) = match (failed_answer(&error), reason_for_no_answer(&error)) {
        (FailedAnswer::Refused(status), _) if status == StatusCode::FORBIDDEN => (
            format!(
                "{name} refused the request (HTTP {status}). A key with limited permissions can \
                 cause this answer."
            ),
            format!(
                "Give the key more permissions. As an alternative, make a new key {new_key}, and \
                 put it into {place}."
            ),
        ),
        (FailedAnswer::Refused(status), _) if status == StatusCode::UNAUTHORIZED => (
            format!("{name} refused the key (HTTP {status})."),
            format!("Make a new key {new_key}, and put it into {place}."),
        ),
        (FailedAnswer::Refused(status), _) => (
            format!("{name} answered with an error (HTTP {status})."),
            format!("{address} {whole_error}"),
        ),
        (FailedAnswer::Unreadable(status), _) => (
            format!(
                "{name} answered (HTTP {status}), but ufa could not use the document of the \
                 answer."
            ),
            format!("{address} {whole_error}"),
        ),
        (FailedAnswer::Missing, Some(NoAnswer::Tls)) => (
            format!("{name} gave no answer, because the TLS connection failed."),
            format!("{tls_step} {whole_error}"),
        ),
        (FailedAnswer::Missing, Some(NoAnswer::Connection)) => (
            format!("{name} gave no answer."),
            format!(
                "{address} Make sure that the network connects this machine to it. {whole_error}"
            ),
        ),
        (FailedAnswer::Missing, None) => (
            "ufa could not send the request, or it could not complete it.".to_string(),
            format!("Make sure that {place} holds only the key, with no line break. {whole_error}"),
        ),
    };
    Entry::problem(api.check, Some(source), fact, next_step)
}

/// Whether one of the entries is a problem.
///
/// # Arguments
///
/// * `entries` - The entries of [`check_configuration`].
///
/// # Returns
///
/// Whether a command that needs one of the checked settings fails. A warning
/// is not a problem.
pub fn has_a_problem(entries: &[Entry]) -> bool {
    entries.iter().any(|entry| entry.result == Outcome::Problem)
}

/// Render the entries.
///
/// The text format is a list and not a table, because a fact and a next step
/// are sentences, and a table of sentences is wider than a terminal.
///
/// # Arguments
///
/// * `entries` - The entries of [`check_configuration`].
/// * `format` - The output format the user asked for.
///
/// # Returns
///
/// The report.
///
/// # Errors
///
/// Returns an error if the entries cannot be serialized as JSON.
pub fn report(entries: &[Entry], format: OutputFormat) -> Result<Report> {
    let document = match format {
        OutputFormat::Json => render_output(entries, format)?,
        OutputFormat::Table => {
            let entries: Vec<String> = entries.iter().map(text_of).collect();
            entries.join("\n\n")
        }
    };

    Ok(Report::of_document(document))
}

/// The text of one entry: the result and the check, and then one line for each
/// part that the entry has.
fn text_of(entry: &Entry) -> String {
    let mut lines = vec![format!("[{}] {}", entry.result.word(), entry.check.name())];
    lines.extend(
        entry
            .source
            .iter()
            .map(|source| format!("  source: {source}")),
    );
    lines.extend(entry.fact.iter().map(|fact| format!("  {fact}")));
    lines.extend(
        entry
            .next_step
            .iter()
            .map(|next_step| format!("  Next step: {next_step}")),
    );
    lines.join("\n")
}

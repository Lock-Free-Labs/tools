//! The settings of `ha`: what to watch, how far back to look, and how often
//! to refresh.
//!
//! The settings come from two places: the command line and a TOML config
//! file. The command line wins. This module reads the file, merges the two
//! sources, and checks every value. Each error names the key, the value, and
//! the file, so a person can find the mistake at once.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::billing::{EnterpriseSlug, EnterpriseSlugError};
use crate::target::{OwnerName, RepoName, Target, TargetError};

/// The window `ha` uses when nothing sets one: the finished runs of 8 hours.
pub const DEFAULT_WINDOW: Duration = Duration::from_hours(8);

/// The refresh interval `ha` uses when nothing sets one: 60 seconds.
pub const DEFAULT_INTERVAL: Duration = Duration::from_mins(1);

/// The shortest refresh interval that `ha` accepts: 1 second.
///
/// Each refresh sends requests to GitHub. A shorter interval uses the hourly
/// quota that all tools of the account share.
pub const MIN_INTERVAL: Duration = Duration::from_secs(1);

/// The error for a refresh interval below [`MIN_INTERVAL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the interval must be at least `{}`", durations::write(MIN_INTERVAL))]
pub struct IntervalTooShort;

/// Refuses a refresh interval below [`MIN_INTERVAL`].
///
/// # Errors
///
/// Returns [`IntervalTooShort`] when `interval` is shorter than
/// [`MIN_INTERVAL`].
pub fn at_least_the_minimum(interval: Duration) -> Result<Duration, IntervalTooShort> {
    if interval < MIN_INTERVAL {
        return Err(IntervalTooShort);
    }
    Ok(interval)
}

/// The reasons why `ha` cannot build its settings. Each message names the
/// input that caused the error.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// The config file is not valid TOML, or it holds a key that `ha` does not
    /// know, or a value of the wrong type.
    #[error("{path}: {source}")]
    Toml {
        /// The config file.
        path: String,
        /// What the TOML reader found.
        source: toml::de::Error,
    },
    /// A config file cannot be read.
    #[error("cannot read the config file {path}: {source}")]
    Read {
        /// The config file.
        path: String,
        /// Why the read failed.
        source: std::io::Error,
    },
    /// A duration in the config file is not valid.
    #[error("{key} in {path}: {source}")]
    FileDuration {
        /// The config key that holds the value.
        key: &'static str,
        /// The config file.
        path: String,
        /// Why the duration is not valid.
        source: durations::ParseError,
    },
    /// The interval in the config file is shorter than [`MIN_INTERVAL`].
    #[error("interval \"{text}\" in {path}: {source}")]
    FileInterval {
        /// The value as the file holds it.
        text: String,
        /// The config file.
        path: String,
        /// The limit that the value breaks.
        source: IntervalTooShort,
    },
    /// A repository or owner in the config file is not valid.
    #[error("{key} in {path}: {source}")]
    FileTarget {
        /// The config key that holds the value.
        key: &'static str,
        /// The config file.
        path: String,
        /// Why the value is not valid.
        source: TargetError,
    },
    /// An entry of the `billing_enterprises` table in the config file is not
    /// valid.
    #[error("billing_enterprises entry \"{entry}\" in {path}: {source}")]
    FileBillingEnterprise {
        /// The entry as typed, as `owner = enterprise`.
        entry: String,
        /// The config file.
        path: String,
        /// Why the owner or the enterprise slug is not valid.
        source: BillingEnterpriseError,
    },
    /// Two keys of the `billing_enterprises` table in the config file name one
    /// owner. Owner names do not depend on case, thus `Acme` and `acme` are one
    /// owner.
    #[error(
        "billing_enterprises entries \"{first}\" and \"{second}\" in {path} name the same owner"
    )]
    FileBillingEnterpriseDuplicate {
        /// The entry that came first, as `owner = enterprise`.
        first: String,
        /// The entry that names the same owner again, as `owner = enterprise`.
        second: String,
        /// The config file.
        path: String,
    },
    /// A target on the command line is not valid.
    #[error("target on the command line: {source}")]
    CliTarget {
        /// Why the target is not valid.
        source: TargetError,
    },
    /// Nothing says what to watch.
    #[error("no targets: give owner/name or owner arguments, or add repos or owners to {config}")]
    NoTargets {
        /// The config file, or a description of it when the system gives no
        /// path.
        config: String,
    },
}

/// Why an entry of the `billing_enterprises` table is not valid: its key is
/// not an owner, or its value is not an enterprise slug.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BillingEnterpriseError {
    /// The key is not an owner name.
    #[error(transparent)]
    Owner(#[from] TargetError),
    /// The value is not an enterprise slug.
    #[error(transparent)]
    Slug(#[from] EnterpriseSlugError),
}

/// What `ha` needs to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The repositories and owners to watch. The list is never empty.
    pub targets: Vec<Target>,
    /// How far back the board shows finished runs.
    pub window: Duration,
    /// How long `ha` waits between two refreshes.
    pub interval: Duration,
    /// Whether `ha` shows the Actions billing box and sends billing requests.
    pub billing: bool,
    /// The organizations whose billing is read from an enterprise, by owner.
    pub billing_enterprises: BTreeMap<OwnerName, EnterpriseSlug>,
}

/// The settings that the command line gave. The command line wins over the
/// config file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandLine {
    /// The `owner` and `owner/name` arguments, as typed. When the list is not
    /// empty, it replaces all targets of the config file.
    pub targets: Vec<String>,
    /// The `--config` path.
    pub config: Option<PathBuf>,
    /// The `--window` value.
    pub window: Option<Duration>,
    /// The `--interval` value.
    pub interval: Option<Duration>,
    /// The `--no-billing` flag. It replaces the `billing` key of the config
    /// file.
    pub no_billing: bool,
}

/// Builds the settings from the command line and the text of the config file.
///
/// `file` holds the path of the config file and its text, or `None` when there
/// is no file. The path is only for error messages. This function does no I/O.
///
/// # Errors
///
/// Returns a [`SettingsError`] when the file text is not valid, when a value
/// is not valid, or when no target is left.
pub fn resolve(cli: &CommandLine, file: Option<(&Path, &str)>) -> Result<Settings, SettingsError> {
    resolve_with(cli, file, default_config_path().as_deref())
}

/// The work of [`resolve`]. `default_path` is the file that a "no targets"
/// message names when `file` is `None`.
fn resolve_with(
    cli: &CommandLine,
    file: Option<(&Path, &str)>,
    default_path: Option<&Path>,
) -> Result<Settings, SettingsError> {
    let (path, parsed) = match file {
        Some((path, text)) => {
            let parsed =
                toml::from_str::<FileConfig>(text).map_err(|source| SettingsError::Toml {
                    path: path.display().to_string(),
                    source,
                })?;
            (Some(path.display().to_string()), parsed)
        }
        None => (None, FileConfig::default()),
    };
    let shown_path = path.clone().unwrap_or_default();
    let file_duration = |key: &'static str, value: Option<&String>, default: Duration| {
        value.map_or(Ok(default), |text| {
            durations::parse(text).map_err(|source| SettingsError::FileDuration {
                key,
                path: shown_path.clone(),
                source,
            })
        })
    };
    let file_window = file_duration("window", parsed.window.as_ref(), DEFAULT_WINDOW)?;
    let file_interval = file_duration("interval", parsed.interval.as_ref(), DEFAULT_INTERVAL)?;
    let file_interval =
        at_least_the_minimum(file_interval).map_err(|source| SettingsError::FileInterval {
            text: parsed.interval.clone().unwrap_or_default(),
            path: shown_path.clone(),
            source,
        })?;
    let targets = if cli.targets.is_empty() {
        file_targets(&parsed, &shown_path)?
    } else {
        cli.targets
            .iter()
            .map(|text| Target::parse(text).map_err(|source| SettingsError::CliTarget { source }))
            .collect::<Result<Vec<_>, _>>()?
    };
    if targets.is_empty() {
        return Err(SettingsError::NoTargets {
            config: path.unwrap_or_else(|| describe_config_path(default_path)),
        });
    }
    Ok(Settings {
        targets,
        window: cli.window.unwrap_or(file_window),
        interval: cli.interval.unwrap_or(file_interval),
        billing: parsed.billing.unwrap_or(true) && !cli.no_billing,
        billing_enterprises: file_billing_enterprises(&parsed, &shown_path)?,
    })
}

/// Reads the config file, then builds the settings from it and the command
/// line.
///
/// When the command line names a file with `--config`, that file must exist.
/// Otherwise `ha` reads [`default_config_path`] when a file is there, and a
/// missing file is not an error. This is the one function of this module that
/// reads a file.
///
/// # Errors
///
/// Returns a [`SettingsError`] when a file cannot be read or when
/// [`resolve`] refuses its input.
pub fn load(cli: &CommandLine) -> Result<Settings, SettingsError> {
    load_from(cli, default_config_path().as_deref())
}

/// The work of [`load`], with the default config file as a parameter so a test
/// never reads the real configuration of the user.
fn load_from(cli: &CommandLine, default_path: Option<&Path>) -> Result<Settings, SettingsError> {
    let (path, required) = match (&cli.config, default_path) {
        (Some(chosen), _) => (Some(chosen.as_path()), true),
        (None, default) => (default, false),
    };
    let Some(path) = path else {
        return resolve_with(cli, None, None);
    };
    match std::fs::read_to_string(path) {
        Ok(text) => resolve_with(cli, Some((path, &text)), default_path),
        Err(source) if !required && source.kind() == std::io::ErrorKind::NotFound => {
            resolve_with(cli, None, Some(path))
        }
        Err(source) => Err(SettingsError::Read {
            path: path.display().to_string(),
            source,
        }),
    }
}

/// The text that `ha --help` prints after the list of options.
///
/// It names the config file and shows an example of its content.
/// `config_path` is the result of [`default_config_path`]. When it is `None`,
/// the text says that the system gives no configuration directory and that
/// `--config` still works.
#[must_use]
pub fn help_after(config_path: Option<&Path>) -> String {
    let location = config_path.map_or_else(
        || {
            "The system gives no configuration directory, so ha has no default config file.\n\
             Use --config <PATH> to read one."
                .to_owned()
        },
        |path| {
            format!(
                "Config file: {}\n\
                 Use --config <PATH> to read another file. Arguments on the command line\n\
                 replace the repos and owners of the file.",
                path.display()
            )
        },
    );
    let shortest = durations::write(MIN_INTERVAL);
    format!(
        "{location}\n\
         \n\
         Example config file:\n\
         \n\
         \x20   repos = [\"timmattison/tools\", \"Lock-Free-Labs/nvr-tools\"]\n\
         \x20   owners = [\"Lock-Free-Labs\"]\n\
         \x20   window = \"8h\"\n\
         \x20   interval = \"60s\"\n\
         \x20   billing = true\n\
         \n\
         \x20   [billing_enterprises]\n\
         \x20   \"some-org\" = \"some-enterprise\"\n\
         \n\
         A window or interval is a whole number and a unit: ms, s, m, h, or d.\n\
         The shortest interval is {shortest}.\n\
         An organization in [billing_enterprises] reads the billing of its enterprise."
    )
}

/// Parses the `repos` and `owners` keys of the config file, in that order.
fn file_targets(config: &FileConfig, path: &str) -> Result<Vec<Target>, SettingsError> {
    let repos = config.repos.iter().map(|text| {
        RepoName::parse(text)
            .map(Target::Repo)
            .map_err(|source| SettingsError::FileTarget {
                key: "repos",
                path: path.to_owned(),
                source,
            })
    });
    let owners = config.owners.iter().map(|text| {
        OwnerName::parse(text)
            .map(Target::Owner)
            .map_err(|source| SettingsError::FileTarget {
                key: "owners",
                path: path.to_owned(),
                source,
            })
    });
    repos.chain(owners).collect()
}

/// Parses the `billing_enterprises` table of the config file.
///
/// Two keys that name one owner give `SettingsError::FileBillingEnterpriseDuplicate`.
fn file_billing_enterprises(
    config: &FileConfig,
    path: &str,
) -> Result<BTreeMap<OwnerName, EnterpriseSlug>, SettingsError> {
    let mut parsed: BTreeMap<OwnerName, (EnterpriseSlug, String)> = BTreeMap::new();
    for (key, value) in &config.billing_enterprises {
        let entry = format!("{key} = {value}");
        let entry_error = |source: BillingEnterpriseError| SettingsError::FileBillingEnterprise {
            entry: entry.clone(),
            path: path.to_owned(),
            source,
        };
        let owner = OwnerName::parse(key).map_err(|e| entry_error(e.into()))?;
        let slug = EnterpriseSlug::parse(value).map_err(|e| entry_error(e.into()))?;
        if let Some((_, first)) = parsed.get(&owner) {
            return Err(SettingsError::FileBillingEnterpriseDuplicate {
                first: first.clone(),
                second: entry,
                path: path.to_owned(),
            });
        }
        parsed.insert(owner, (slug, entry));
    }
    Ok(parsed
        .into_iter()
        .map(|(owner, (slug, _))| (owner, slug))
        .collect())
}

/// Names the config file for a message, when no file was read.
fn describe_config_path(default_path: Option<&Path>) -> String {
    default_path.map_or_else(
        || "the config file (the system gives no configuration directory)".to_owned(),
        |path| path.display().to_string(),
    )
}

/// The place of the config file when `--config` does not name one:
/// `ha/config.toml` in the configuration directory of the user.
///
/// Returns `None` when the system gives no configuration directory.
#[must_use]
pub fn default_config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|directory| directory.join("ha").join("config.toml"))
}

/// The keys of the config file.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    #[serde(default)]
    repos: Vec<String>,
    #[serde(default)]
    owners: Vec<String>,
    window: Option<String>,
    interval: Option<String>,
    billing: Option<bool>,
    #[serde(default)]
    billing_enterprises: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG_PATH: &str = "/home/tester/.config/ha/config.toml";

    fn target(text: &str) -> Target {
        Target::parse(text).expect("the test target is valid")
    }

    fn resolve_file(cli: &CommandLine, text: &str) -> Result<Settings, SettingsError> {
        resolve(cli, Some((Path::new(CONFIG_PATH), text)))
    }

    #[test]
    fn resolve_reads_every_key_of_the_file() {
        let text = r#"
            repos = ["timmattison/tools", "Lock-Free-Labs/nvr-tools"]
            owners = ["Lock-Free-Labs"]
            window = "2d"
            interval = "15m"
        "#;
        let settings = resolve_file(&CommandLine::default(), text).unwrap();
        assert_eq!(
            settings.targets,
            vec![
                target("timmattison/tools"),
                target("Lock-Free-Labs/nvr-tools"),
                target("Lock-Free-Labs"),
            ]
        );
        assert_eq!(settings.window, Duration::from_hours(48));
        assert_eq!(settings.interval, Duration::from_mins(15));
    }

    #[test]
    fn the_file_takes_a_number_of_milliseconds() {
        let text = "owners = [\"a\"]\nwindow = \"1500ms\"\ninterval = \"2500ms\"";
        let settings = resolve_file(&CommandLine::default(), text).unwrap();
        assert_eq!(settings.window, Duration::from_millis(1_500));
        assert_eq!(settings.interval, Duration::from_millis(2_500));
    }

    #[test]
    fn resolve_uses_the_defaults_for_a_key_the_file_leaves_out() {
        let settings = resolve_file(&CommandLine::default(), "owners = [\"timmattison\"]").unwrap();
        assert_eq!(settings.targets, vec![target("timmattison")]);
        assert_eq!(settings.window, Duration::from_hours(8));
        assert_eq!(settings.interval, Duration::from_secs(60));
    }

    #[test]
    fn command_line_targets_replace_all_targets_of_the_file() {
        let text = r#"
            repos = ["timmattison/tools"]
            owners = ["Lock-Free-Labs"]
        "#;
        let cli = CommandLine {
            targets: vec!["octocat/hello-world".to_owned(), " rust-lang ".to_owned()],
            ..CommandLine::default()
        };
        let settings = resolve_file(&cli, text).unwrap();
        assert_eq!(
            settings.targets,
            vec![target("octocat/hello-world"), target("rust-lang")]
        );
    }

    #[test]
    fn command_line_window_and_interval_replace_the_file_values() {
        let text = "owners = [\"timmattison\"]\nwindow = \"2d\"\ninterval = \"15m\"";
        let cli = CommandLine {
            window: Some(Duration::from_hours(1)),
            interval: Some(Duration::from_secs(30)),
            ..CommandLine::default()
        };
        let settings = resolve_file(&cli, text).unwrap();
        assert_eq!(settings.targets, vec![target("timmattison")]);
        assert_eq!(settings.window, Duration::from_hours(1));
        assert_eq!(settings.interval, Duration::from_secs(30));
    }

    #[test]
    fn the_command_line_alone_is_enough() {
        let cli = CommandLine {
            targets: vec!["timmattison".to_owned()],
            ..CommandLine::default()
        };
        let settings = resolve(&cli, None).unwrap();
        assert_eq!(settings.targets, vec![target("timmattison")]);
        assert_eq!(settings.window, Duration::from_hours(8));
        assert_eq!(settings.interval, Duration::from_secs(60));
    }

    #[test]
    fn billing_is_on_unless_the_file_turns_it_off() {
        let off =
            resolve_file(&CommandLine::default(), "owners = [\"a\"]\nbilling = false").unwrap();
        assert!(!off.billing);
        let on = resolve_file(&CommandLine::default(), "owners = [\"a\"]\nbilling = true").unwrap();
        assert!(on.billing);
        let unset = resolve_file(&CommandLine::default(), "owners = [\"a\"]").unwrap();
        assert!(unset.billing);
        assert!(unset.billing_enterprises.is_empty());
    }

    #[test]
    fn no_billing_on_the_command_line_wins_over_the_file() {
        let cli = CommandLine {
            no_billing: true,
            ..CommandLine::default()
        };
        let from_true = resolve_file(&cli, "owners = [\"a\"]\nbilling = true").unwrap();
        assert!(!from_true.billing);
        let from_unset = resolve_file(&cli, "owners = [\"a\"]").unwrap();
        assert!(!from_unset.billing);
    }

    #[test]
    fn a_billing_value_that_is_not_a_boolean_names_the_key_and_the_file() {
        let error = resolve_file(
            &CommandLine::default(),
            "owners = [\"a\"]\nbilling = \"no\"",
        )
        .unwrap_err();
        assert!(matches!(error, SettingsError::Toml { .. }), "{error}");
        assert_names(&error, &["billing", CONFIG_PATH]);
    }

    fn owner(text: &str) -> OwnerName {
        OwnerName::parse(text).unwrap()
    }

    #[test]
    fn a_billing_enterprises_table_maps_owners_to_enterprises() {
        let text = "owners = [\"a\"]\n[billing_enterprises]\n\"some-org\" = \"some-enterprise\"";
        let settings = resolve_file(&CommandLine::default(), text).unwrap();
        assert_eq!(settings.billing_enterprises.len(), 1);
        let slug = settings
            .billing_enterprises
            .get(&owner("Some-Org"))
            .unwrap();
        assert_eq!(slug.as_str(), "some-enterprise");
    }

    #[test]
    fn a_bad_billing_enterprises_slug_names_the_table_the_entry_and_the_file() {
        let text = "owners = [\"a\"]\n[billing_enterprises]\n\"some-org\" = \"bad slug\"";
        let error = resolve_file(&CommandLine::default(), text).unwrap_err();
        assert_names(&error, &["billing_enterprises", "bad slug", CONFIG_PATH]);
    }

    #[test]
    fn a_bad_billing_enterprises_owner_names_the_table_the_entry_and_the_file() {
        let text = "owners = [\"a\"]\n[billing_enterprises]\n\"a/b\" = \"x\"";
        let error = resolve_file(&CommandLine::default(), text).unwrap_err();
        assert_names(&error, &["billing_enterprises", "a/b", CONFIG_PATH]);
    }

    #[test]
    fn two_billing_enterprises_keys_that_name_one_owner_are_refused() {
        let text = "owners = [\"a\"]\n[billing_enterprises]\n\"Acme\" = \"first-ent\"\n\"acme\" = \"second-ent\"";
        let error = resolve_file(&CommandLine::default(), text)
            .expect_err("two keys that name one owner must be refused");
        assert_names(
            &error,
            &[
                "billing_enterprises",
                "Acme = first-ent",
                "acme = second-ent",
                CONFIG_PATH,
            ],
        );
    }

    /// Asserts that `error` names every one of `needles`.
    fn assert_names(error: &SettingsError, needles: &[&str]) {
        let message = error.to_string();
        for needle in needles {
            assert!(
                message.contains(needle),
                "the message does not name {needle:?}: {message}"
            );
        }
    }

    #[test]
    fn a_repos_entry_without_a_slash_names_the_key_the_value_and_the_file() {
        let error = resolve_file(&CommandLine::default(), "repos = [\"tools\"]").unwrap_err();
        assert_names(&error, &["repos", "\"tools\"", CONFIG_PATH]);
    }

    #[test]
    fn an_owners_entry_with_a_slash_names_the_key_the_value_and_the_file() {
        let error = resolve_file(&CommandLine::default(), "owners = [\"a/tools\"]").unwrap_err();
        assert_names(&error, &["owners", "\"a/tools\"", CONFIG_PATH]);
    }

    #[test]
    fn an_unknown_key_names_the_key_and_the_file() {
        let error = resolve_file(&CommandLine::default(), "colour = \"red\"").unwrap_err();
        assert_names(&error, &["colour", CONFIG_PATH]);
    }

    #[test]
    fn a_bad_window_or_interval_names_the_key_the_value_and_the_file() {
        let error = resolve_file(&CommandLine::default(), "window = \"8x\"").unwrap_err();
        assert_names(&error, &["window", "`8x`", CONFIG_PATH]);
        let error = resolve_file(&CommandLine::default(), "interval = \"0s\"").unwrap_err();
        assert_names(&error, &["interval", "`0s`", CONFIG_PATH]);
    }

    #[test]
    fn a_bad_file_value_is_an_error_even_when_the_command_line_sets_it() {
        let cli = CommandLine {
            targets: vec!["timmattison".to_owned()],
            window: Some(Duration::from_hours(1)),
            ..CommandLine::default()
        };
        let error = resolve_file(&cli, "window = \"8x\"").unwrap_err();
        assert_names(&error, &["window", "`8x`", CONFIG_PATH]);
    }

    #[test]
    fn an_interval_below_one_second_in_the_file_is_refused() {
        let text = "owners = [\"a\"]\ninterval = \"999ms\"";
        let needles = ["interval", "999ms", CONFIG_PATH, "at least `1s`"];
        let error = resolve_file(&CommandLine::default(), text)
            .expect_err("an interval below 1 s must be refused");
        assert_names(&error, &needles);
        let cli = CommandLine {
            interval: Some(Duration::from_secs(30)),
            ..CommandLine::default()
        };
        let error = resolve_file(&cli, text)
            .expect_err("the command line does not hide a short interval of the file");
        assert_names(&error, &needles);
    }

    #[test]
    fn an_interval_of_one_second_or_more_and_a_short_window_are_accepted() {
        for (value, expected) in [("1s", 1_000), ("1500ms", 1_500)] {
            let text = format!("owners = [\"a\"]\ninterval = \"{value}\"");
            let settings = resolve_file(&CommandLine::default(), &text).unwrap();
            assert_eq!(settings.interval, Duration::from_millis(expected));
        }
        let settings = resolve_file(
            &CommandLine::default(),
            "owners = [\"a\"]\nwindow = \"1ms\"",
        )
        .unwrap();
        assert_eq!(settings.window, Duration::from_millis(1));
    }

    #[test]
    fn a_bad_command_line_target_is_quoted() {
        let cli = CommandLine {
            targets: vec!["timmattison".to_owned(), "a/b/c".to_owned()],
            ..CommandLine::default()
        };
        let error = resolve_file(&cli, "").unwrap_err();
        assert_names(&error, &["\"a/b/c\""]);
    }

    #[test]
    fn no_targets_names_both_ways_and_the_config_path() {
        let error = resolve_file(&CommandLine::default(), "window = \"1h\"").unwrap_err();
        assert_names(
            &error,
            &[
                "no targets",
                "owner/name",
                "owner",
                "repos",
                "owners",
                CONFIG_PATH,
            ],
        );
        let error = resolve(&CommandLine::default(), None).unwrap_err();
        assert_names(&error, &["no targets", "repos", "owners"]);
    }

    /// Writes `text` to a file named `name` in `directory` and returns the path.
    fn write_file(directory: &tempfile::TempDir, name: &str, text: &str) -> PathBuf {
        let path = directory.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn cli_with_config(path: &Path) -> CommandLine {
        CommandLine {
            config: Some(path.to_owned()),
            ..CommandLine::default()
        }
    }

    #[test]
    fn load_reads_the_file_that_config_names() {
        let directory = tempfile::tempdir().unwrap();
        let path = write_file(&directory, "mine.toml", "owners = [\"timmattison\"]");
        let settings = load_from(&cli_with_config(&path), None).unwrap();
        assert_eq!(settings.targets, vec![target("timmattison")]);
    }

    #[test]
    fn load_refuses_a_config_file_that_does_not_exist() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing.toml");
        let error = load_from(&cli_with_config(&path), None).unwrap_err();
        assert!(matches!(error, SettingsError::Read { .. }), "{error}");
        assert_names(&error, &[&path.display().to_string()]);
    }

    #[test]
    fn load_refuses_a_config_path_that_is_a_directory() {
        let directory = tempfile::tempdir().unwrap();
        let error = load_from(&cli_with_config(directory.path()), None).unwrap_err();
        assert!(matches!(error, SettingsError::Read { .. }), "{error}");
    }

    #[test]
    fn load_reads_the_default_file_when_it_exists() {
        let directory = tempfile::tempdir().unwrap();
        let path = write_file(&directory, "config.toml", "repos = [\"a/b\"]");
        let settings = load_from(&CommandLine::default(), Some(&path)).unwrap();
        assert_eq!(settings.targets, vec![target("a/b")]);
    }

    #[test]
    fn config_wins_over_the_default_file() {
        let directory = tempfile::tempdir().unwrap();
        let default = write_file(&directory, "config.toml", "repos = [\"a/b\"]");
        let chosen = write_file(&directory, "mine.toml", "repos = [\"c/d\"]");
        let settings = load_from(&cli_with_config(&chosen), Some(&default)).unwrap();
        assert_eq!(settings.targets, vec![target("c/d")]);
    }

    #[test]
    fn a_missing_default_file_is_not_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("config.toml");
        let cli = CommandLine {
            targets: vec!["timmattison".to_owned()],
            ..CommandLine::default()
        };
        let settings = load_from(&cli, Some(&missing)).unwrap();
        assert_eq!(settings.targets, vec![target("timmattison")]);
        let error = load_from(&CommandLine::default(), Some(&missing)).unwrap_err();
        assert!(matches!(error, SettingsError::NoTargets { .. }), "{error}");
        assert_names(&error, &[&missing.display().to_string()]);
    }

    #[test]
    fn no_default_path_is_not_an_error() {
        let cli = CommandLine {
            targets: vec!["timmattison".to_owned()],
            ..CommandLine::default()
        };
        assert!(load_from(&cli, None).is_ok());
    }

    #[test]
    fn help_after_names_the_config_file_and_shows_an_example() {
        let text = help_after(Some(Path::new(CONFIG_PATH)));
        for needle in [
            CONFIG_PATH,
            "repos = [\"timmattison/tools\", \"Lock-Free-Labs/nvr-tools\"]",
            "owners = [\"Lock-Free-Labs\"]",
            "window = \"8h\"",
            "interval = \"60s\"",
            "--config",
            "The shortest interval is 1s.",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
    }

    /// The example config file of the help text, without the indent.
    fn help_example(text: &str) -> String {
        let (_, after) = text
            .split_once("Example config file:\n")
            .expect("the help holds an example");
        after
            .lines()
            .skip_while(|line| line.trim().is_empty())
            .take_while(|line| line.trim().is_empty() || line.starts_with("    "))
            .map(|line| line.strip_prefix("    ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_help_example_is_a_config_that_ha_accepts() {
        let text = help_after(Some(Path::new(CONFIG_PATH)));
        let example = help_example(&text);
        for needle in [
            "billing = true",
            "[billing_enterprises]",
            "\"some-org\" = \"some-enterprise\"",
        ] {
            assert!(
                example.contains(needle),
                "missing {needle:?} in:\n{example}"
            );
        }
        let settings = resolve_file(&CommandLine::default(), &example).unwrap();
        assert!(settings.billing);
        assert_eq!(settings.billing_enterprises.len(), 1);
        assert!(
            text.contains("reads the billing of its enterprise"),
            "{text}"
        );
    }

    #[test]
    fn help_after_without_a_config_directory_says_so_and_points_at_config() {
        let text = help_after(None);
        assert!(text.contains("no configuration directory"), "{text}");
        assert!(text.contains("--config"), "{text}");
        assert!(text.contains("repos = ["), "{text}");
    }
}

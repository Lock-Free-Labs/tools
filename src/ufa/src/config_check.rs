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

use crate::config::KeyStore;
use crate::output::{OutputFormat, Report};
use crate::secret::Secret;
use crate::site_manager::SiteManagerClient;
use crate::{Args, Commands, ConfigCommand};
use anyhow::Result;
use serde::Serialize;
use std::io::Write;
use std::path::PathBuf;

#[cfg(test)]
mod tests;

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

/// Do each check of the configuration that a command uses now.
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
    _settings: &Settings,
    _keys: &impl KeyStore,
    _site_manager: impl Fn(&Secret) -> Result<SiteManagerClient>,
    _notes: &mut impl Write,
) -> Result<Vec<Entry>> {
    Ok(Vec::new())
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
pub fn report(_entries: &[Entry], _format: OutputFormat) -> Result<Report> {
    Ok(Report::of_document(String::new()))
}

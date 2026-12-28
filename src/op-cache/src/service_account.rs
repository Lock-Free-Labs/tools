//! The 1Password service account token: where op-cache finds it, and how `op`
//! gets it.

use crate::xdg;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// The variable in which `op` gets a service account token.
const TOKEN_VARIABLE: &str = "OP_SERVICE_ACCOUNT_TOKEN";

/// The variable that lets `op` use the desktop app.
const DESKTOP_APP_VARIABLE: &str = "OP_BIOMETRIC_UNLOCK_ENABLED";

/// `<configuration home>/op-cache/service-account-token`, or `None` when no
/// configuration home resolves.
///
/// `XDG_CONFIG_HOME` wins when it is set, not empty, and an absolute path.
/// Otherwise `$HOME/.config` is the configuration home, when `HOME` is set and
/// not empty. This function is pure: it never reads the process environment.
fn token_path(xdg_config_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    xdg::base_directory(xdg_config_home, home, ".config")
        .map(|config| config.join("op-cache").join("service-account-token"))
}

/// A service account token.
pub(crate) struct ServiceAccountToken(String);

/// How `op` proves who it is, for all attempts of one request.
pub(crate) enum Credentials {
    /// `op` gets the token of the token file.
    TokenFile { token: ServiceAccountToken },
    /// `op` uses the desktop app.
    DesktopApp,
}

impl Credentials {
    /// Finds the credentials of one request. `variable` gives the value of an
    /// environment variable.
    pub(crate) fn find(variable: impl Fn(&str) -> Option<OsString>) -> Self {
        token_path(
            variable("XDG_CONFIG_HOME").as_deref(),
            variable("HOME").as_deref(),
        )
        .and_then(|path| fs::read_to_string(path).ok())
        .map_or(Self::DesktopApp, |content| Self::TokenFile {
            token: ServiceAccountToken(content.trim().to_owned()),
        })
    }

    /// Gives the credentials to `op`, the command that runs `op`.
    pub(crate) fn give_to(&self, op: &mut Command) {
        if let Self::TokenFile { token } = self {
            op.env(TOKEN_VARIABLE, &token.0)
                .env(DESKTOP_APP_VARIABLE, "false");
        }
    }
}

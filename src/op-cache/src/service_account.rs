//! The 1Password service account token: where op-cache finds it, and how `op`
//! gets it.

use crate::xdg;
use shellquote::shell_quote;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The variable in which `op` gets a service account token.
const TOKEN_VARIABLE: &str = "OP_SERVICE_ACCOUNT_TOKEN";

/// The variable that lets `op` use the desktop app.
const DESKTOP_APP_VARIABLE: &str = "OP_BIOMETRIC_UNLOCK_ENABLED";

/// The prefix of each service account token.
const TOKEN_PREFIX: &str = "ops_";

/// The reason that op-cache refuses the token file. A refusal stops the read
/// before `op` starts, and no text of it shows the content of the file.
#[derive(Debug, thiserror::Error)]
pub enum TokenFileError {
    /// The group or other users have a permission on the file.
    #[error(
        "other users have access to the service account token file {} (mode {mode:04o}) — run: chmod 600 {}",
        .path.display(),
        shell_quote(&.path.to_string_lossy())
    )]
    OpenToOthers {
        /// The token file.
        path: PathBuf,
        /// The permission bits of the file.
        mode: u32,
    },

    /// The file holds nothing, or only blank space.
    #[error("the service account token file {} is empty — {}", .path.display(), write_again(.path))]
    Empty {
        /// The token file.
        path: PathBuf,
    },

    /// The file holds bytes that are not UTF-8.
    #[error("the service account token file {} is not UTF-8 — {}", .path.display(), write_again(.path))]
    NotUtf8 {
        /// The token file.
        path: PathBuf,
    },

    /// The content does not have the prefix of each service account token.
    #[error(
        "the service account token file {} does not start with \"{TOKEN_PREFIX}\" — {}",
        .path.display(),
        write_again(.path)
    )]
    NoTokenPrefix {
        /// The token file.
        path: PathBuf,
    },
}

/// The step that repairs a token file with an incorrect content. The command
/// takes the token from the terminal, thus the token is on no command line.
fn write_again(path: &Path) -> String {
    format!(
        "write the token to the file again: run (umask 077; cat > {}), paste the token, press Enter, then press Ctrl-D",
        shell_quote(&path.to_string_lossy())
    )
}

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

impl ServiceAccountToken {
    /// Reads the token file at `path`, or gives `None` when no file is there.
    fn read(path: &Path) -> Result<Option<Self>, TokenFileError> {
        let Ok(mut file) = File::open(path) else {
            return Ok(None);
        };
        refuse_other_users(path, &file)?;
        let mut content = Vec::new();
        if file.read_to_end(&mut content).is_err() {
            return Ok(None);
        }
        Self::parse(path, content).map(Some)
    }

    /// The token in `content`, the bytes of the token file at `path`.
    fn parse(path: &Path, content: Vec<u8>) -> Result<Self, TokenFileError> {
        let path = || path.to_path_buf();
        // The error of the conversion holds the bytes, thus it stops here.
        let content =
            String::from_utf8(content).map_err(|_| TokenFileError::NotUtf8 { path: path() })?;
        let token = content.trim();
        if token.is_empty() {
            Err(TokenFileError::Empty { path: path() })
        } else if token.starts_with(TOKEN_PREFIX) {
            Ok(Self(token.to_owned()))
        } else {
            Err(TokenFileError::NoTokenPrefix { path: path() })
        }
    }
}

/// Refuses a file on which the group or other users have a permission.
#[cfg(unix)]
fn refuse_other_users(path: &Path, file: &File) -> Result<(), TokenFileError> {
    use std::os::unix::fs::PermissionsExt;

    let Ok(metadata) = file.metadata() else {
        return Ok(());
    };
    let mode = metadata.permissions().mode() & 0o7777;
    if mode & 0o077 == 0 {
        Ok(())
    } else {
        Err(TokenFileError::OpenToOthers {
            path: path.to_path_buf(),
            mode,
        })
    }
}

/// This platform has no permission bits.
#[cfg(not(unix))]
fn refuse_other_users(_path: &Path, _file: &File) -> Result<(), TokenFileError> {
    Ok(())
}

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
    ///
    /// # Errors
    ///
    /// Returns a [`TokenFileError`] when op-cache refuses the token file.
    pub(crate) fn find(
        variable: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, TokenFileError> {
        let path = token_path(
            variable("XDG_CONFIG_HOME").as_deref(),
            variable("HOME").as_deref(),
        );
        let token = match path {
            Some(path) => ServiceAccountToken::read(&path)?,
            None => None,
        };
        Ok(token.map_or(Self::DesktopApp, |token| Self::TokenFile { token }))
    }

    /// Gives the credentials to `op`, the command that runs `op`.
    pub(crate) fn give_to(&self, op: &mut Command) {
        if let Self::TokenFile { token } = self {
            op.env(TOKEN_VARIABLE, &token.0)
                .env(DESKTOP_APP_VARIABLE, "false");
        }
    }
}

//! The 1Password service account token: where op-cache finds it, and how `op`
//! gets it.

use crate::xdg;
use shellquote::shell_quote;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The variable in which `op` gets a service account token.
const TOKEN_VARIABLE: &str = "OP_SERVICE_ACCOUNT_TOKEN";

/// The variables that make `op` use a 1Password Connect server.
const CONNECT_VARIABLES: [&str; 2] = ["OP_CONNECT_HOST", "OP_CONNECT_TOKEN"];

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

    /// op-cache cannot read the file, or the path holds a thing that is not a
    /// regular file.
    #[error(
        "cannot read the service account token file {}: {cause} — correct the file or remove it",
        .path.display()
    )]
    Unreadable {
        /// The token file.
        path: PathBuf,
        /// The cause from the operating system.
        #[source]
        cause: io::Error,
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

    /// The token holds white space or a control character, thus it is not one
    /// token. A paste on two lines and a file with two tokens give this state.
    #[error(
        "the service account token file {} holds white space or a control character inside the token — {}",
        .path.display(),
        write_again(.path)
    )]
    NotOneToken {
        /// The token file.
        path: PathBuf,
    },
}

/// The step that repairs a token file with an incorrect content. The command
/// takes the token from the terminal, thus the token is on no command line.
/// `>|` also replaces the file when the shell has `noclobber`.
fn write_again(path: &Path) -> String {
    format!(
        "write the token to the file again: run (umask 077; cat >| {}), paste the token, press Enter, then press Ctrl-D",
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

/// A service account token. Only [`Credentials::give_to`] reads the value.
///
/// The type has no `Display`, and its `Debug` does not show the value, thus no
/// message and no log can hold it by accident.
pub(crate) struct ServiceAccountToken(String);

impl fmt::Debug for ServiceAccountToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ServiceAccountToken(<hidden>)")
    }
}

impl ServiceAccountToken {
    /// Reads the token file at `path`, or gives `None` when no file is there.
    ///
    /// The type, the mode, and the content all come from one open file, thus
    /// nobody can put a different file at the path between two checks.
    fn read(path: &Path) -> Result<Option<Self>, TokenFileError> {
        let unreadable = |cause| TokenFileError::Unreadable {
            path: path.to_path_buf(),
            cause,
        };
        let Some(mut file) = open(path).map_err(unreadable)? else {
            return Ok(None);
        };
        let metadata = file.metadata().map_err(unreadable)?;
        if !metadata.is_file() {
            return Err(unreadable(io::Error::other("it is not a regular file")));
        }
        refuse_other_users(path, &metadata)?;
        let mut content = Vec::new();
        file.read_to_end(&mut content).map_err(unreadable)?;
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
        } else if !token.starts_with(TOKEN_PREFIX) {
            Err(TokenFileError::NoTokenPrefix { path: path() })
        } else if token.contains(|c: char| c.is_whitespace() || c.is_control()) {
            Err(TokenFileError::NotOneToken { path: path() })
        } else {
            Ok(Self(token.to_owned()))
        }
    }
}

/// Opens the token file at `path`, or gives `None` when nothing is there.
///
/// A symbolic link to a missing file is a thing at the path, thus it is an
/// error. A person made that link, and expects that op-cache uses it.
fn open(path: &Path) -> io::Result<Option<File>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Without this flag, the open of a FIFO waits for a writer with no
        // end. The flag does not change the read of a regular file.
        options.custom_flags(libc::O_NONBLOCK);
    }
    match options.open(path) {
        Ok(file) => Ok(Some(file)),
        Err(error)
            if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
                && path.symlink_metadata().is_err() =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Refuses a file on which the group or other users have a permission.
#[cfg(unix)]
fn refuse_other_users(path: &Path, metadata: &Metadata) -> Result<(), TokenFileError> {
    use std::os::unix::fs::PermissionsExt;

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
fn refuse_other_users(_path: &Path, _metadata: &Metadata) -> Result<(), TokenFileError> {
    Ok(())
}

/// How `op` proves who it is, for all attempts of one request.
#[derive(Debug)]
pub(crate) enum Credentials {
    /// The environment holds a 1Password variable. `op` gets the environment
    /// as it is.
    Environment {
        /// Whether the environment holds a service account token.
        service_account: bool,
    },
    /// `op` gets the token of the token file at `path`.
    TokenFile {
        path: PathBuf,
        token: ServiceAccountToken,
    },
    /// `op` uses the desktop app.
    DesktopApp,
}

impl Credentials {
    /// Finds the credentials of one request. `variable` gives the value of an
    /// environment variable.
    ///
    /// A 1Password variable that is set and not empty wins, and op-cache then
    /// does not read the token file. Else, the token file wins. Else, `op` uses
    /// the desktop app.
    ///
    /// # Errors
    ///
    /// Returns a [`TokenFileError`] when op-cache refuses the token file.
    pub(crate) fn find(
        variable: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, TokenFileError> {
        let is_set = |name| variable(name).is_some_and(|value| !value.is_empty());
        let service_account = is_set(TOKEN_VARIABLE);
        if service_account || CONNECT_VARIABLES.into_iter().any(is_set) {
            return Ok(Self::Environment { service_account });
        }
        let Some(path) = token_path(
            variable("XDG_CONFIG_HOME").as_deref(),
            variable("HOME").as_deref(),
        ) else {
            return Ok(Self::DesktopApp);
        };
        Ok(match ServiceAccountToken::read(&path)? {
            Some(token) => Self::TokenFile { path, token },
            None => Self::DesktopApp,
        })
    }

    /// Gives the credentials to `op`, the command that runs `op`.
    ///
    /// With a token from the file, the two Connect variables are unset or
    /// empty. `op` 2.44.0 uses Connect also when they are empty, and it then
    /// ignores the token. Thus this function removes them.
    pub(crate) fn give_to(&self, op: &mut Command) {
        if let Self::TokenFile { token, .. } = self {
            for name in CONNECT_VARIABLES {
                op.env_remove(name);
            }
            op.env(TOKEN_VARIABLE, &token.0)
                .env(DESKTOP_APP_VARIABLE, "false");
        }
    }

    /// The token file, if `op` gets its token from there.
    pub(crate) fn token_file(&self) -> Option<&Path> {
        match self {
            Self::TokenFile { path, .. } => Some(path),
            Self::Environment { .. } | Self::DesktopApp => None,
        }
    }

    /// Whether `op` can ask a person for an approval. 1Password shows no prompt
    /// for a service account token.
    pub(crate) fn can_prompt(&self) -> bool {
        match self {
            Self::TokenFile { .. } => false,
            Self::Environment { service_account } => !service_account,
            Self::DesktopApp => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A token that is not a real credential.
    const TOKEN: &str = "ops_not-a-real-token-5d1c7e";

    /// Environment variables, each with its value.
    type Pairs<'a> = &'a [(&'a str, &'a OsStr)];

    /// An environment that holds only `pairs`.
    fn environment(pairs: Pairs<'_>) -> impl Fn(&str) -> Option<OsString> + '_ {
        |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_os_string())
        }
    }

    /// A configuration home whose token file holds [`TOKEN`].
    fn configuration_home() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let file = token_path(Some(home.path().as_os_str()), None).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, TOKEN).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        home
    }

    /// 1Password never asks a person when `op` has a service account token. A
    /// Connect server and the desktop app keep the notification.
    #[test]
    fn only_a_service_account_token_stops_the_prompt() {
        let home = configuration_home();
        let home = home.path().as_os_str();
        let set = OsStr::new("set");
        let cases: [(&str, Pairs<'_>, bool); 4] = [
            ("the token file", &[("XDG_CONFIG_HOME", home)], false),
            ("the token variable", &[(TOKEN_VARIABLE, set)], false),
            ("Connect", &[(CONNECT_VARIABLES[0], set)], true),
            ("the desktop app", &[], true),
        ];
        for (case, pairs, can_prompt) in cases {
            let credentials = Credentials::find(environment(pairs)).unwrap();
            assert_eq!(credentials.can_prompt(), can_prompt, "{case}");
        }
    }

    #[test]
    fn the_debug_text_of_the_credentials_does_not_show_the_token() {
        let home = configuration_home();
        let credentials =
            Credentials::find(environment(&[("XDG_CONFIG_HOME", home.path().as_os_str())]))
                .unwrap();

        let text = format!("{credentials:?} {credentials:#?}");

        assert!(text.contains("ServiceAccountToken"), "{text}");
        assert!(!text.contains(TOKEN), "the token is in {text}");
    }

    /// This test does its work when it compiles. A type that implements
    /// `Display` implements `NoDisplay` two times, and the compiler then cannot
    /// infer the parameter in the last line.
    #[test]
    fn the_token_has_no_display() {
        trait NoDisplay<Case> {
            fn holds() {}
        }
        struct WithDisplay;
        impl<T> NoDisplay<()> for T {}
        impl<T: fmt::Display> NoDisplay<WithDisplay> for T {}

        <ServiceAccountToken as NoDisplay<_>>::holds();
    }

    #[test]
    fn the_token_path_obeys_the_rule_of_the_base_directory() {
        let below_home = Some("/home/tim/.config/op-cache/service-account-token");
        let cases = [
            (
                Some("/xdg"),
                Some("/home/tim"),
                Some("/xdg/op-cache/service-account-token"),
            ),
            (None, Some("/home/tim"), below_home),
            (Some(""), Some("/home/tim"), below_home),
            (Some("relative"), Some("/home/tim"), below_home),
            (None, None, None),
            (Some("relative"), Some(""), None),
        ];
        for (configured, home, expected) in cases {
            assert_eq!(
                token_path(configured.map(OsStr::new), home.map(OsStr::new)),
                expected.map(PathBuf::from),
                "XDG_CONFIG_HOME={configured:?} HOME={home:?}"
            );
        }
    }
}

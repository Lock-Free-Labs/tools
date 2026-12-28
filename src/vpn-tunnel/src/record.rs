//! The record of a tunnel directory: what the next start of its tunnel needs.
//!
//! The record is in the file `.env` of the directory. It holds the 1Password
//! item, the name of the gluetun container, and the label of the credential
//! that the last start selected. None of them is a secret, and no key is in the
//! record.

use crate::compose;
use anyhow::{anyhow, bail, Context, Result};
use op_cache::OpPath;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// The file of the record.
const FILE_NAME: &str = ".env";

/// The variable that names the 1Password item.
const OP_PATH: &str = "VPN_TUNNEL_OP_PATH";

/// The variable that names the gluetun container.
const CONTAINER: &str = "VPN_TUNNEL_CONTAINER";

/// The variable that names the credential of the last start. An older version
/// of this tool writes it too.
const CREDENTIAL_FIELD: &str = "CREDENTIAL_FIELD";

/// The step that repairs a directory whose record is not complete.
pub const GENERATE_AGAIN: &str =
    "Run 'vpn-tunnel generate' into this directory again, with the same options";

/// What a tunnel directory records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelRecord {
    /// The 1Password item that holds the WireGuard credentials.
    pub op_path: OpPath,
    /// The name of the gluetun container that the compose file pins.
    pub container: String,
    /// The label of the credential that the last start selected. It is
    /// [`None`] before the first start.
    pub credential_field: Option<String>,
}

/// How the tunnel of a directory gets its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelDirectory {
    /// The directory has a record, and each start selects a key.
    Recorded(TunnelRecord),
    /// An older version of this tool wrote the key into the `.env` file, and
    /// compose reads it from there. The directory names no 1Password item.
    HoldsKey,
}

impl TunnelDirectory {
    /// Reads the `.env` file of `dir`.
    ///
    /// # Errors
    ///
    /// Returns an error when the file names no 1Password item and holds no key,
    /// when the file exists and cannot be read, and when a line of the record
    /// holds no usable value.
    pub fn read(dir: &Path) -> Result<Self> {
        let path = dir.join(FILE_NAME);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(error).with_context(|| format!("cannot read {}", path.display()))
            }
        };
        let Some(op_path) = value_of(&text, OP_PATH) else {
            if value_of(&text, compose::KEY_VARIABLE).is_some() {
                return Ok(Self::HoldsKey);
            }
            bail!(
                "{} names no 1Password item and holds no key\n{GENERATE_AGAIN}.",
                path.display()
            );
        };
        let op_path = OpPath::new(op_path).map_err(|error| {
            anyhow!(
                "the line {OP_PATH} of {}: {error}\n{GENERATE_AGAIN}.",
                path.display()
            )
        })?;
        let container = value_of(&text, CONTAINER).with_context(|| {
            format!(
                "{} has no line {CONTAINER}\n{GENERATE_AGAIN}.",
                path.display()
            )
        })?;
        Ok(Self::Recorded(TunnelRecord {
            op_path,
            container: container.to_owned(),
            credential_field: value_of(&text, CREDENTIAL_FIELD).map(str::to_owned),
        }))
    }
}

impl TunnelRecord {
    /// Writes the record to `dir`, in place of the complete `.env` file.
    ///
    /// An older version of this tool wrote the key into that file, thus no line
    /// of the old file stays.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be written.
    pub fn write(&self, dir: &Path) -> Result<()> {
        let mut text = format!(
            "# Written by vpn-tunnel. No line of this file is a key: `vpn-tunnel up` selects a\n\
             # WireGuard key when the tunnel starts. The compose file reads none of these lines.\n\
             {OP_PATH}={}\n\
             {CONTAINER}={}\n",
            self.op_path, self.container
        );
        if let Some(label) = &self.credential_field {
            text.push_str(&format!("{CREDENTIAL_FIELD}={label}\n"));
        }
        replace_file(dir, &text)
    }
}

/// Records `label` as the credential that a start of the tunnel in `dir`
/// selected.
///
/// Each other line of the file stays as it is, because compose reads the file
/// too, and a person can add a variable to it, for example `TZ`.
///
/// # Errors
///
/// Returns an error when the file cannot be read or written.
pub fn record_credential_field(dir: &Path, label: &str) -> Result<()> {
    let path = dir.join(FILE_NAME);
    let text =
        fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
    let updated = with_credential_field(&text, label);
    if updated == text {
        return Ok(());
    }
    replace_file(dir, &updated)
}

/// `text` with `label` as the value of its first `CREDENTIAL_FIELD` line. A
/// text with no such line gets one at its end.
fn with_credential_field(text: &str, label: &str) -> String {
    let line = format!("{CREDENTIAL_FIELD}={label}\n");
    let mut updated = String::with_capacity(text.len() + line.len());
    let mut written = false;
    for old in text.split_inclusive('\n') {
        if !written && assigned(old, CREDENTIAL_FIELD).is_some() {
            updated.push_str(&line);
            written = true;
        } else {
            updated.push_str(old);
        }
    }
    if !written {
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(&line);
    }
    updated
}

/// The label of the credential that the last start of the tunnel in `dir`
/// selected.
///
/// The label comes off the first `CREDENTIAL_FIELD=` line. This function gives
/// [`None`] when that line holds no label, and when the file is missing,
/// unreadable, or has no such line.
pub fn credential_field(dir: &Path) -> Option<String> {
    value_in(dir, CREDENTIAL_FIELD)
}

/// The name of the gluetun container of the tunnel in `dir`.
///
/// It gives [`None`] for a directory of an older version, which records no name,
/// and when the file is missing or unreadable.
pub fn container(dir: &Path) -> Option<String> {
    value_in(dir, CONTAINER)
}

/// The value of `name` in the `.env` file of `dir`, as [`value_of`] reads it.
fn value_in(dir: &Path, name: &str) -> Option<String> {
    let text = fs::read_to_string(dir.join(FILE_NAME)).ok()?;
    value_of(&text, name).map(str::to_owned)
}

/// The value of the first line of `text` that sets `name`.
///
/// The surrounding whitespace is not part of the value, because a hand-edited
/// file holds a trailing space or a carriage return that no reader can see. A
/// first line with no value after that gives [`None`], and the search stops
/// there.
fn value_of<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| assigned(line, name))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// The text after `<name>=`, when `line` sets `name`.
fn assigned<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.strip_prefix(name)?.strip_prefix('=')
}

/// Puts `text` into the `.env` file of `dir` in one step, with mode 600.
///
/// A stop of the process leaves the complete old file or the complete new one.
fn replace_file(dir: &Path, text: &str) -> Result<()> {
    let path = dir.join(FILE_NAME);
    let write = || -> std::io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(text.as_bytes())?;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
        file.persist(&path)?;
        Ok(())
    };
    write().with_context(|| format!("cannot write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a `.env` holding `content` into a fresh temporary directory.
    ///
    /// The directory is keyed by the operating system, so two copies of the
    /// same test running at once never read each other's fixture. The caller
    /// holds the returned handle, because the directory goes away when it
    /// drops.
    fn env_dir(content: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".env"), content).unwrap();
        dir
    }

    #[test]
    fn a_new_label_replaces_only_the_first_label_line() {
        assert_eq!(
            with_credential_field("A=1\nCREDENTIAL_FIELD=credential\nB=2\n", "credential-2"),
            "A=1\nCREDENTIAL_FIELD=credential-2\nB=2\n"
        );
        assert_eq!(
            with_credential_field("CREDENTIAL_FIELD=\nCREDENTIAL_FIELD=x\n", "credential"),
            "CREDENTIAL_FIELD=credential\nCREDENTIAL_FIELD=x\n"
        );
    }

    #[test]
    fn a_text_with_no_label_line_gets_one_on_a_line_of_its_own() {
        assert_eq!(
            with_credential_field("A=1", "credential"),
            "A=1\nCREDENTIAL_FIELD=credential\n"
        );
        assert_eq!(
            with_credential_field("", "credential"),
            "CREDENTIAL_FIELD=credential\n"
        );
        // The name of a different variable that starts with the same text.
        assert_eq!(
            with_credential_field("CREDENTIAL_FIELD_OLD=x\n", "credential"),
            "CREDENTIAL_FIELD_OLD=x\nCREDENTIAL_FIELD=credential\n"
        );
    }

    #[test]
    fn plain_value_reads_back_unchanged() {
        let dir = env_dir("WIREGUARD_PRIVATE_KEY=k\nCREDENTIAL_FIELD=credential-2\n");
        assert_eq!(
            credential_field(dir.path()),
            Some("credential-2".to_string())
        );
    }

    #[test]
    fn trailing_space_is_dropped() {
        let dir = env_dir("CREDENTIAL_FIELD=credential-2  \n");
        assert_eq!(
            credential_field(dir.path()),
            Some("credential-2".to_string())
        );
    }

    #[test]
    fn trailing_carriage_return_is_dropped() {
        // `str::lines` takes a carriage return off a line only when a line feed
        // follows it, so a file whose last line carries no line feed keeps the
        // carriage return. A Windows editor writes that file.
        let dir = env_dir("WIREGUARD_PRIVATE_KEY=k\r\nCREDENTIAL_FIELD=credential-2\r");
        assert_eq!(
            credential_field(dir.path()),
            Some("credential-2".to_string())
        );
    }

    #[test]
    fn crlf_line_ending_leaves_no_carriage_return() {
        let dir = env_dir("CREDENTIAL_FIELD=credential-2\r\nWIREGUARD_PRIVATE_KEY=k\r\n");
        assert_eq!(
            credential_field(dir.path()),
            Some("credential-2".to_string())
        );
    }

    #[test]
    fn a_value_of_whitespace_is_no_field() {
        let dir = env_dir("CREDENTIAL_FIELD=   \n");
        assert_eq!(credential_field(dir.path()), None);
    }

    #[test]
    fn an_empty_value_is_no_field() {
        let dir = env_dir("CREDENTIAL_FIELD=\n");
        assert_eq!(credential_field(dir.path()), None);
    }

    #[test]
    fn the_first_line_decides_even_when_it_is_blank() {
        let dir = env_dir("CREDENTIAL_FIELD=\nCREDENTIAL_FIELD=credential-3\n");
        assert_eq!(credential_field(dir.path()), None);
    }

    #[test]
    fn a_file_without_the_line_has_no_field() {
        let dir = env_dir("WIREGUARD_PRIVATE_KEY=k\n");
        assert_eq!(credential_field(dir.path()), None);
    }
}

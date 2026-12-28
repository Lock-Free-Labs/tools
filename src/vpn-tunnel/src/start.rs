//! The start of a tunnel: `vpn-tunnel up` and `vpn-tunnel restart`.
//!
//! A start selects the WireGuard key, and gives it to `docker compose up`
//! through the environment of that process. No argument and no file of the
//! tunnel directory holds the key.

use crate::compose::{self, Key};
use crate::credential;
use crate::record::{self, TunnelDirectory, TunnelRecord, GENERATE_AGAIN};
use crate::user_dir::UserDirectory;
use anyhow::{anyhow, Context, Result};
use colored::Colorize;
use std::path::Path;

/// Starts the tunnel of `dir` with a key that this function selects.
///
/// A tunnel that runs keeps its key while a credential in 1Password holds that
/// key. Compose then finds no change, and does not create the container again.
///
/// A directory of an older version holds its key, and it names no 1Password item.
/// Its tunnel starts with that key, and one line tells the user what to do.
///
/// # Errors
///
/// Returns an error when the directory names no 1Password item and holds no key,
/// when no credential can be selected, and when docker fails.
pub fn up(dir: &Path) -> Result<()> {
    start(dir, || Ok(()))
}

/// Stops the tunnel of `dir`, and starts it as [`up`] does.
///
/// The selection of the key comes before the stop. So a restart that finds no
/// key leaves the tunnel in operation.
///
/// # Errors
///
/// Returns the errors of [`up`].
pub fn restart(dir: &Path) -> Result<()> {
    start(dir, || compose::run(dir, &["down"]))
}

/// Selects a key, runs `before_up`, records the label of the key, and starts the
/// tunnel of `dir`.
fn start(dir: &Path, before_up: impl FnOnce() -> Result<()>) -> Result<()> {
    which::which("docker").context("docker not found in PATH — install Docker Desktop")?;

    let user = UserDirectory::find()?;
    // The turn lasts until this function returns, thus until compose returns.
    let _turn = user.start_turn()?;

    match TunnelDirectory::read(dir)? {
        TunnelDirectory::Recorded(record) => {
            let selected = select(&user, &record)?;
            before_up()?;
            // The record comes before the start, because an `up` that fails in part
            // can leave a container with the new key.
            record::record_credential_field(dir, &selected.field_label)?;
            compose::up(dir, Key::Selected(&selected.key))
        }
        TunnelDirectory::HoldsKey => {
            eprintln!(
                "The .env file of {} holds a WireGuard key, because an older version of \
                 vpn-tunnel wrote it. {GENERATE_AGAIN}, to remove the key.",
                shellquote::shell_quote(&dir.display().to_string())
            );
            before_up()?;
            compose::up(dir, Key::InEnvFile)
        }
    }
}

/// Selects the credential for the tunnel of `record`, and prints its label.
fn select(user: &UserDirectory, record: &TunnelRecord) -> Result<credential::SelectedCredential> {
    let credentials = credential::read_credentials(
        &user.op_cache(),
        &record.op_path,
        "Or run 'vpn-tunnel generate' into this directory again, with a different --op-path.",
    )?;
    let running = credential::find_running_tunnels()
        .context("could not determine which credentials running tunnels hold")?;
    let selected = credential::select_credential(
        &credentials,
        &running,
        record.credential_field.as_deref(),
        &record.container,
    )
    .map_err(|err| anyhow!("{}", all_in_use_message(&err, record.op_path.as_ref())))?;

    // The count is the number of credentials that a running tunnel holds.
    let held = if selected.in_use == 1 {
        "1 held by a running tunnel".to_string()
    } else {
        format!("{} held by running tunnels", selected.in_use)
    };
    println!(
        "Using credential: {} ({} available, {held})",
        selected.field_label.cyan(),
        selected.total
    );
    if let Some(note) = selection_note(&selected) {
        println!("{note}");
    }
    Ok(selected)
}

/// The line that says why this start selected its credential.
///
/// For a run under the ordinary rule ([`credential::Selection::FirstFree`]),
/// this function returns [`None`]. The text carries no color, so a test of it
/// does not depend on the terminal.
fn selection_note(selected: &credential::SelectedCredential) -> Option<String> {
    match &selected.selection {
        credential::Selection::OwnTunnel { holder } => Some(format!(
            "Kept {}, because the running tunnel {holder} already holds its key.",
            selected.field_label
        )),
        credential::Selection::Reused => Some(format!(
            "Reused {}, because the last start selected it.",
            selected.field_label
        )),
        credential::Selection::Replaced {
            named_label,
            holder,
        } => Some(format!(
            "The last start selected {named_label}, but the running tunnel {holder} holds its \
             key now. This start selected {}.",
            selected.field_label
        )),
        credential::Selection::FirstFree => None,
    }
}

/// Builds the error text for a run in which a running tunnel holds each credential.
///
/// The text names the holder of each credential and the ways to go on.
/// op-cache keeps the list of credentials with no expiry. Thus the text names
/// the `vpn-tunnel invalidate` command, with `op_path` quoted for a shell.
/// `op_path` is the 1Password item of the directory. The text carries no color.
fn all_in_use_message(err: &credential::AllCredentialsInUse, op_path: &str) -> String {
    let mut msg = "every WireGuard credential is held by a running tunnel\n".to_string();
    for usage in &err.usage {
        msg.push_str(&format!(
            "\n  {:<20} -> held by {}",
            usage.field_label, usage.container_name
        ));
    }
    msg.push_str("\n\nAdd another credential to the item in 1Password, then run");
    msg.push_str(&format!(
        "\n  vpn-tunnel invalidate --op-path {}",
        shellquote::shell_quote(op_path)
    ));
    msg.push_str(
        "\nand start this tunnel again. The cache keeps the old list of credentials until then.",
    );
    msg.push_str("\nOr stop an existing tunnel with: vpn-tunnel down --dir <path>");
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds the error that a run gets when two tunnels hold both credentials.
    fn two_in_use() -> credential::AllCredentialsInUse {
        credential::AllCredentialsInUse {
            usage: vec![
                credential::CredentialInUse {
                    field_label: "credential".to_string(),
                    container_name: "scraper-gluetun".to_string(),
                },
                credential::CredentialInUse {
                    field_label: "credential-2".to_string(),
                    container_name: "vpn-gluetun".to_string(),
                },
            ],
        }
    }

    #[test]
    fn the_all_in_use_error_lists_each_holder_under_its_header() {
        let text = all_in_use_message(&two_in_use(), "op://Private/ProtonVPN WireGuard key");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "every WireGuard credential is held by a running tunnel"
        );
        assert_eq!(lines[1], "");
        assert_eq!(
            lines[2],
            "  credential           -> held by scraper-gluetun"
        );
        assert_eq!(lines[3], "  credential-2         -> held by vpn-gluetun");
    }

    /// A credential that `select_credential` selected in the given way.
    fn selected(
        field_label: &str,
        selection: credential::Selection,
    ) -> credential::SelectedCredential {
        credential::SelectedCredential {
            field_label: field_label.to_string(),
            key: "key".to_string(),
            total: 2,
            in_use: 1,
            selection,
        }
    }

    #[test]
    fn a_reused_credential_names_the_last_start() {
        let note = selection_note(&selected("credential-2", credential::Selection::Reused));
        assert_eq!(
            note.as_deref(),
            Some("Reused credential-2, because the last start selected it.")
        );
    }

    #[test]
    fn an_own_tunnel_credential_says_that_the_running_tunnel_holds_its_key() {
        let selection = credential::Selection::OwnTunnel {
            holder: "vpn-gluetun".to_string(),
        };
        let note = selection_note(&selected("credential-2", selection));
        assert_eq!(
            note.as_deref(),
            Some(
                "Kept credential-2, because the running tunnel vpn-gluetun already holds its key."
            )
        );
    }

    #[test]
    fn a_first_free_credential_gets_no_note() {
        let note = selection_note(&selected("credential", credential::Selection::FirstFree));
        assert_eq!(note, None);
    }

    #[test]
    fn a_replaced_credential_names_the_old_label_the_holder_and_the_selection() {
        let selection = credential::Selection::Replaced {
            named_label: "credential".to_string(),
            holder: "a-gluetun".to_string(),
        };
        let note = selection_note(&selected("credential-2", selection));
        assert_eq!(
            note.as_deref(),
            Some(concat!(
                "The last start selected credential, but the running tunnel a-gluetun ",
                "holds its key now. This start selected credential-2."
            ))
        );
    }

    #[test]
    fn the_all_in_use_error_names_the_invalidate_command_with_the_quoted_item_path() {
        let text = all_in_use_message(&two_in_use(), "op://Private/ProtonVPN WireGuard key");
        assert!(
            text.lines().any(|line| line
                == "  vpn-tunnel invalidate --op-path 'op://Private/ProtonVPN WireGuard key'"),
            "the text names no invalidate command:\n{text}"
        );
    }

    #[test]
    fn the_all_in_use_error_quotes_a_single_quote_in_the_item_path() {
        let text = all_in_use_message(&two_in_use(), "op://Private/Tim's key");
        assert!(
            text.lines().any(
                |line| line == "  vpn-tunnel invalidate --op-path 'op://Private/Tim'\\''s key'"
            ),
            "the path is not quoted:\n{text}"
        );
    }

    #[test]
    fn the_all_in_use_error_ends_with_the_steps_to_go_on() {
        let text = all_in_use_message(&two_in_use(), "op://Private/ProtonVPN WireGuard key");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[4..],
            [
                "",
                "Add another credential to the item in 1Password, then run",
                "  vpn-tunnel invalidate --op-path 'op://Private/ProtonVPN WireGuard key'",
                "and start this tunnel again. The cache keeps the old list of credentials until then.",
                "Or stop an existing tunnel with: vpn-tunnel down --dir <path>",
            ]
        );
    }
}

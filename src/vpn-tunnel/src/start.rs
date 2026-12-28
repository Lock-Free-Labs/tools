//! The start of a tunnel. This module selects the WireGuard key and gives it to
//! `docker compose up` through the environment of that process.

use crate::credential;
use crate::record::{self, TunnelRecord};
use crate::user_dir::UserDirectory;
use anyhow::{anyhow, bail, Context, Result};
use colored::Colorize;
use std::path::Path;

/// The variable that carries the key from this process to the compose file, and
/// from the compose file to gluetun.
const KEY_VARIABLE: &str = "WIREGUARD_PRIVATE_KEY";

/// Starts the tunnel of `dir` with a key that this function selects.
///
/// The key goes only into the environment of `docker compose up`. No file and no
/// argument holds it.
///
/// # Errors
///
/// Returns an error when the directory has no record, when no credential can be
/// selected, and when docker fails.
pub fn up(dir: &Path) -> Result<()> {
    let Some(record) = TunnelRecord::read(dir)? else {
        bail!("{} has no record of its 1Password item", dir.display());
    };
    let cache = UserDirectory::find()?.op_cache();
    let credentials = credential::read_credentials(&cache, &record.op_path)?;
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
    if let Some(note) = selection_note(&selected, dir) {
        println!("{note}");
    }
    record::record_credential_field(dir, &selected.field_label)?;

    let status = childenv::command("docker")
        .args(["compose", "up", "-d"])
        .env(KEY_VARIABLE, &selected.key)
        .current_dir(dir)
        .status()
        .context("failed to run docker compose")?;
    if !status.success() {
        bail!("docker compose exited with status {status}");
    }
    Ok(())
}

/// The line that says how `generate` came to the credential it selected.
///
/// A run that keeps the credential that the `.env` names says so. A run that
/// does not keep it names the running tunnel that holds its key. A run that
/// keeps the key of the own running tunnel, because the `.env` names no
/// credential, names that tunnel. For a run under the ordinary rule
/// ([`credential::Selection::FirstFree`]), this function returns [`None`].
///
/// The text carries no color, so a test of it does not depend on the terminal.
fn selection_note(selected: &credential::SelectedCredential, output_dir: &Path) -> Option<String> {
    match &selected.selection {
        credential::Selection::Reused => Some(format!(
            "Reused the credential that the .env in {} already names.",
            output_dir.display()
        )),
        credential::Selection::Replaced {
            named_label,
            holder,
        } => Some(format!(
            "The .env in {} names {named_label}, but the running tunnel {holder} holds its key. \
             This run selected {}.",
            output_dir.display(),
            selected.field_label
        )),
        credential::Selection::OwnTunnel { holder } => Some(format!(
            "Kept {}, because the running tunnel {holder} already holds its key.",
            selected.field_label
        )),
        credential::Selection::FirstFree => None,
    }
}

/// Builds the error text for a run in which a running tunnel holds each credential.
///
/// The text names the holder of each credential and the ways to go on.
/// The `op-cache` tool keeps the list of credentials with no expiry. Thus the text
/// names the `op-cache invalidate` command, with `op_path` quoted for a shell.
/// `op_path` is the `--op-path` value of the run. The text carries no color.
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
        "\n  op-cache invalidate {}",
        shellquote::shell_quote(op_path)
    ));
    msg.push_str(
        "\nand run vpn-tunnel generate again. op-cache keeps the old list of credentials until then.",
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
    fn a_reused_credential_says_that_the_env_names_it() {
        let note = selection_note(
            &selected("credential-2", credential::Selection::Reused),
            Path::new("./vpn"),
        );
        assert_eq!(
            note.as_deref(),
            Some("Reused the credential that the .env in ./vpn already names.")
        );
    }

    #[test]
    fn an_own_tunnel_credential_says_that_the_running_tunnel_holds_its_key() {
        let selection = credential::Selection::OwnTunnel {
            holder: "vpn-gluetun".to_string(),
        };
        let note = selection_note(&selected("credential-2", selection), Path::new("./vpn"));
        assert_eq!(
            note.as_deref(),
            Some(
                "Kept credential-2, because the running tunnel vpn-gluetun already holds its key."
            )
        );
    }

    #[test]
    fn a_first_free_credential_gets_no_note() {
        let note = selection_note(
            &selected("credential", credential::Selection::FirstFree),
            Path::new("./vpn"),
        );
        assert_eq!(note, None);
    }

    #[test]
    fn a_replaced_credential_names_the_env_the_label_the_holder_and_the_selection() {
        let selection = credential::Selection::Replaced {
            named_label: "credential".to_string(),
            holder: "a-gluetun".to_string(),
        };
        let note = selection_note(&selected("credential-2", selection), Path::new("./b"));
        assert_eq!(
            note.as_deref(),
            Some(concat!(
                "The .env in ./b names credential, but the running tunnel a-gluetun ",
                "holds its key. This run selected credential-2."
            ))
        );
    }

    #[test]
    fn the_all_in_use_error_names_the_invalidate_command_with_the_quoted_item_path() {
        let text = all_in_use_message(&two_in_use(), "op://Private/ProtonVPN WireGuard key");
        assert!(
            text.lines()
                .any(|line| line == "  op-cache invalidate 'op://Private/ProtonVPN WireGuard key'"),
            "the text names no invalidate command:\n{text}"
        );
    }

    #[test]
    fn the_all_in_use_error_quotes_a_single_quote_in_the_item_path() {
        let text = all_in_use_message(&two_in_use(), "op://Private/Tim's key");
        assert!(
            text.lines()
                .any(|line| line == "  op-cache invalidate 'op://Private/Tim'\\''s key'"),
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
                "  op-cache invalidate 'op://Private/ProtonVPN WireGuard key'",
                "and run vpn-tunnel generate again. op-cache keeps the old list of credentials until then.",
                "Or stop an existing tunnel with: vpn-tunnel down --dir <path>",
            ]
        );
    }
}

//! The start of a tunnel. This module selects the WireGuard key and gives it to
//! `docker compose up` through the environment of that process.

use crate::credential;
use crate::record::TunnelRecord;
use crate::user_dir::UserDirectory;
use anyhow::{bail, Context, Result};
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
    let selected = credentials.first().context("the item has no credential")?;

    let status = childenv::command("docker")
        .args(["compose", "up", "-d"])
        .env(KEY_VARIABLE, &selected.value)
        .current_dir(dir)
        .status()
        .context("failed to run docker compose")?;
    if !status.success() {
        bail!("docker compose exited with status {status}");
    }
    Ok(())
}

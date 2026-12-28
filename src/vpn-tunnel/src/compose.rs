//! The calls of `docker compose` in a tunnel directory.

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

/// The variable that carries the key from this process to the compose file, and
/// from the compose file to gluetun.
const KEY_VARIABLE: &str = "WIREGUARD_PRIVATE_KEY";

/// Runs `docker compose` with `args` in `dir`, on the terminal of the user.
///
/// # Errors
///
/// Returns an error when docker cannot start and when it reports a failure.
pub fn run(dir: &Path, args: &[&str]) -> Result<()> {
    run_command(command(dir, args))
}

/// Starts the services of `dir` with the WireGuard key `key`.
///
/// The key goes only into the environment of the child process. No argument
/// holds it, because each user of the computer can read the arguments of a
/// process.
///
/// # Errors
///
/// Returns an error when docker cannot start and when it reports a failure.
pub fn up(dir: &Path, key: &str) -> Result<()> {
    let mut up = command(dir, &["up", "-d"]);
    up.env(KEY_VARIABLE, key);
    run_command(up)
}

/// The command `docker compose <args>` in `dir`.
fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = childenv::command("docker");
    command.arg("compose").args(args).current_dir(dir);
    command
}

/// Runs `command` to its end.
fn run_command(mut command: Command) -> Result<()> {
    let status = command.status().context("failed to run docker compose")?;
    if !status.success() {
        bail!("docker compose exited with status {status}");
    }
    Ok(())
}

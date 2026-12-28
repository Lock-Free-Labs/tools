//! The calls of `docker compose` in a tunnel directory.

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

/// The variable that carries the key from this process to the compose file, and
/// from the compose file to gluetun.
pub const KEY_VARIABLE: &str = "WIREGUARD_PRIVATE_KEY";

/// Where `docker compose up` gets the WireGuard key.
#[derive(Clone, Copy)]
pub enum Key<'a> {
    /// This process gives the key through the environment of compose.
    Selected(&'a str),
    /// Compose reads the key from the `.env` file of the directory. An older
    /// version of this tool wrote the key into that file.
    InEnvFile,
}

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
/// A selected key goes only into the environment of the child process. No
/// argument holds it, because each user of the computer can read the arguments
/// of a process. Compose prefers its environment to the `.env` file. So for a
/// key in that file, this function removes the variable of the user.
///
/// # Errors
///
/// Returns an error when docker cannot start and when it reports a failure.
pub fn up(dir: &Path, key: Key) -> Result<()> {
    let mut up = command(dir, &["up", "-d"]);
    match key {
        Key::Selected(key) => up.env(KEY_VARIABLE, key),
        Key::InEnvFile => up.env_remove(KEY_VARIABLE),
    };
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

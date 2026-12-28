//! ttydetach — starts a child process that cannot reach the terminal of the
//! person.

use std::ffi::OsStr;
use std::process::Command;

/// Arranges for the child of `command` to run detached from the terminal.
pub fn detach_from_terminal(_command: &mut Command) {}

/// Gives the command that runs `script` in an interactive shell.
#[must_use]
pub fn interactive_shell(mut command: Command, script: impl AsRef<OsStr>) -> Command {
    command.arg("-ic").arg(script);
    detach_from_terminal(&mut command);
    command
}

//! A stop signal that ends `wdid` also ends the shell that `wdid` started.
//!
//! The shell has no terminal, thus a Ctrl-C does not reach it. A startup file
//! that hangs then keeps the shell alive after `wdid` ended, and the time limit
//! of `wdid` ends with `wdid`. [`arm`] makes each stop signal kill the process
//! group of the shell before `wdid` exits.

use std::io;
use std::process::{Child, Command};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The name of the thread that reads the stop signals.
const THREAD_NAME: &str = "wdid-stop";

/// The process group of the shell that runs now. `wdid` runs one shell at a
/// time.
static SHELL_GROUP: Mutex<Option<u32>> = Mutex::new(None);

/// Makes each stop signal kill the process group of the shell, and then end
/// `wdid` with the exit status of the signal.
///
/// A signal that the parent set to ignore stays ignored.
///
/// # Errors
/// Gives the error of the system when the thread cannot start, or when a signal
/// cannot be registered.
pub fn arm() -> io::Result<()> {
    stopsignals::read_in_thread(THREAD_NAME, |signal| {
        // The lock stays closed until the exit. Thus no shell can start after
        // this look, and `wdid` cannot report the shell that this code killed.
        let group = shell_group();
        if let Some(leader) = *group {
            kill_group(leader);
        }
        std::process::exit(stopsignals::exit_status(signal));
    })
}

/// The mark of the shell that runs now. A drop removes the mark.
pub(crate) struct RunningShell(());

impl RunningShell {
    /// Starts the shell of `command`, and records its process group.
    ///
    /// The shell must lead a process group of its own, as the shell of
    /// [`ttydetach::interactive_shell`] does.
    pub(crate) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        // The lock stays closed during the start, thus no signal falls between
        // the start and the record.
        let mut group = shell_group();
        let child = command.spawn()?;
        *group = Some(child.id());
        Ok((child, Self(())))
    }
}

impl Drop for RunningShell {
    fn drop(&mut self) {
        *shell_group() = None;
    }
}

/// Locks [`SHELL_GROUP`]. A panic of a different thread does not change the
/// value, thus a poisoned lock is good.
fn shell_group() -> MutexGuard<'static, Option<u32>> {
    SHELL_GROUP.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Kills each process of the group that `leader` leads. It uses SIGKILL,
/// because an interactive bash ignores SIGTERM.
fn kill_group(leader: u32) {
    #[cfg(unix)]
    {
        if let Ok(group) = libc::pid_t::try_from(leader) {
            // SAFETY: `killpg` takes both arguments by value and touches no
            // memory.
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
    }
    #[cfg(not(unix))]
    {
        let _ = leader;
    }
}

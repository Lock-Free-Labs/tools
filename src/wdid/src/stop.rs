//! A stop signal that ends `wdid` also ends the shell that `wdid` started.
//!
//! The shell has no terminal, thus a Ctrl-C does not reach it. A startup file
//! that hangs then keeps the shell alive after `wdid` ended, and the time limit
//! of `wdid` ends with `wdid`. [`arm`] makes each stop signal kill the process
//! group of the shell before `wdid` exits.
//!
//! The exit runs no destructor. Thus this module also owns the temporary
//! directory of each shell, and a stop signal removes it before the exit.

use std::collections::BTreeMap;
use std::io;
use std::process::Child;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tempfile::TempDir;

/// The name of the thread that reads the stop signals.
const THREAD_NAME: &str = "wdid-stop";

/// The shells that run now. The key is the process id of a shell, which is also
/// its process group. The value is the temporary directory of that shell, if it
/// has one.
type Shells = BTreeMap<u32, Option<TempDir>>;

/// The one record of the shells that run now. `wdid` runs one shell at a time,
/// but the tests of this crate start shells on many threads of one process.
static SHELLS: Mutex<Shells> = Mutex::new(BTreeMap::new());

/// Makes each stop signal kill the process group of the shell, remove its
/// temporary directory, and then end `wdid` with the exit status of the signal.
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
        let mut shells = shells();
        for &leader in shells.keys() {
            kill_group(leader);
        }
        // The exit runs no destructor, thus this drop removes each directory.
        // It comes after the kill, thus no shell reads a removed directory.
        shells.clear();
        std::process::exit(stopsignals::exit_status(signal));
    })
}

/// The record of one shell that runs now. A drop removes the record, and the
/// temporary directory of that shell.
pub(crate) struct RunningShell(u32);

impl RunningShell {
    /// Runs `start`, which starts a shell, and records the process group of the
    /// shell and the temporary directory that `start` made for it.
    ///
    /// The shell must lead a process group of its own, as the shell of
    /// [`ttydetach::interactive_shell`] does.
    ///
    /// # Errors
    /// Gives the error of `start`.
    pub(crate) fn start<E>(
        start: impl FnOnce() -> Result<(Child, Option<TempDir>), E>,
    ) -> Result<(Child, Self), E> {
        // The lock stays closed during `start`. Thus no signal falls after
        // `start` made the directory or the shell, and before the record.
        let mut shells = shells();
        let (child, directory) = start()?;
        shells.insert(child.id(), directory);
        let leader = child.id();
        Ok((child, Self(leader)))
    }
}

impl Drop for RunningShell {
    fn drop(&mut self) {
        let mut shells = shells();
        // The lock stays closed while the directory goes, thus a signal cannot
        // end `wdid` between the removal of the record and of the directory.
        drop(shells.remove(&self.0));
    }
}

/// Locks [`SHELLS`]. A panic of a different thread does not leave the map in a
/// bad state, thus a poisoned lock is good.
fn shells() -> MutexGuard<'static, Shells> {
    SHELLS.lock().unwrap_or_else(PoisonError::into_inner)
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

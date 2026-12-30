//! The parts of the reader that go around `crossterm`, on each platform.

use std::io;
#[cfg(unix)]
use std::io::IsTerminal as _;
#[cfg(unix)]
use std::os::fd::{AsFd as _, OwnedFd};
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::thread;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use rustix::event::{poll, PollFd, PollFlags, Timespec};

/// The time between two looks for a closed terminal.
#[cfg(unix)]
const LOOK_INTERVAL: Duration = Duration::from_secs(1);

/// Sees a resize that comes before `crossterm` has its handler of the signal.
///
/// A signal with no handler is lost, and `crossterm` registers its handler only at
/// its first look at the terminal. That look can block, thus it occurs on the
/// thread of the reader. This flag covers the time before it.
#[cfg(unix)]
pub(crate) struct EarlyResize {
    seen: Arc<AtomicBool>,
    /// `None` when the registration failed. The flag then sees no resize.
    handler: Option<signal_hook::SigId>,
}

#[cfg(unix)]
impl EarlyResize {
    /// Registers the flag for the signal of a resize.
    pub(crate) fn register() -> Self {
        let seen = Arc::new(AtomicBool::new(false));
        #[expect(
            clippy::disallowed_methods,
            reason = "SIGWINCH is not a stop signal, and its default action does nothing"
        )]
        let handler =
            signal_hook::flag::register(signal_hook::consts::SIGWINCH, Arc::clone(&seen)).ok();
        Self { seen, handler }
    }

    /// Removes the flag, and then tells if a resize came while it was there.
    pub(crate) fn unregister_and_take(self) -> bool {
        if let Some(handler) = self.handler {
            signal_hook::low_level::unregister(handler);
        }
        self.seen.load(Ordering::SeqCst)
    }
}

/// Sees a resize that comes before the first look at the terminal. This platform
/// has no signal of a resize, thus it sees none.
#[cfg(not(unix))]
pub(crate) struct EarlyResize;

#[cfg(not(unix))]
impl EarlyResize {
    /// Registers nothing.
    pub(crate) fn register() -> Self {
        Self
    }

    /// Gives `false`.
    #[expect(clippy::unused_self, reason = "the Unix form consumes its flag")]
    pub(crate) fn unregister_and_take(self) -> bool {
        false
    }
}

/// The terminal of `crossterm`, for the look for its close.
///
/// Open it before the first read. A terminal that is closed is no terminal for
/// `isatty`, thus a later open can pick a different file.
#[cfg(unix)]
pub(crate) struct Terminal(OwnedFd);

#[cfg(unix)]
impl Terminal {
    /// Gives the standard input when that is a terminal, and else `/dev/tty`, as
    /// `crossterm` does.
    ///
    /// # Errors
    ///
    /// Returns an error when no terminal opens.
    pub(crate) fn open() -> io::Result<Self> {
        let stdin = io::stdin();
        let terminal = if stdin.is_terminal() {
            stdin.as_fd().try_clone_to_owned()?
        } else {
            std::fs::File::options()
                .read(true)
                .write(true)
                .open("/dev/tty")?
                .into()
        };
        Ok(Self(terminal))
    }

    /// Waits until the terminal closes. It reads no byte of the terminal.
    ///
    /// Only `POLLHUP` is a close. `poll(2)` of macOS answers `POLLNVAL` for some
    /// terminals that are open. It also does not wake a wait for no event, thus
    /// the function looks again after each [`LOOK_INTERVAL`].
    ///
    /// # Errors
    ///
    /// Returns an error when nobody can tell if the terminal closed.
    pub(crate) fn wait_for_close(&self) -> io::Result<()> {
        let no_wait = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        loop {
            let mut look = [PollFd::new(&self.0, PollFlags::IN)];
            match poll(&mut look, Some(&no_wait)) {
                Ok(_) => {
                    let [seen] = &look;
                    if seen.revents().contains(PollFlags::HUP) {
                        return Ok(());
                    }
                }
                // A signal can arrive on each thread.
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
            thread::sleep(LOOK_INTERVAL);
        }
    }
}

/// The terminal of `crossterm`. This platform cannot tell if it closed, thus no
/// value of this type exists.
#[cfg(not(unix))]
pub(crate) struct Terminal(std::convert::Infallible);

#[cfg(not(unix))]
impl Terminal {
    /// Gives an error at once.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::Unsupported`].
    pub(crate) fn open() -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// No value exists, thus no call occurs.
    pub(crate) fn wait_for_close(&self) -> io::Result<()> {
        match self.0 {}
    }
}

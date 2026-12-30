//! The parts of the reader that go around `crossterm`, on each platform.

#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::sync::Arc;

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

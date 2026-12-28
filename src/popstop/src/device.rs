//! The device that a copy of popstop keeps awake (macOS only).
//!
//! [`Device`] is the one entrance to the audio device for a copy and for
//! `popstop --status`. It is the default output device of the Mac, or a double
//! of it that calls no function of Core Audio.

use std::io::{self, Write};

use crate::device_double::{self, DeviceDouble};
use crate::keepalive::Keepalive;
use crate::output::{self, AudioError};

/// The device that a copy keeps awake.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Device {
    /// The default output device of the Mac.
    #[default]
    DefaultOutput,
    /// A double, which a test gives with [`device_double::FLAG`].
    Double(DeviceDouble),
}

impl Device {
    /// Opens the device, and starts the keepalive signal on it.
    ///
    /// # Errors
    ///
    /// Returns an [`AudioError`] that names the Core Audio call that failed.
    pub fn open(self) -> Result<OpenDevice, AudioError> {
        match self {
            Self::DefaultOutput => Keepalive::start().map(OpenDevice::Playing),
            Self::Double(DeviceDouble::NeverOpens) => a_call_that_never_returns(),
            Self::Double(double) => Ok(OpenDevice::Double(double)),
        }
    }

    /// Gives the name of the device.
    ///
    /// # Errors
    ///
    /// Returns an [`AudioError`] that names the Core Audio call that failed.
    pub fn name(self) -> Result<String, AudioError> {
        match self {
            Self::DefaultOutput => output::default_output_device_name(),
            Self::Double(_) => Ok(device_double::NAME.to_owned()),
        }
    }
}

/// A device that is open.
pub enum OpenDevice {
    /// The keepalive signal plays on the default output device.
    Playing(Keepalive),
    /// A double, which plays nothing.
    Double(DeviceDouble),
}

impl OpenDevice {
    /// Gives the name of the device.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Playing(keepalive) => keepalive.device_name(),
            Self::Double(_) => device_double::NAME,
        }
    }

    /// Ramps the signal down to silence, and then closes the device.
    ///
    /// # Errors
    ///
    /// Returns an [`AudioError`] that names the Core Audio call that failed.
    pub fn stop(self) -> Result<(), AudioError> {
        match self {
            Self::Playing(keepalive) => keepalive.stop(),
            Self::Double(DeviceDouble::NeverCloses) => a_call_that_never_returns(),
            Self::Double(_) => Ok(()),
        }
    }
}

/// Models a call of Core Audio that does not return.
///
/// Such a call can hold a lock of a library, and an exit handler of that
/// library then waits for the lock. The handler of this function models that,
/// thus a process that runs its exit handlers during this call does not end.
/// The function writes [`device_double::CALL_RUNS`] when it is in that state.
fn a_call_that_never_returns() -> ! {
    // SAFETY: `atexit` keeps the address of a function that lives as long as
    // the process does.
    let _ = unsafe { libc::atexit(wait_for_ever) };
    // A write that fails has no other place to report.
    let _ = writeln!(io::stderr(), "{}", device_double::CALL_RUNS);
    wait_for_ever();
    unreachable!("a wait for ever does not end")
}

/// Waits for ever.
///
/// It uses no function of the standard library, because an exit handler runs
/// after Rust dropped the state of the thread.
extern "C" fn wait_for_ever() {
    loop {
        // SAFETY: `pause` takes nothing. It returns after a signal handler ran,
        // and the loop calls it again.
        unsafe { libc::pause() };
    }
}

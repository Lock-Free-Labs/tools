//! The device that a copy of popstop keeps awake (macOS only).
//!
//! [`Device`] is the one entrance to the audio device for a copy and for
//! `popstop --status`. It is the default output device of the Mac, or a double
//! of it that calls no function of Core Audio.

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
            Self::Double(DeviceDouble::Plays) => Ok(()),
        }
    }
}

//! The doubles of the audio device, for the tests of popstop.
//!
//! The command-line tests start the real binary. A run of the pre-commit hook
//! must not open the real audio device, because Core Audio is slow on a Mac
//! with a heavy load. Thus these tests give the binary the hidden flag
//! [`FLAG`], and the binary then calls no function of Core Audio.
//!
//! The flag has the same values on each platform, thus this module compiles on
//! each platform. `device` holds what a double does, on macOS only.

use clap::builder::PossibleValue;
use clap::ValueEnum;

/// The flag that gives popstop a double in place of the audio device. A
/// background start gives it to the copy that it makes, thus the name lives
/// here and nowhere else.
pub const FLAG: &str = "--device-double";

/// The name that each double gives as the name of its device.
pub const NAME: &str = "a double of the audio device";

/// The line that a double writes to stderr when its call that does not return
/// runs. A test waits for this line, and then it stops the copy.
pub const CALL_RUNS: &str = "popstop: a call of the double runs, and it does not return";

/// A double of the audio device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceDouble {
    /// It opens at once, plays nothing, and stops at once.
    Plays,
    /// Its open does not return, as a call of Core Audio on a Mac with a heavy
    /// load does not. While the open runs, an exit of the process that runs
    /// the exit handlers does not return either, because a handler of a library
    /// can wait for a lock that the open holds.
    NeverOpens,
    /// It opens at once and plays nothing. Its close does not return, and an
    /// exit handler waits as it does for [`DeviceDouble::NeverOpens`].
    NeverCloses,
}

impl DeviceDouble {
    /// Gives the value of [`FLAG`] that names this double.
    #[must_use]
    pub const fn flag_value(self) -> &'static str {
        match self {
            Self::Plays => "plays",
            Self::NeverOpens => "never-opens",
            Self::NeverCloses => "never-closes",
        }
    }
}

impl ValueEnum for DeviceDouble {
    fn value_variants<'a>() -> &'a [Self] {
        &[Self::Plays, Self::NeverOpens, Self::NeverCloses]
    }

    fn to_possible_value(&self) -> Option<PossibleValue> {
        Some(PossibleValue::new(self.flag_value()))
    }
}

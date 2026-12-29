//! The status of a child process that ended with an exit code.

use std::fmt;
use std::process::ExitStatus;

/// An [`ExitStatus`] that has an exit code, thus no signal stopped the child.
///
/// [`ExitCodeStatus::of`] is the one way to make a value. A message that blames
/// a hook takes this type, so it cannot blame the hook for a signal.
pub(crate) struct ExitCodeStatus(ExitStatus);

impl ExitCodeStatus {
    /// The value for `status`, or `None` when a signal stopped the child.
    pub(crate) fn of(status: ExitStatus) -> Option<Self> {
        status.code().map(|_| Self(status))
    }
}

impl fmt::Display for ExitCodeStatus {
    /// Writes the status as [`ExitStatus`] writes it.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    #[test]
    fn an_exit_code_gives_a_value_with_the_text_of_the_status() {
        let text =
            ExitCodeStatus::of(ExitStatus::from_raw(3 << 8)).map(|status| status.to_string());

        assert_eq!(text.as_deref(), Some("exit status: 3"));
    }

    #[test]
    fn a_signal_gives_no_value() {
        assert!(ExitCodeStatus::of(ExitStatus::from_raw(9)).is_none());
    }
}

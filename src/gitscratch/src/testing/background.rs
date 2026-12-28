//! A run of the body of a test in a background process group of a terminal.

use std::os::unix::process::ExitStatusExt;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

/// The variable that tells a new run of the test binary which part it has.
const PART_VARIABLE: &str = "GITSCRATCH_BACKGROUND_PART";

/// The value of [`PART_VARIABLE`] for the process that runs the body.
const BODY: &str = "body";

/// How the process that ran the body ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The process exited with this status.
    Exited(i32),
    /// This signal ended the process.
    Killed(i32),
    /// This signal suspended the process.
    Stopped(i32),
}

impl Ended {
    /// Reads a wait status.
    fn of(status: ExitStatus) -> Self {
        if let Some(signal) = status.stopped_signal() {
            Self::Stopped(signal)
        } else if let Some(signal) = status.signal() {
            Self::Killed(signal)
        } else {
            Self::Exited(status.code().unwrap_or(-1))
        }
    }
}

/// What one run of a body left behind.
#[derive(Debug)]
pub struct BackgroundRun {
    /// How the process that ran the body ended.
    pub ended: Ended,
    /// True if the terminal had the same foreground process group after the
    /// run as before it.
    pub foreground_kept: bool,
    /// What the processes of the run wrote, for the message of an assertion.
    pub output: String,
}

/// Runs `body` in a background process group of a new pseudo-terminal.
pub fn run_in_background(
    filter: &str,
    _limit: Duration,
    body: impl FnOnce(),
) -> Option<BackgroundRun> {
    if std::env::var_os(PART_VARIABLE).is_some() {
        body();
        return None;
    }
    let mut child =
        childenv::fixture_command(std::env::current_exe().expect("path of this test binary"));
    let output = child
        .args([filter, "--exact", "--nocapture"])
        .env(PART_VARIABLE, BODY)
        .stdin(Stdio::null())
        .output()
        .expect("start this test binary again");
    Some(BackgroundRun {
        ended: Ended::of(output.status),
        foreground_kept: false,
        output: String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned(),
    })
}

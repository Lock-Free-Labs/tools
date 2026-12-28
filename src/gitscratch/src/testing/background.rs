//! A run of the body of a test in a background process group of a terminal.
//!
//! A person types a command at a prompt, and the shell puts the command into a
//! process group of its own. If a program of that group asks for the terminal
//! while a different group has the foreground, the kernel or the program sends
//! SIGTTIN or SIGTTOU to the whole group, and the command of the person stops.
//! A test of a child that must not do this needs three processes:
//!
//! 1. **The test** opens a pseudo-terminal and starts the leader on it. It reads
//!    the terminal while the leader runs, and then it reads the report of the
//!    leader from that text.
//! 2. **The leader** leads a session whose controlling terminal is that
//!    pseudo-terminal, and its process group has the foreground. It stands for
//!    the shell of the person. It starts the body, and it waits for an end or a
//!    stop with `waitid`. Then it kills each process that is left in the group of
//!    the body.
//! 3. **The body** leads a process group of its own in the same session. That
//!    group is a background group, and it stands for the command of the person.
//!
//! The kernel stops no process of an orphaned process group. A group is orphaned
//! if no member has a parent in a different group of the same session. The leader
//! is such a parent, thus two processes are not sufficient.
//!
//! The standard output and the standard error of the leader and of the body are
//! the terminal. Thus the output of the run is each text that reached it.
//!
//! The leader and the body are the test binary again, on the same one test, as
//! in [`run_child_half`](super::run_child_half).

use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use super::pty::Pty;

/// The variable that tells a new run of the test binary which part it has.
const PART_VARIABLE: &str = "GITSCRATCH_BACKGROUND_PART";

/// The value of [`PART_VARIABLE`] for the process that leads the session.
const LEADER: &str = "leader";

/// The value of [`PART_VARIABLE`] for the process that runs the body.
const BODY: &str = "body";

/// The text in front of the report of the leader. libtest writes to the same
/// stream, and it writes no such text.
const REPORT: &str = "GITSCRATCH_BACKGROUND_RUN ";

/// The width of the pseudo-terminal. No part reads it.
const COLUMNS: u16 = 80;

/// A variant of [`Ended`], which takes its number.
type Variant = fn(i32) -> Ended;

/// How the process that ran the body ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The process exited with this status. A body whose assertion fails gives
    /// 101, the status of a test binary with a test that failed.
    Exited(i32),
    /// This signal ended the process. SIGALRM is the time limit of the run.
    Killed(i32),
    /// This signal suspended the process, thus it did not end.
    Stopped(i32),
}

impl Ended {
    /// Each variant with its word in the report of the leader.
    const WORDS: [(&'static str, Variant); 3] = [
        ("exited", Self::Exited),
        ("killed", Self::Killed),
        ("stopped", Self::Stopped),
    ];

    /// The word and the number of this end, as the report holds them.
    fn words(self) -> String {
        let (Self::Exited(number) | Self::Killed(number) | Self::Stopped(number)) = self;
        let (word, _) = Self::WORDS
            .iter()
            .find(|(_, variant)| variant(number) == self)
            .expect("each variant has a word");
        format!("{word} {number}")
    }

    /// The end that `word` and `number` of a report name.
    fn from_words(word: &str, number: i32) -> Option<Self> {
        let (_, variant) = Self::WORDS.iter().find(|(name, _)| *name == word)?;
        Some(variant(number))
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
    /// Each text that reached the terminal of the run, for the message of an
    /// assertion.
    pub output: String,
}

/// Runs `body` in a background process group of a new pseudo-terminal, and
/// tells how that run ended.
///
/// Call the function first in a test, and return when it gives `None`. The test
/// binary starts again two times on the test that `filter` names, and in those
/// two processes the function gives `None`.
///
/// ```ignore
/// let Some(run) = run_in_background("module::the_test", testwait::EVENT_BOUND, || {
///     start_the_child_under_test();
/// }) else {
///     return;
/// };
/// assert_eq!(run.ended, Ended::Exited(0), "{}", run.output);
/// ```
///
/// # Arguments
/// * `filter` - The full path of the test, with its module.
/// * `limit` - The time limit of the body, which only catches a hang. SIGALRM
///   ends a body that runs longer, and [`BackgroundRun::ended`] then is
///   [`Ended::Killed`]. The leader then kills the rest of the process group of
///   the body. The run does not wait for a child in a session of its own, and
///   such a child can continue. Make `limit` longer than each limit in the
///   body.
/// * `body` - The code to run. An assertion that fails in it gives
///   [`Ended::Exited`] with 101, and its message is in
///   [`BackgroundRun::output`].
///
/// # Panics
/// Panics when a process does not start, when the leader does not end in two
/// times `limit`, and when the leader gives no report, for example because
/// `filter` names no test.
pub fn run_in_background(
    filter: &str,
    limit: Duration,
    body: impl FnOnce(),
) -> Option<BackgroundRun> {
    let part = std::env::var_os(PART_VARIABLE);
    if part.as_deref().is_some_and(|part| part == BODY) {
        end_after(limit);
        body();
        return None;
    }
    if part.is_some() {
        lead(filter);
        return None;
    }

    // The body ends at its own limit first, thus the leader reports it. The
    // limit of the leader is thus longer.
    let output = Pty::open(COLUMNS).run_within(limit.saturating_mul(2), part_of(filter, LEADER));
    let output = String::from_utf8_lossy(&output.stdout).into_owned();
    let (ended, foreground_kept) = read_report(&output)
        .unwrap_or_else(|| panic!("the leader of `{filter}` gave no report:\n{output}"));
    Some(BackgroundRun {
        ended,
        foreground_kept,
        output,
    })
}

/// A command that runs the test `filter` of this test binary again, as `part`.
fn part_of(filter: &str, part: &str) -> Command {
    let mut command =
        childenv::fixture_command(std::env::current_exe().expect("path of this test binary"));
    command
        .args([filter, "--exact", "--nocapture"])
        .env(PART_VARIABLE, part);
    command
}

/// Starts the body in a background process group, waits for its end or its
/// stop, writes the report, and kills what is left of that group.
fn lead(filter: &str) {
    let terminal = File::open("/dev/tty").expect("the leader has a controlling terminal");
    let before = foreground_group(&terminal);
    let mut body = part_of(filter, BODY)
        .process_group(0)
        .spawn()
        .expect("start the body");
    let group = libc::pid_t::try_from(body.id()).expect("a process id is a pid_t");
    let ended = end_or_stop_of(group);
    let after = foreground_group(&terminal);
    println!("{REPORT}{} {}", ended.words(), before == after);

    // A body that stopped is still there, and a body that ended can leave
    // children in its group. No process of the group must outlive the run.
    // SAFETY: `killpg` takes two integers. The body leads the group, and this
    // process did not reap it yet, thus no other group has that id.
    unsafe { libc::killpg(group, libc::SIGKILL) };
    body.wait().expect("reap the body");
}

/// Reads the report of the leader out of all of the output of a run.
fn read_report(output: &str) -> Option<(Ended, bool)> {
    let (_, report) = output.split_once(REPORT)?;
    let mut words = report.lines().next()?.split(' ');
    let ended = Ended::from_words(words.next()?, words.next()?.parse().ok()?)?;
    Some((ended, words.next()?.parse().ok()?))
}

/// Waits until the child `pid` ends or stops, and tells how. The wait does not
/// reap the child, thus its id stays its own.
fn end_or_stop_of(pid: libc::pid_t) -> Ended {
    let id = libc::id_t::try_from(pid).expect("a process id is an id_t");
    let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
    loop {
        // SAFETY: `waitid` writes one `siginfo_t` through the pointer, which
        // points at storage of that type that outlives the call.
        let waited = unsafe {
            libc::waitid(
                libc::P_PID,
                id,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WSTOPPED | libc::WNOWAIT,
            )
        };
        if waited == 0 {
            break;
        }
        let error = io::Error::last_os_error();
        assert_eq!(
            error.kind(),
            io::ErrorKind::Interrupted,
            "wait for the body: {error}"
        );
    }
    // SAFETY: each byte of the storage was zero, and `waitid` succeeded, thus
    // the `siginfo_t` holds a value.
    let info = unsafe { info.assume_init() };
    // SAFETY: `waitid` filled `info` for a child, and such a `siginfo_t` holds
    // a status.
    let status = unsafe { info.si_status() };
    match info.si_code {
        libc::CLD_EXITED => Ended::Exited(status),
        libc::CLD_STOPPED => Ended::Stopped(status),
        libc::CLD_KILLED | libc::CLD_DUMPED => Ended::Killed(status),
        code => panic!("wait for the body: unknown code {code}"),
    }
}

/// The process group that has the foreground of `terminal`.
fn foreground_group(terminal: &File) -> libc::pid_t {
    // SAFETY: `tcgetpgrp` reads no memory of this process, and the descriptor is
    // open.
    let group = unsafe { libc::tcgetpgrp(terminal.as_raw_fd()) };
    assert_ne!(
        group,
        -1,
        "read the foreground group: {}",
        io::Error::last_os_error()
    );
    group
}

/// Makes SIGALRM end this process after `limit`.
fn end_after(limit: Duration) {
    let seconds = u32::try_from(limit.as_secs()).unwrap_or(u32::MAX);
    // SAFETY: `alarm` takes one integer. No code of this process handles
    // SIGALRM, thus the default action ends the process.
    unsafe { libc::alarm(seconds) };
}

//! A `swt` run that a test can signal, wait for and inspect, and the fixtures
//! that hold such a run at a known point.
//!
//! A test of an interleaving needs a fact and not a guess about time: the run is
//! inside its check, or inside one git command. [`HeldGit`] and [`release_wait`]
//! make that fact. The script announces itself with a file, then it waits for a
//! file that the test writes. [`RunningSwt`] waits for the first file with a time
//! limit. When the test ends, it stops the process group of the run, and
//! [`HeldGit`] releases a git command that it still holds.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::PipeReader;
use std::os::raw::c_int;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{swt_command, unique};
use shellquote::shell_quote;
use stopsignals::testing::start_with_dispositions;
use tempfile::TempDir;

/// Ceiling on every wait for a child `swt`, so a wedged run fails the test
/// instead of parking the suite.
const DEADLINE: Duration = testwait::EVENT_BOUND;

/// How often a wait re-checks. Short enough to keep the interval between "the
/// check has started" and the signal small, long enough not to spin a core.
pub const POLL: Duration = Duration::from_millis(10);

/// A stack size in bytes, 2^56, that no address space holds. A `swt` that gets
/// it in `RUST_MIN_STACK` cannot start a thread.
const UNMAPPABLE_STACK_BYTES: &str = "72057594037927936";

/// How long a fixture script sleeps between two looks for its release file.
const RELEASE_POLL: Duration = Duration::from_millis(100);

/// How many polls a fixture script makes before it stops waiting for its
/// release file. A script that stops first lets the run continue before the test
/// expects it. The script thus waits longer than all of the waits of a test
/// together, each of which ends at [`DEADLINE`].
const RELEASE_POLLS: u128 = testwait::PARTNER_LIFE.as_millis() / RELEASE_POLL.as_millis();

/// The shell lines of a bounded wait: they return when `release` exists, or
/// when [`RELEASE_POLLS`] polls have passed.
pub fn release_wait(release: &Path) -> String {
    let release = shell_quote(&release.to_string_lossy());
    let poll = RELEASE_POLL.as_secs_f64();
    format!(
        "i=0\n\
         while [ ! -f {release} ] && [ \"$i\" -lt {RELEASE_POLLS} ]; do sleep {poll}; i=$((i + 1)); done\n"
    )
}

/// A private directory for one test's markers, counters and logs.
///
/// Deliberately not [`super::TestRepo::siblings`]: that is where anything `swt` leaves
/// behind would land, and these tests assert on exactly what is sitting there.
pub fn scratch() -> TempDir {
    tempfile::Builder::new()
        .prefix("swt-run-")
        .tempdir()
        .expect("scratch temp dir")
}

/// The absolute path of the real git.
///
/// A shim that shadows git on `PATH` hands over to this path. The shim is not on
/// the `PATH` of this process, so it cannot find itself here.
pub fn real_git() -> String {
    let resolved = childenv::fixture_command("sh")
        .arg("-c")
        .arg("command -v git")
        .output()
        .expect("could not look for git");
    assert!(resolved.status.success(), "could not resolve the real git");
    String::from_utf8_lossy(&resolved.stdout).trim().to_string()
}

/// A PATH-shadowing `git` that holds one command of a `swt` run open.
///
/// Each command that `swt` gives to git takes some milliseconds, so timing an
/// event into one of them with a sleep is a coin flip, and a flaky test for a
/// flaky bug proves nothing. The held command is thus its own synchronization
/// point: it touches a sentinel the test waits on, then holds until the test
/// releases it, and only then hands over to the real git. What the test does
/// between the two lands inside the command, whatever the load on the machine.
/// Every other git invocation is passed straight through, so nothing else about
/// the run changes.
pub struct HeldGit {
    /// Directory to prepend to PATH.
    pub dir: PathBuf,
    /// File the shim creates the moment the held command runs.
    pub sentinel: PathBuf,
    /// File that lets the held command go on to the real git.
    release: PathBuf,
}

impl HeldGit {
    /// Materializes a shim inside `scratch` that holds each git command whose
    /// first two arguments are `command`.
    pub fn before(scratch: &Path, command: [&str; 2]) -> Self {
        Self::around(scratch, command, "", "")
    }

    /// The same shim, with shell lines of the test around the hold.
    ///
    /// `on_hold` runs before the sentinel appears, and `on_release` runs after
    /// the test releases the command and before the real git starts. Each one is
    /// empty, or shell lines that end with a newline.
    pub fn around(scratch: &Path, command: [&str; 2], on_hold: &str, on_release: &str) -> Self {
        let dir = scratch.join(unique("git-shim"));
        fs::create_dir_all(&dir).expect("shim directory");
        let sentinel = dir.join("held");
        let release = dir.join("release");
        let [first, second] = command.map(shell_quote);
        gitscratch::testing::executable::write_executable(
            dir.join("git"),
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = {first} ] && [ \"$2\" = {second} ]; then\n\
                 {on_hold}\
                 : > {sentinel}\n\
                 {wait}\
                 {on_release}\
                 fi\n\
                 exec {real_git} \"$@\"\n",
                sentinel = shell_quote(&sentinel.to_string_lossy()),
                wait = release_wait(&release),
                real_git = shell_quote(&real_git()),
            ),
        )
        .expect("shim script");

        Self {
            dir,
            sentinel,
            release,
        }
    }

    /// Lets the held command go on to the real git.
    pub fn release(&self) {
        fs::write(&self.release, "").expect("release file");
    }
}

/// Releases the shim when the test ends, also when it panics.
///
/// `swt` runs its teardown git in a process group of its own (the `shielded`
/// flag in `src/swt/src/git.rs`), so the group kill in `RunningSwt::drop` does
/// not reach the shim. A test that panics before it releases the shim thus
/// releases it here. The shim then does not wait until [`RELEASE_POLLS`] runs
/// out.
impl Drop for HeldGit {
    fn drop(&mut self) {
        let _ = fs::write(&self.release, "");
    }
}

/// A `swt` run that can be signalled and then inspected.
///
/// It runs in a process group of its own so the cleanup below can stop the check
/// that it left — the stalled check outlives the run by design, since these
/// tests deliberately do not signal it.
pub struct RunningSwt {
    /// The `swt` process, and the leader of its process group.
    child: Child,
    /// File the run's stderr is being written to. A file rather than a pipe: the
    /// run has to be signalled *while* it is producing output, and nobody is
    /// draining a pipe in the meantime.
    log: PathBuf,
    /// Keeps the log alive for as long as the run is inspectable.
    _logs: TempDir,
}

impl RunningSwt {
    /// Spawns `swt` in `cwd`, optionally with `shim` prepended to its PATH.
    pub fn spawn(cwd: &Path, args: &[&str], shim: Option<&Path>) -> Self {
        let path = shim.map(|dir| {
            let mut path = OsString::from(dir);
            path.push(":");
            path.push(std::env::var_os("PATH").unwrap_or_default());
            path
        });
        Self::start(cwd, args, path.as_deref(), &[], &[])
    }

    /// Spawns `swt` in `cwd` with `path` as its whole PATH.
    pub fn spawn_with_path(cwd: &Path, args: &[&str], path: &OsStr) -> Self {
        Self::start(cwd, args, Some(path), &[], &[])
    }

    /// Spawns `swt` in `cwd` with each signal in `ignored` set to SIG_IGN, as
    /// `nohup` does for SIGHUP.
    pub fn spawn_ignoring(cwd: &Path, args: &[&str], ignored: &[c_int]) -> Self {
        Self::start(cwd, args, None, ignored, &[])
    }

    /// Spawns `swt` in `cwd` so that each start of a thread in it fails.
    pub fn spawn_without_threads(cwd: &Path, args: &[&str]) -> Self {
        let envs = [("RUST_MIN_STACK", UNMAPPABLE_STACK_BYTES)];
        Self::start(cwd, args, None, &[], &envs)
    }

    /// Spawns `swt` in `cwd` with a pipe as its stderr, and returns the reader
    /// of the pipe. After a test drops the reader, each write of the run to
    /// stderr fails, as after a closed terminal. [`Self::stderr_text`] is empty
    /// for such a run.
    pub fn spawn_with_stderr_pipe(cwd: &Path, args: &[&str]) -> (Self, PipeReader) {
        let (reader, writer) = std::io::pipe().expect("stderr pipe");
        let run = Self::start_with_stderr(cwd, args, None, &[], &[], Some(Stdio::from(writer)));
        (run, reader)
    }

    /// The constructor of each `spawn` function that keeps the stderr of the run
    /// in the log.
    fn start(
        cwd: &Path,
        args: &[&str],
        path: Option<&OsStr>,
        ignored: &[c_int],
        envs: &[(&str, &str)],
    ) -> Self {
        Self::start_with_stderr(cwd, args, path, ignored, envs, None)
    }

    /// The one constructor behind each `spawn` function. With no `stderr`, the
    /// run writes it to the log.
    fn start_with_stderr(
        cwd: &Path,
        args: &[&str],
        path: Option<&OsStr>,
        ignored: &[c_int],
        envs: &[(&str, &str)],
        stderr: Option<Stdio>,
    ) -> Self {
        let logs = scratch();
        let log = logs.path().join("stderr");
        let stderr = stderr.unwrap_or_else(|| Stdio::from(File::create(&log).expect("stderr log")));

        let mut command = swt_command(cwd);
        command
            .args(args)
            .envs(envs.iter().copied())
            .stdout(Stdio::null())
            .stderr(stderr);
        if let Some(path) = path {
            command.env("PATH", path);
        }
        // Its own process group: a signal aimed at the run can then never reach
        // the test runner, and the cleanup in `Drop` can name the whole group.
        command.process_group(0);

        // Every assertion here is stated against the *default* disposition, so
        // each run has to start from it. A shell sets SIGINT and SIGQUIT to
        // ignore for a background job, and a disposition of "ignore" survives
        // `exec` — so a suite run in the background would otherwise hand `swt` a
        // SIGINT it can never feel, and the test would measure the harness
        // instead of the tool. `nohup` and some job managers start a child with
        // SIGHUP set to ignore. That disposition also survives `exec`.
        start_with_dispositions(&mut command, ignored);

        Self {
            child: command.spawn().expect("spawn swt"),
            log,
            _logs: logs,
        }
    }

    /// The run's pid, which is also its process group id.
    fn pid(&self) -> i32 {
        i32::try_from(self.child.id()).expect("a pid fits in an i32")
    }

    /// Sends `signal` to the `swt` process alone — never to its group, so the
    /// green check it is blocked on keeps running and cannot end the run for it.
    pub fn signal(&self, signal: c_int) {
        // SAFETY: `kill` is a plain syscall with no memory safety implications;
        // the pid is this test's own child, which has not been reaped yet.
        let sent = unsafe { libc::kill(self.pid(), signal) };
        assert_eq!(sent, 0, "could not signal swt: {}", last_os_error());
    }

    /// Polls until `path` exists, failing fast if the run ends first.
    pub fn wait_for(&mut self, path: &Path, what: &str) {
        let deadline = Instant::now() + DEADLINE;
        while !path.exists() {
            if let Some(status) = self.child.try_wait().expect("poll swt") {
                panic!(
                    "swt exited ({status:?}) before {what}:\n{}",
                    self.stderr_text()
                );
            }
            assert!(
                Instant::now() < deadline,
                "timed out after {DEADLINE:?} waiting for {what}:\n{}",
                self.stderr_text()
            );
            thread::sleep(POLL);
        }
    }

    /// Polls until the stderr of the run holds `text`, failing fast if the run
    /// ends first.
    pub fn wait_for_stderr(&mut self, text: &str) {
        let deadline = Instant::now() + DEADLINE;
        while !self.stderr_text().contains(text) {
            if let Some(status) = self.child.try_wait().expect("poll swt") {
                panic!(
                    "swt exited ({status:?}) with no {text:?} on stderr:\n{}",
                    self.stderr_text()
                );
            }
            assert!(
                Instant::now() < deadline,
                "timed out after {DEADLINE:?} waiting for {text:?} on stderr:\n{}",
                self.stderr_text()
            );
            thread::sleep(POLL);
        }
    }

    /// Polls until `condition` is true or the run ends, whichever comes first.
    ///
    /// Unlike [`Self::wait_for`], an end of the run is an answer here and not a
    /// failure. `what` names the condition for the message of a timeout.
    pub fn wait_until_ended_or(&mut self, what: &str, mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + DEADLINE;
        while !self.has_ended() && !condition() {
            assert!(
                Instant::now() < deadline,
                "timed out after {DEADLINE:?} waiting for {what}:\n{}",
                self.stderr_text()
            );
            thread::sleep(POLL);
        }
    }

    /// Whether the run has ended.
    pub fn has_ended(&mut self) -> bool {
        self.child.try_wait().expect("poll swt").is_some()
    }

    /// Waits for the run to end, failing the test rather than parking the suite.
    pub fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + DEADLINE;
        loop {
            if let Some(status) = self.child.try_wait().expect("poll swt") {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "swt did not exit within {DEADLINE:?}:\n{}",
                self.stderr_text()
            );
            thread::sleep(POLL);
        }
    }

    /// Everything the run has written to stderr so far, for failure messages.
    pub fn stderr_text(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }
}

impl Drop for RunningSwt {
    /// Never leaves a stalled check behind, whatever went wrong above. The whole
    /// group goes, because the check `swt` was blocked on is deliberately not
    /// signalled by the tests themselves. The teardown git of `swt` is not in this
    /// group, and the drop of [`HeldGit`] releases a shim that holds it.
    fn drop(&mut self) {
        // SAFETY: `kill` is a plain syscall with no memory safety implications.
        // A negative pid names the process group this run leads; the group id
        // stays reserved for as long as any member of it is alive, so this
        // cannot reach a group that has since been recycled.
        unsafe { libc::kill(-self.pid(), libc::SIGKILL) };
        let _ = self.child.wait();
    }
}

/// The reason the last libc call failed, for a message worth reading.
fn last_os_error() -> String {
    std::io::Error::last_os_error().to_string()
}

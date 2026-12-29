//! The helpers that the end-to-end tests of `wb` share.
//!
//! Each test gives its processes a name that no other test uses: a copy of the
//! test binary, or of `wb`, in a temporary directory of `CARGO_TARGET_TMPDIR`.
//! A process gets its name from the file that it runs, thus the copy names the
//! process.
//!
//! A busy process is the test binary, run with the ignored test
//! [`helper_busy`]. A test that measures no CPU use runs [`helper_idle`],
//! which uses no CPU. Each helper stops at its deadline, or at the end of file
//! on its standard input. When a test fails and drops its pipe, each helper
//! thus stops.

use std::env;
use std::ffi::c_int;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::mem::{self, MaybeUninit};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{self, Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use stopsignals::testing::start_with_dispositions;

/// The path of the `wb` binary that cargo built for these tests.
pub const BIN: &str = env!("CARGO_BIN_EXE_wb");

/// The directory that cargo gives integration tests for temporary files.
pub const TARGET_TMPDIR: &str = env!("CARGO_TARGET_TMPDIR");

/// The variable that makes this test binary act as a helper. A helper test
/// that runs with no such variable does nothing.
pub const HELPER_VARIABLE: &str = "WB_TEST_HELPER";

/// The variable that gives the deadline of a helper, in milliseconds.
pub const DEADLINE_VARIABLE: &str = "WB_TEST_DEADLINE_MS";

/// The name of the helper test that keeps one core busy.
pub const BUSY_HELPER: &str = "support::helper_busy";

/// The name of the helper test that only waits. A test that does not
/// measure CPU use runs it, so that the test run keeps no core busy.
pub const IDLE_HELPER: &str = "support::helper_idle";

/// The deadline of a helper when a test gives none. Each helper also stops
/// at the end of file on its standard input, which comes first in a test
/// that passes. The deadline is longer than the waits of one test together, so
/// a helper does not end while a test waits for an event of it.
pub const DEFAULT_HELPER_DEADLINE: Duration = Duration::from_secs(600);

/// The count of each name that this process made, so that two names of one
/// test process differ.
static NAMES_MADE: AtomicU32 = AtomicU32::new(0);

/// Makes a name that no other test uses: `w`, the pid of this test process,
/// a count, and the low bits of the clock, in hexadecimal.
///
/// The name has 13 bytes, or 15 bytes when `full_short_name` is true. A
/// short name of 15 bytes is the length at which the kernel cuts it.
pub fn unique_name(full_short_name: bool) -> String {
    let count = NAMES_MADE.fetch_add(1, Ordering::Relaxed) & 0xfff;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    let pid = process::id() & 0xf_ffff;
    if full_short_name {
        format!("w{pid:05x}{count:03x}{:06x}", nanos & 0xff_ffff)
    } else {
        format!("w{pid:05x}{count:03x}{:04x}", nanos & 0xffff)
    }
}

/// Makes a temporary directory of its own for one test.
pub fn test_directory() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("wb-test-")
        .tempdir_in(TARGET_TMPDIR)
        .expect("a temporary directory in CARGO_TARGET_TMPDIR")
}

/// The argument that makes a copy of this test binary, and a copy of `wb`,
/// print its help and exit 0.
const HELP: &str = "--help";

/// What [`Watched::report`] gives for a stream that the test did not keep.
const NOT_KEPT: &str = "the test did not keep it";

/// Puts a copy of the program `source` with the file name `name` into
/// `directory`, and runs the copy one time to its end.
///
/// The copy and its first run keep two faults of macOS away from the tests
/// (issue #903 and issue #906):
///
/// - **A hard link in place of the copy.** When processes run one file through
///   different hard links at the same time, `syspolicyd` sometimes ends one of
///   them with `SIGKILL` at its start. Its log then shows `Terminating process
///   due to Malware rejection`, and frequently errno 2 for the file. The fault
///   is more frequent when a test deletes its link at that time.
/// - **No first run.** `syspolicyd` scans a new program file at its first run,
///   and it holds the process until the scan ends. A test that kills this
///   process and deletes the file in that time can crash `syspolicyd`. Each
///   process that then waits for a scan never starts.
///
/// Call this function before the start of a `wb` that limits `name`, because
/// that `wb` also limits the first run. On APFS, the copy shares the blocks of
/// `source`, thus it writes almost nothing to the disk.
///
/// # Panics
///
/// Panics when the first run does not exit with 0 within [`EVENT_TIMEOUT`]. The
/// message holds [`Watched::report`].
pub fn copy_program(directory: &Path, name: &str, source: &Path) -> PathBuf {
    let target = directory.join(name);
    fs::copy(source, &target).expect("copy the program");
    let mut first_run = childenv::fixture_command(&target);
    first_run.arg(HELP).stdout(Stdio::null());
    let errors = directory.join(format!("{name}.first-run.stderr"));
    let first_run = Watched::start_keeping_errors(first_run, errors);
    let events = first_run.events_to_the_end();
    assert!(
        matches!(events.last(), Some(Event::Ended(Some(status))) if status.success()),
        "the first run of {} failed\n{}",
        target.display(),
        first_run.report(&events, &[])
    );
    target
}

/// Puts a copy of this test binary with the file name `name` into
/// `directory`.
pub fn copy_this_binary(directory: &Path, name: &str) -> PathBuf {
    copy_program(
        directory,
        name,
        &env::current_exe().expect("the path of this test binary"),
    )
}

/// Gives the arguments that make a copy of this test binary run the helper
/// test `helper`, and no other test.
pub fn helper_arguments(helper: &str) -> [&str; 5] {
    ["--exact", helper, "--ignored", "--test-threads=1", "-q"]
}

/// Makes the command that runs the helper test `helper` from `program`, a
/// copy of this test binary.
pub fn helper_command(program: &Path, helper: &str) -> Command {
    let mut command = childenv::fixture_command(program);
    command
        .args(helper_arguments(helper))
        .env(HELPER_VARIABLE, "1");
    command
}

/// Gives the deadline of a helper from its environment.
pub fn helper_deadline() -> Instant {
    let millis = env::var(DEADLINE_VARIABLE)
        .ok()
        .and_then(|text| text.parse().ok())
        .map_or(DEFAULT_HELPER_DEADLINE, Duration::from_millis);
    Instant::now() + millis
}

/// Waits until standard input reaches its end, or until `deadline`.
pub fn wait_for_end_of_input(deadline: Instant) {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        let _ = sender.send(());
    });
    let _ = receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()));
}

/// The helper that keeps one core busy until its deadline, or until its
/// standard input reaches its end.
#[test]
#[ignore = "the end-to-end tests start this helper in a child process"]
pub fn helper_busy() {
    if env::var_os(HELPER_VARIABLE).is_none() {
        return;
    }
    let deadline = helper_deadline();
    thread::spawn(|| {
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        process::exit(0);
    });
    let mut spins = 0_u64;
    while Instant::now() < deadline {
        spins = std::hint::black_box(spins.wrapping_add(1));
    }
}

/// The helper that uses no CPU until its deadline, or until its standard
/// input reaches its end.
#[test]
#[ignore = "the end-to-end tests start this helper in a child process"]
pub fn helper_idle() {
    if env::var_os(HELPER_VARIABLE).is_none() {
        return;
    }
    wait_for_end_of_input(helper_deadline());
}

/// A child process of a test. A drop ends and reaps it, so a test that fails
/// leaves no process.
pub struct Running {
    /// The child.
    pub child: Child,
    /// The pipe to its standard input. A drop closes it.
    pub input: Option<ChildStdin>,
    /// Whether a wait reaped the child.
    pub reaped: bool,
}

/// Describes `child` for the message of a failed test: that it is alive, or its
/// exit code or the signal that ended it.
pub fn state_of(child: &mut Child) -> String {
    let pid = child.id();
    match child.try_wait() {
        Ok(None) => format!("pid {pid} is alive"),
        Ok(Some(status)) => format!("pid {pid} ended with {status}"),
        Err(error) => format!("the wait for pid {pid} failed: {error}"),
    }
}

impl Running {
    /// Starts `command` with a pipe to its standard input.
    pub fn start(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .spawn()
            .expect("start the child");
        let input = child.stdin.take();
        Self {
            child,
            input,
            reaped: false,
        }
    }

    /// Gives the process ID of the child.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Gives the process ID as the kernel calls take it.
    pub fn raw_pid(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.pid()).expect("a process ID fits in pid_t")
    }

    /// Gives [`state_of`] the child. The read reaps a child that ended, thus a
    /// drop then sends no signal to its process ID.
    pub fn state(&mut self) -> String {
        let state = state_of(&mut self.child);
        self.reaped |= matches!(self.child.try_wait(), Ok(Some(_)));
        state
    }

    /// Takes the standard output of the child.
    pub fn take_stdout(&mut self) -> ChildStdout {
        self.child.stdout.take().expect("the child has a pipe")
    }

    /// Stops the child with `SIGSTOP`, and waits until the kernel reports the
    /// stop.
    pub fn stop(&mut self) {
        // SAFETY: the child is not reaped, so its process ID is its own.
        let sent = unsafe { libc::kill(self.raw_pid(), libc::SIGSTOP) };
        assert_eq!(sent, 0, "send SIGSTOP: {}", io::Error::last_os_error());
        let mut status = 0;
        // SAFETY: `status` is valid for writes, and wait4 accepts a null rusage.
        let waited = unsafe {
            libc::wait4(
                self.raw_pid(),
                &raw mut status,
                libc::WUNTRACED,
                std::ptr::null_mut(),
            )
        };
        assert_eq!(waited, self.raw_pid(), "wait4 reports the stop");
        assert!(libc::WIFSTOPPED(status), "the child is stopped");
    }

    /// Continues the child with `SIGCONT`.
    pub fn continue_child(&self) {
        // SAFETY: the child is not reaped, so its process ID is its own.
        unsafe { libc::kill(self.raw_pid(), libc::SIGCONT) };
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.reaped {
            return;
        }
        drop(self.input.take());
        self.continue_child();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Converts a `timeval` of a `rusage` to a duration.
pub fn time_of(value: libc::timeval) -> Duration {
    let seconds = u64::try_from(value.tv_sec).expect("a time after zero");
    let micros = u64::try_from(value.tv_usec).expect("a time after zero");
    Duration::from_secs(seconds) + Duration::from_micros(micros)
}

/// Starts a busy process from `program`, a copy of this test binary, that
/// stops at `deadline` or at the end of its standard input.
pub fn start_busy(program: &Path, deadline: Duration) -> Running {
    start_helper(program, BUSY_HELPER, deadline)
}

/// Starts a process from `program`, a copy of this test binary, that uses no
/// CPU and stops at the end of its standard input.
pub fn start_idle(program: &Path) -> Running {
    start_helper(program, IDLE_HELPER, DEFAULT_HELPER_DEADLINE)
}

/// Starts the helper test `helper` from `program`, a copy of this test
/// binary, with the deadline `deadline`.
pub fn start_helper(program: &Path, helper: &str, deadline: Duration) -> Running {
    let mut command = helper_command(program, helper);
    command
        .env(DEADLINE_VARIABLE, deadline.as_millis().to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Running::start(command)
}

/// The time that a test waits for an event of a child. A loaded machine can
/// delay one.
pub const EVENT_TIMEOUT: Duration = testwait::EVENT_BOUND;

/// What the wait of a child reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The child stopped.
    Stopped,
    /// The child continued.
    ///
    /// On macOS, a `SIGCONT` does not wake a `waitpid` that sleeps. The wait
    /// sees the continue only when a different child of the test process
    /// changes state, and the next stop of the child clears it. Thus a test
    /// must not wait for this event of a child that `wb` stops again. Two
    /// stops prove the continue between them.
    Continued,
    /// The child ended, with the status that the wait gave: its exit code, or
    /// the signal that ended it. It is `None` when the wait itself failed.
    Ended(Option<ExitStatus>),
}

/// A child process of a test, with a thread that waits on it.
///
/// The thread reports each stop, each continue, and the end, and it never
/// continues the child. A drop continues and kills a child that did not end.
pub struct Watched {
    /// The process ID.
    pub pid: libc::pid_t,
    /// The pipe to the standard input. A drop closes it.
    pub input: Option<ChildStdin>,
    /// The events of the wait, in order.
    pub events: Receiver<Event>,
    /// The lines of the standard output, when the command gave a pipe.
    pub lines: Option<Receiver<String>>,
    /// The file that holds the standard error, when the test keeps it.
    pub errors: Option<PathBuf>,
    /// Whether the wait reaped the child.
    pub ended: Arc<AtomicBool>,
    /// The thread that waits on the child.
    pub waiter: Option<JoinHandle<()>>,
}

impl Watched {
    /// Starts `command` with a pipe to its standard input, and with each stop
    /// signal at its default action.
    pub fn start(command: Command) -> Self {
        Self::start_ignoring(command, &[])
    }

    /// Starts `command` as [`Watched::start`] does, and keeps its standard
    /// error in the new file `errors`. [`Watched::report`] shows that text.
    ///
    /// The standard error goes to a file and not to a pipe. A file is complete
    /// when the child ends. On macOS, a child that a different thread starts at
    /// the same time can inherit the write end of a pipe, and the end of the
    /// pipe then comes only when that child ends too.
    pub fn start_keeping_errors(mut command: Command, errors: PathBuf) -> Self {
        let file = File::create_new(&errors).expect("create the file of the standard error");
        command.stderr(file);
        let mut child = Self::start(command);
        child.errors = Some(errors);
        child
    }

    /// Starts `command` as [`Watched::start`] does, but with each signal of
    /// `ignored` set to ignore. An `ignored` of `SIGHUP` models `nohup`.
    ///
    /// An ignored signal stays ignored after `exec`, and `wb` does not register
    /// it. Thus each start states the dispositions, and a test run under
    /// `nohup` or in the background of a shell gives the same result.
    pub fn start_ignoring(mut command: Command, ignored: &[c_int]) -> Self {
        start_with_dispositions(&mut command, ignored);
        let mut child = command
            .stdin(Stdio::piped())
            .spawn()
            .expect("start the child");
        let pid = libc::pid_t::try_from(child.id()).expect("a process ID fits in pid_t");
        let input = child.stdin.take();
        let lines = child.stdout.take().map(|stdout| {
            let (sender, lines) = mpsc::channel();
            thread::spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            });
            lines
        });
        // The wait thread reaps the child. A drop of `Child` reaps nothing.
        drop(child);
        let (sender, events) = mpsc::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let reaped = Arc::clone(&ended);
        let waiter = thread::spawn(move || loop {
            let mut status = 0;
            // SAFETY: `status` is valid for writes, and this thread is the one
            // reaper of the child.
            let waited =
                unsafe { libc::waitpid(pid, &raw mut status, libc::WUNTRACED | libc::WCONTINUED) };
            let event = if waited == -1 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                Event::Ended(None)
            } else if libc::WIFSTOPPED(status) {
                Event::Stopped
            } else if libc::WIFCONTINUED(status) {
                Event::Continued
            } else {
                Event::Ended(Some(ExitStatus::from_raw(status)))
            };
            if matches!(event, Event::Ended(_)) {
                reaped.store(true, Ordering::SeqCst);
                let _ = sender.send(event);
                return;
            }
            let _ = sender.send(event);
        });
        Self {
            pid,
            input,
            events,
            lines,
            errors: None,
            ended,
            waiter: Some(waiter),
        }
    }

    /// Waits for the first event that is `wanted`, and gives each event
    /// before it.
    ///
    /// # Panics
    ///
    /// Panics when no such event comes within [`EVENT_TIMEOUT`], or when the
    /// child ends first.
    pub fn wait_for(&self, wanted: Event) -> Vec<Event> {
        let deadline = Instant::now() + EVENT_TIMEOUT;
        let mut before = Vec::new();
        loop {
            let event = match self
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => {
                    panic!(
                        "no {wanted:?} of pid {} within {EVENT_TIMEOUT:?}: {before:?}",
                        self.pid
                    )
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("pid {} gave no {wanted:?}: {before:?}", self.pid)
                }
            };
            let matched = match (wanted, event) {
                (Event::Ended(_), Event::Ended(_)) => true,
                _ => wanted == event,
            };
            if matched {
                if let Event::Ended(_) = event {
                    before.push(event);
                }
                return before;
            }
            before.push(event);
            if let Event::Ended(_) = event {
                panic!("pid {} ended before {wanted:?}: {before:?}", self.pid);
            }
        }
    }

    /// Waits until the child ends, and gives its exit code. It gives `None`
    /// when a signal ended the child.
    pub fn wait_for_end(&self) -> Option<i32> {
        match self.wait_for(Event::Ended(None)).last() {
            Some(Event::Ended(status)) => status.and_then(|status| status.code()),
            _ => None,
        }
    }

    /// Gives each event that arrived and that no wait read yet.
    pub fn pending_events(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Sends `signal` to the child.
    pub fn signal(&self, signal: c_int) {
        assert!(!self.ended.load(Ordering::SeqCst), "pid {} ended", self.pid);
        // SAFETY: the wait thread did not reap the child, so its process ID is
        // still its own.
        let sent = unsafe { libc::kill(self.pid, signal) };
        assert_eq!(sent, 0, "send {signal}: {}", io::Error::last_os_error());
    }

    /// Tells whether the kernel shows the child as stopped.
    pub fn is_stopped(&self) -> bool {
        let size =
            c_int::try_from(mem::size_of::<libc::proc_bsdshortinfo>()).expect("a small structure");
        let mut info = MaybeUninit::<libc::proc_bsdshortinfo>::zeroed();
        // SAFETY: the call writes at most `size` bytes into `info`.
        let filled = unsafe {
            libc::proc_pidinfo(
                self.pid,
                libc::PROC_PIDT_SHORTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            )
        };
        assert_eq!(filled, size, "read the state of pid {}", self.pid);
        // SAFETY: the call filled the whole structure, which holds only
        // integers and arrays of `c_char`.
        let info = unsafe { info.assume_init() };
        info.pbsi_status == libc::SSTOP
    }

    /// Gives the first line of the standard output that starts with
    /// `prefix`, without the prefix.
    ///
    /// # Panics
    ///
    /// Panics when no such line comes within `timeout`, or when the child ends
    /// first. The message holds [`Watched::report`].
    pub fn line_with(&self, prefix: &str, timeout: Duration) -> String {
        let lines = self.lines.as_ref().expect("the child has a pipe");
        let deadline = Instant::now() + timeout;
        let mut others = Vec::new();
        loop {
            match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(line) => match line.strip_prefix(prefix) {
                    Some(rest) => return rest.to_owned(),
                    None => others.push(line),
                },
                Err(error) => {
                    let events = match error {
                        RecvTimeoutError::Disconnected => self.events_to_the_end(),
                        RecvTimeoutError::Timeout => self.pending_events(),
                    };
                    panic!(
                        "no line {prefix:?} of pid {}: {error}\n{}",
                        self.pid,
                        self.report(&events, &others)
                    )
                }
            }
        }
    }

    /// Gives each event that no wait read yet, up to the end of the child. The
    /// output of a child closes a short time before the wait reports its end,
    /// thus this function waits for that end.
    fn events_to_the_end(&self) -> Vec<Event> {
        let deadline = Instant::now() + EVENT_TIMEOUT;
        let mut events = Vec::new();
        while !matches!(events.last(), Some(Event::Ended(_))) {
            let Ok(event) = self
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            else {
                break;
            };
            events.push(event);
        }
        events
    }

    /// Describes the child for the message of a failed test: how it ended, its
    /// events `events`, the lines `output` of its standard output, and its
    /// standard error. It says so when the test did not keep one of the two.
    fn report(&self, events: &[Event], output: &[String]) -> String {
        let end = match events.last() {
            Some(Event::Ended(Some(status))) => format!("it ended with {status}"),
            Some(Event::Ended(None)) => "it ended, and the wait for it failed".to_owned(),
            _ => "it did not end".to_owned(),
        };
        let output = match &self.lines {
            Some(_) => format!("{output:?}"),
            None => NOT_KEPT.to_owned(),
        };
        let errors = match &self.errors {
            Some(file) => fs::read(file).map_or_else(
                |error| format!("cannot read {}: {error}", file.display()),
                |bytes| String::from_utf8_lossy(&bytes).into_owned(),
            ),
            None => NOT_KEPT.to_owned(),
        };
        format!("{end}\nevents: {events:?}\nstandard output: {output}\nstandard error: {errors}")
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        drop(self.input.take());
        if !self.ended.load(Ordering::SeqCst) {
            // SAFETY: the wait thread did not reap the child, so its process
            // ID is still its own.
            unsafe {
                libc::kill(self.pid, libc::SIGCONT);
                libc::kill(self.pid, libc::SIGKILL);
            }
        }
        if let Some(waiter) = self.waiter.take() {
            let _ = waiter.join();
        }
    }
}

/// Gives the run files in `state_dir`, in the order of their names.
pub fn run_files(state_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(state_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    files.sort();
    files
}

/// Gives the pid of `child` as the type of the run file.
pub fn pid_of(child: &Watched) -> u32 {
    u32::try_from(child.pid).expect("a process ID is not negative")
}

/// Gives the process IDs of the children of `pid`, in no particular order.
///
/// It reads the process list through the `wb` library, the same way `wb`
/// does.
pub fn children_of(pid: u32) -> Vec<u32> {
    let mut kernel = wb::macos::MacKernel::new().expect("open the kernel reader");
    let snapshot = wb::scan::Kernel::snapshot(&mut kernel).expect("read the process list");
    snapshot
        .rows()
        .filter(|row| row.ppid == pid)
        .map(|row| row.pid)
        .collect()
}

/// Makes an orphaned run from the live `wb`: it kills `wb` and each child of
/// `wb`, so that no process resumes the processes that `wb` stopped.
///
/// The steps run in this order:
///
/// 1. Stop `wb` and wait for the stop. A stopped `wb` cannot start a new
///    guardian after the test kills the old one.
/// 2. Kill each child of `wb`. The guardian is a child of `wb`, and it
///    resumes the stopped processes when `wb` dies. A `wb` with no child
///    has nothing to kill here.
/// 3. Kill `wb`, and check that a signal ended it.
///
/// The caller then checks that the kernel still shows each process as
/// stopped.
pub fn orphan_the_run(wb: &Watched) {
    wb.signal(libc::SIGSTOP);
    wb.wait_for(Event::Stopped);
    for child in children_of(pid_of(wb)) {
        let child = libc::pid_t::try_from(child).expect("a process ID fits in pid_t");
        // SAFETY: the kill sends a signal and touches no memory. A child that
        // already ended makes the call fail, which is the wanted result.
        unsafe {
            libc::kill(child, libc::SIGKILL);
        }
    }
    wb.signal(libc::SIGKILL);
    assert_eq!(wb.wait_for_end(), None, "a signal ended wb");
}
